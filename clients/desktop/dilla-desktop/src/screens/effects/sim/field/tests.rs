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
        age: 0.0,
        gx0: 0.0,
        gx1: 0.0,
        gy0: 0.0,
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

/// A reflow throws every piece (Jonas, 2026-12-18): there is no cap but the 900 budget.
#[test]
fn a_throw_takes_every_piece_up_to_the_budget() {
    let mut rng = EffectsRng::new(3);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    let loose: Vec<Piece> = (0..700)
        .map(|i| piece(i as f32 * 0.5, 10.0, true))
        .collect();
    f.throw(&loose);
    assert_eq!(f.pieces().len(), 700, "every piece");
    let mut g = Field::new(0, 400.0, 300.0, &mut rng);
    let many: Vec<Piece> = (0..2000)
        .map(|i| piece(i as f32 * 0.2, 10.0, true))
        .collect();
    g.throw(&many);
    assert_eq!(g.pieces().len(), MAX_PIECES);
}

// ---- Solid boxes ---------------------------------------------------------------------------------------------------

fn boxed(x0: f32, y0: f32, x1: f32, y1: f32) -> Solids {
    let mut s = Solids::with_capacity(8);
    s.push(Solid { x0, y0, x1, y1 });
    s
}

/// Whether `p` is where it must never be: inside a box. The one exception is Jonas's ruling of 2026-12-18 (a piece thrown
/// off a wide box may sink into it before it fades; accepted for now): a loose piece, inside the very box it was thrown
/// off (same span and same top, so not one stacked under it), in its first `GRACE_MS`. Any flake, or a piece in another
/// box or later, counts. (Written out here, not by `graced`, so a change in `graced` cannot loosen the test.)
fn inside(p: &Piece, solids: &Solids) -> bool {
    solids.boxes().iter().any(|s| {
        let own = p.loose
            && p.gx1 > p.gx0
            && p.age < GRACE_MS
            && (s.x0 - p.gx0).abs() < 1.0
            && (s.x1 - p.gx1).abs() < 1.0
            && (s.y0 - p.gy0).abs() < 1.0;
        inside_box(p, s) && !own
    })
}

#[test]
fn the_wide_box_exception_is_narrow() {
    let mut solids = Solids::with_capacity(4);
    solids.push(Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 200.0,
        y1: 300.0,
    });
    solids.push(Solid {
        x0: 300.0,
        y0: 100.0,
        x1: 400.0,
        y1: 300.0,
    });
    let thrown = Piece {
        gx0: 100.0,
        gx1: 200.0,
        gy0: 100.0,
        age: 100.0,
        ..piece(150.0, 150.0, true)
    };
    assert!(!inside(&thrown, &solids), "its own box, in its grace");
    assert!(inside(&piece(150.0, 150.0, false), &solids), "a flake");
    assert!(
        inside(&piece(150.0, 150.0, true), &solids),
        "not thrown off it"
    );
    assert!(
        inside(&Piece { x: 350.0, ..thrown }, &solids),
        "a different box"
    );
    assert!(
        inside(
            &Piece {
                age: GRACE_MS + 1.0,
                ..thrown
            },
            &solids
        ),
        "after its 600 ms"
    );
}

/// A pile on the top of the box `(100, 100)..(200, 300)`, 8 px at most.
fn pile_on_top(rng: &mut EffectsRng) -> Piles {
    let mut piles = Piles::new();
    let g = LedgeGeom {
        x: 100.0,
        top: 100.0,
        w: 100.0,
        max: 8.0,
        room: 100.0,
        outline: Outline::Rounded(0.0),
    };
    piles.sync([(1, g)].into_iter(), rng, &mut Vec::new());
    piles
}

fn snow_on(piles: &Piles) -> f32 {
    piles.iter().flat_map(|p| p.heights().iter()).sum()
}

fn lone(p: Piece) -> Field {
    let mut rng = EffectsRng::new(7);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.pieces.push(p);
    f.target = 1;
    f
}

/// A flake that hits the wall within the corner band lands on the top, at that end: no slide, no burst.
#[test]
fn a_flake_at_a_corner_lands_on_the_top() {
    let mut rng = EffectsRng::new(1);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = pile_on_top(&mut rng);
    let mut f = lone(Piece {
        x: 98.45,
        y: 102.0,
        vy: 0.0,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(snow_on(&piles) > 0.5, "it settled on the top");
    let heights = piles.iter().next().unwrap().heights().to_vec();
    assert!(
        heights[0] > 0.0 && heights[heights.len() - 1] == 0.0,
        "at the left end"
    );
    assert!(f.frags().is_empty(), "no burst");
    assert!(f.pieces()[0].y < 0.0, "it came again at the top");
}

/// A flake coming down beside an end (within its radius) lands on that end of the top.
#[test]
fn a_flake_coming_down_near_an_end_lands_on_the_top() {
    let mut rng = EffectsRng::new(2);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = Piles::new();
    let mut f = lone(Piece {
        x: 99.0,
        y: 99.5,
        vy: 2.0,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(f.frags().is_empty());
    assert!(f.pieces()[0].y < 0.0, "absorbed, then back at the top");
}

/// A flake that hits a wall lower breaks: it is gone, 2-3 fragments appear outside the wall, small, and they die in about
/// 300 ms; and no piece is ever pinned at a wall or inside the box.
#[test]
fn a_flake_hitting_a_side_breaks_into_snow() {
    let mut rng = EffectsRng::new(3);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = pile_on_top(&mut rng);
    let mut f = lone(Piece {
        x: 98.45,
        y: 150.0,
        vy: 0.0,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    let n = f.frags().len();
    assert!((2..=3).contains(&n), "{n}");
    assert_eq!(snow_on(&piles), 0.0, "it did not land");
    assert!(f.pieces()[0].y < 0.0, "the flake came again at the top");
    for fr in f.frags() {
        assert!(
            fr.x < 100.0 && fr.r < 0.9,
            "outside the wall and small: {fr:?}"
        );
    }
    let mut pinned = 0;
    let mut last = f.frags().iter().map(|f| f.x).collect::<Vec<_>>();
    let mut frames = 0;
    while !f.frags().is_empty() {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        frames += 1;
        assert!(frames < 40, "they never end");
        for fr in f.frags() {
            assert!(!solids.contains(fr.x, fr.y), "a fragment inside the box");
            assert!(fr.alpha() <= 0.65 && fr.alpha() >= 0.0);
        }
        let xs: Vec<f32> = f.frags().iter().map(|f| f.x).collect();
        if xs == last && !xs.is_empty() {
            pinned += 1;
        }
        last = xs;
    }
    assert_eq!(pinned, 0);
    assert!((17..=19).contains(&frames), "about 300 ms: {frames} frames");
}

/// The rail's edge breaks flakes the same way, and nothing ever slides down it.
#[test]
fn the_rail_edge_breaks_flakes() {
    let mut rng = EffectsRng::new(4);
    let mut solids = Solids::with_capacity(4);
    solids.set_wall(56.0);
    let mut piles = Piles::new();
    let mut f = lone(Piece {
        x: 57.0,
        y: 150.0,
        vy: 1.0,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(f.pieces()[0].x >= 56.0, "never left of the wall");
    // A flake just outside the wall's reach, drifting left into it (the sway is at its leftmost).
    let mut f = lone(Piece {
        x: 58.55,
        y: 150.0,
        r: 2.5,
        phase: -std::f32::consts::FRAC_PI_2,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(!f.frags().is_empty(), "it broke on the rail's edge");
    assert!(f.frags().iter().all(|fr| fr.x > 56.0));
}

/// A flake that cannot land (the pile is full) is absorbed with no fragments and no move along the top.
#[test]
fn a_full_pile_absorbs_quietly() {
    let mut rng = EffectsRng::new(5);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = pile_on_top(&mut rng);
    for p in piles.iter_mut() {
        p.fill_still();
    }
    for _ in 0..40 {
        let mut f = lone(Piece {
            x: 150.0,
            y: 99.0,
            vy: 3.0,
            ..piece(0.0, 0.0, false)
        });
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        assert!(f.frags().is_empty(), "quiet");
        let p = f.pieces()[0];
        assert!(p.y < 0.0 && !inside(&p, &solids), "gone to the top: {p:?}");
    }
}

/// A box that appears over a flake sends it to the top, out of view, with no burst.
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
    assert!(f.frags().is_empty());
    assert_eq!(f.pieces().len(), 1, "the count is the same");
}

/// Many breaks in one frame come back spread over x and over time (fall above the window), not as a row.
#[test]
fn respawns_after_breaks_are_spread() {
    let mut rng = EffectsRng::new(6);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = Piles::new();
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    for i in 0..60 {
        f.pieces.push(Piece {
            x: 98.45,
            y: 120.0 + i as f32,
            vy: 0.0,
            ..piece(0.0, 0.0, false)
        });
    }
    f.target = 60;
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    let ys: Vec<f32> = f.pieces().iter().map(|p| p.y).collect();
    let xs: Vec<f32> = f.pieces().iter().map(|p| p.x).collect();
    let spread = |v: &[f32]| {
        v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
    };
    assert!(spread(&ys) > 60.0, "over time: {}", spread(&ys));
    assert!(spread(&xs) > 150.0, "over x: {}", spread(&xs));
    assert!(ys.iter().all(|y| *y < 0.0), "all out of view");
}

/// C1: a flake between two boxes closer than its width never stays alive without falling: it breaks, lands, or has passed
/// them within 200 frames, never moves up, and no piece is ever kept in place against a wall.
#[test]
fn nothing_is_trapped_between_close_boxes() {
    for (h1, h2) in [(300.0, 300.0), (300.0, 200.0), (200.0, 300.0)] {
        let mut rng = EffectsRng::new(8);
        let mut solids = Solids::with_capacity(4);
        solids.push(Solid {
            x0: 100.0,
            y0: 100.0,
            x1: 140.0,
            y1: h1,
        });
        solids.push(Solid {
            x0: 144.0,
            y0: 100.0,
            x1: 184.0,
            y1: h2,
        });
        for x in [141.0, 142.0, 143.0] {
            let mut piles = Piles::new();
            let mut f = lone(Piece {
                x,
                y: 90.0,
                r: 2.5,
                vy: 0.6,
                ..piece(0.0, 0.0, false)
            });
            f.target = 0;
            let mut ended = false;
            let mut last_y = 90.0;
            for _ in 0..200 {
                f.step_in(16.7, &mut piles, &solids, &mut rng);
                if f.pieces().is_empty() {
                    ended = true;
                    break;
                }
                let p = f.pieces()[0];
                if p.y < last_y - 0.5 {
                    ended = true; // respawned (it came again at the top)
                    break;
                }
                assert!(!inside(&p, &solids));
                last_y = p.y;
                if p.y > h1.max(h2) {
                    ended = true;
                    break;
                }
            }
            assert!(ended, "trapped at x {x}, heights {h1}/{h2}");
        }
    }
}

/// A flake beside a taller neighbour never moves up by more than half a px in a step.
#[test]
fn a_flake_never_climbs_a_taller_neighbour() {
    let mut rng = EffectsRng::new(9);
    let mut solids = Solids::with_capacity(4);
    solids.push(Solid {
        x0: 100.0,
        y0: 150.0,
        x1: 140.0,
        y1: 300.0,
    });
    solids.push(Solid {
        x0: 141.0,
        y0: 100.0,
        x1: 181.0,
        y1: 300.0,
    });
    let mut piles = Piles::new();
    for n in 0..400 {
        let mut f = lone(Piece {
            x: 120.0 + (n % 40) as f32,
            y: 140.0,
            ..piece(0.0, 0.0, false)
        });
        f.target = 0;
        let mut last = 140.0;
        for _ in 0..60 {
            f.step_in(16.7, &mut piles, &solids, &mut rng);
            let Some(p) = f.pieces().first().copied() else {
                break;
            };
            if p.y < 0.0 {
                break; // it came again at the top
            }
            assert!(p.y >= last - 0.5, "climbed: {last} -> {}", p.y);
            last = p.y;
        }
    }
}

/// Over thousands of steps with boxes touching, overlapping and everywhere, a rail wall and a ceiling, no flake or loose
/// piece is ever inside a box, left of the wall, or (loose) over the ceiling.
#[test]
fn nothing_is_ever_inside_a_box_over_2000_frames() {
    let mut rng = EffectsRng::new(4);
    let mut solids = Solids::with_capacity(64);
    solids.set_ceiling(40.0);
    solids.set_wall(56.0);
    for i in 0..30 {
        let (x, y) = (80.0 + (i % 6) as f32 * 40.0, 60.0 + (i / 6) as f32 * 40.0);
        // 48 px wide on a 40 px pitch: neighbours overlap; rows touch.
        solids.push(Solid {
            x0: x,
            y0: y,
            x1: x + 48.0,
            y1: y + 40.0,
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
            // (Only the accepted wide-box exception, in `inside`: the box it was thrown off, within 600 ms.)
            assert!(!inside(p, &solids), "frame {n}: inside a box: {p:?}");
            if p.loose {
                assert!(
                    p.y >= 40.0 - 0.01,
                    "frame {n}: loose over the ceiling: {p:?}"
                );
            }
        }
        for fr in f.frags() {
            assert!(!solids.contains(fr.x, fr.y), "frame {n}: fragment inside");
        }
        // Loose snow breaks on a wall, it is never put back beside it (a bounce leaves it a hair outside the wall).
        for p in f.pieces().iter().filter(|p| p.loose) {
            for b in solids.boxes() {
                let beside = p.y > b.y0 && p.y < b.y1;
                assert!(
                    !(beside
                        && ((p.x - (b.x0 - 0.01)).abs() < 0.005
                            || (p.x - (b.x1 + 0.01)).abs() < 0.005)),
                    "frame {n}: bounced off a wall: {p:?}"
                );
            }
        }
    }
}

/// A loose piece thrown from inside a box starts straight above its top (not removed) and is still alive 10 frames on.
#[test]
fn a_loose_piece_thrown_inside_a_box_is_lifted_above_it() {
    let mut rng = EffectsRng::new(11);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.throw(&[piece(150.0, 150.0, true), piece(101.0, 180.0, true)]);
    let mut piles = Piles::new();
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert_eq!(f.pieces().len(), 2);
    for p in f.pieces() {
        assert!(p.y < 100.0, "above the box: {p:?}");
    }
    for _ in 0..9 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
    }
    assert_eq!(f.pieces().len(), 2, "alive after 10 frames");
}

/// A loose piece flying down onto a top (it was not thrown from a pile on it) ends there, quietly: it never rests or
/// slides along the top. (One thrown from a pile on a box ignores that box for its grace and then ends.)
#[test]
fn a_loose_piece_never_rests_or_slides_on_a_top() {
    let mut rng = EffectsRng::new(12);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.throw(&[Piece {
        vx: 0.6,
        vy: 1.0,
        ..piece(120.0, 70.0, true)
    }]);
    let mut piles = Piles::new();
    let mut flat = 0;
    for n in 0..60 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        let Some(p) = f.pieces().first() else { break };
        let _ = n;
        if (p.y - (100.0 - HOLD)).abs() < 0.05 {
            flat += 1;
        }
    }
    assert!(f.pieces().is_empty(), "gone within 60 frames");
    assert!(flat <= 2, "slid along the top for {flat} frames");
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
        // (Crowded, it is above the window, out of view.)
        assert!(spread.y >= 40.0 || spread.y == -42.0, "{spread:?}");
        assert!(spread.x >= 56.0, "{spread:?}");
    }
    let free = f.spawn(false, &mut rng, &Solids::default());
    assert!((-42.0..=-12.0).contains(&free.y));
}

/// The cost of the collision at 900 pieces against 200 boxes, in a debug build (the numbers that count are the release
/// ones: `cargo test --release -- --ignored solids_cost`).
#[test]
#[ignore = "a bench: run with --release"]
fn solids_cost() {
    for (boxes, per_row) in [(200, 20), (60, 10)] {
        let mut rng = EffectsRng::new(6);
        let mut solids = Solids::with_capacity(256);
        for i in 0..boxes {
            let (x, y) = (
                (i % per_row) as f32 * 60.0,
                40.0 + (i / per_row) as f32 * 55.0,
            );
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
        let n = 200;
        for _ in 0..n {
            f.step_in(16.7, &mut piles, &solids, &mut rng);
        }
        let per = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        eprintln!("SOLIDS step at 900 x {boxes}: {per:.4} ms per frame");
    }
}

/// A loose piece that two boxes would push back and forth (touching hosts, each pushing it into the other) is dropped, not
/// left inside one.
#[test]
fn a_loose_piece_boxes_pushed_between_is_dropped() {
    let mut solids = Solids::with_capacity(4);
    solids.push(Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 200.0,
        y1: 200.0,
    });
    solids.push(Solid {
        x0: 100.0,
        y0: 50.0,
        x1: 200.0,
        y1: 99.995,
    });
    let mut p = piece(150.0, 100.001, true);
    assert_eq!(push_out(&mut p, (150.0, 100.0), &solids), Pushed::Gone);
    // One that has an honest way out is put on the side it came from.
    let mut p = piece(150.0, 105.0, true);
    let one = boxed(100.0, 100.0, 200.0, 200.0);
    assert_eq!(
        push_out(&mut p, (150.0, 50.0), &one),
        Pushed::Gone,
        "a top ends it"
    );
    // A side breaks it, outside the wall (it never bounces).
    let mut p = piece(101.0, 150.0, true);
    p.vx = 1.0;
    let Pushed::Break { x, out, .. } = push_out(&mut p, (99.0, 150.0), &one) else {
        panic!("a side breaks it");
    };
    assert!(x < 100.0 && out < 0.0);
    // A bottom breaks it too.
    let mut p = piece(150.0, 199.0, true);
    p.vy = -1.0;
    assert!(matches!(
        push_out(&mut p, (150.0, 201.0), &boxed(100.0, 100.0, 200.0, 200.0)),
        Pushed::Break { .. }
    ));
}

// ---- Fix round 6 ---------------------------------------------------------------------------------------------------

/// I-c: the fragments count in the 900 budget on every path.
#[test]
fn fragments_count_against_the_budget() {
    let mut rng = EffectsRng::new(13);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    for _ in 0..200 {
        f.burst(100.0, 150.0, -1.0, &mut rng, &solids);
    }
    assert_eq!(f.frags().len(), MAX_FRAGS, "fragments are capped");
    let many: Vec<Piece> = (0..2000)
        .map(|i| piece(i as f32 * 0.2, 10.0, true))
        .collect();
    f.throw(&many);
    f.step_in(16.7, &mut Piles::new(), &solids, &mut rng);
    assert!(
        f.pieces().len() + f.frags().len() <= MAX_PIECES,
        "{} + {}",
        f.pieces().len(),
        f.frags().len()
    );
    // The falling flakes that fill up to the target count them too.
    let mut g = Field::new(0, 400.0, 300.0, &mut rng);
    g.set_target(MAX_PIECES);
    for _ in 0..MAX_FRAGS {
        g.burst(100.0, 150.0, -1.0, &mut rng, &solids);
    }
    g.step_in(16.7, &mut Piles::new(), &Solids::default(), &mut rng);
    assert!(g.pieces().len() + g.frags().len() <= MAX_PIECES);
}

/// M-a: a flake falling between a low box and a taller neighbour lands on the low one, whatever the order they are in.
#[test]
fn a_top_beats_a_side_whatever_the_box_order() {
    for flip in [false, true] {
        let mut rng = EffectsRng::new(14);
        let mut solids = Solids::with_capacity(4);
        let low = Solid {
            x0: 100.0,
            y0: 100.0,
            x1: 140.0,
            y1: 300.0,
        };
        let tall = Solid {
            x0: 140.0,
            y0: 50.0,
            x1: 180.0,
            y1: 300.0,
        };
        if flip {
            solids.push(tall);
            solids.push(low);
        } else {
            solids.push(low);
            solids.push(tall);
        }
        let mut piles = Piles::new();
        let g = LedgeGeom {
            x: 100.0,
            top: 100.0,
            w: 40.0,
            max: 8.0,
            room: 100.0,
            outline: Outline::Rounded(0.0),
        };
        piles.sync([(1, g)].into_iter(), &mut rng, &mut Vec::new());
        let mut f = lone(Piece {
            x: 139.0,
            y: 99.0,
            vy: 13.0, // past the pile's landing step: only the box's contact can take it
            phase: -std::f32::consts::FRAC_PI_2,
            ..piece(0.0, 0.0, false)
        });
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        let h = piles.iter().next().unwrap().heights().to_vec();
        assert!(
            h[h.len() - 1] > 0.0,
            "it landed on the low box's right end (flip {flip}): {h:?}"
        );
    }
}

/// M-b: a fragment never travels far, and has faded out when its life ends.
#[test]
fn a_fragment_stays_within_six_px() {
    let mut rng = EffectsRng::new(15);
    let solids = boxed(100.0, 0.0, 200.0, 900.0);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    for _ in 0..30 {
        f.burst(100.0, 150.0, -1.0, &mut rng, &solids);
    }
    let start: Vec<(f32, f32)> = f.frags().iter().map(|f| (f.x, f.y)).collect();
    let mut last = f.frags().to_vec();
    let mut n = 0;
    while !f.frags().is_empty() {
        last = f.frags().to_vec();
        f.step_in(16.7, &mut Piles::new(), &solids, &mut rng);
        n += 1;
        assert!(n < 40);
    }
    for (a, b) in start.iter().zip(&last) {
        let d = ((a.0 - b.x).powi(2) + (a.1 - b.y).powi(2)).sqrt();
        assert!(d <= 6.0, "travelled {d} px");
        assert!(b.alpha() < 0.1, "faded before it goes: {}", b.alpha());
    }
}

/// M-d: a spawned flake is never within its radius of a box's side.
#[test]
fn spawns_keep_a_radius_from_the_sides() {
    let mut rng = EffectsRng::new(16);
    let mut solids = boxed(100.0, 100.0, 300.0, 250.0);
    solids.push(Solid {
        x0: 320.0,
        y0: 20.0,
        x1: 330.0,
        y1: 280.0,
    });
    let f = Field::new(0, 400.0, 300.0, &mut rng);
    for _ in 0..3000 {
        let p = f.spawn(true, &mut rng, &solids);
        for s in solids.boxes() {
            let near = p.y > s.y0 && p.y < s.y1 && p.x > s.x0 - p.r && p.x < s.x1 + p.r;
            assert!(!near || p.y < 0.0, "{p:?} within r of {s:?}");
        }
    }
}

/// C1 again, starting inside the gap below the tops, with a small flake.
#[test]
fn nothing_is_trapped_in_the_gap_below_the_tops() {
    let mut rng = EffectsRng::new(17);
    let mut solids = Solids::with_capacity(4);
    solids.push(Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 140.0,
        y1: 300.0,
    });
    solids.push(Solid {
        x0: 144.0,
        y0: 100.0,
        x1: 184.0,
        y1: 300.0,
    });
    for x in [141.6, 142.0, 142.4] {
        let mut piles = Piles::new();
        let mut f = lone(Piece {
            x,
            y: 120.0,
            r: 1.5,
            vy: 0.6,
            ..piece(0.0, 0.0, false)
        });
        f.target = 0;
        let mut y = 120.0;
        let mut ended = false;
        for _ in 0..200 {
            f.step_in(16.7, &mut piles, &solids, &mut rng);
            let Some(p) = f.pieces().first().copied() else {
                ended = true;
                break;
            };
            if p.y < y - 0.5 || p.y > 300.0 {
                ended = true;
                break;
            }
            y = p.y;
        }
        assert!(ended, "trapped at x {x}");
    }
}

/// A corner hit onto a full pile is absorbed quietly: no snow added, no burst, the flake comes again at the top.
#[test]
fn a_corner_hit_onto_a_full_pile_is_absorbed() {
    let mut rng = EffectsRng::new(18);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = pile_on_top(&mut rng);
    for p in piles.iter_mut() {
        p.fill_still();
        for _ in 0..40 {
            p.deposit(100.5, 2.5, &mut rng);
        }
    }
    let before = snow_on(&piles);
    let mut f = lone(Piece {
        x: 98.45,
        y: 102.0,
        vy: 0.0,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(f.frags().is_empty());
    assert!(f.pieces()[0].y < 0.0);
    assert!(
        snow_on(&piles) <= before + 0.001,
        "nothing was added to a full pile"
    );
}

/// A flake that lands near the right end settles at the right end.
#[test]
fn a_landing_near_the_right_end_settles_there() {
    let mut rng = EffectsRng::new(19);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut piles = pile_on_top(&mut rng);
    let mut f = lone(Piece {
        x: 201.55,
        y: 102.0,
        r: 1.5,
        vy: 0.0,
        phase: -std::f32::consts::FRAC_PI_2,
        ..piece(0.0, 0.0, false)
    });
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    let h = piles.iter().next().unwrap().heights().to_vec();
    assert!(h[h.len() - 1] > 0.0 && h[0] == 0.0, "{h:?}");
    assert!(f.frags().is_empty());
}

/// A box that moves onto a flake replaces it quietly: no burst.
#[test]
fn a_box_moving_onto_a_flake_does_not_burst() {
    let mut rng = EffectsRng::new(20);
    let mut f = lone(Piece {
        x: 99.0,
        y: 150.0,
        r: 1.5,
        vy: 0.0,
        ..piece(0.0, 0.0, false)
    });
    let mut piles = Piles::new();
    // The flake sits within r of the wall already when the box arrives.
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(f.frags().is_empty(), "quiet");
    assert!(f.pieces()[0].y < 0.0);
}

/// No flake is ever pinned at a wall: tracking the flakes themselves, none keeps its x for more than two frames.
#[test]
fn no_flake_is_pinned_at_a_wall() {
    let mut rng = EffectsRng::new(21);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(400, 300.0, 400.0, &mut rng);
    let mut piles = Piles::new();
    let mut last: Vec<(f32, f32)> = Vec::new();
    let mut same = vec![0u32; 2000];
    for _ in 0..600 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        for (i, p) in f.pieces().iter().enumerate() {
            if let Some((x, _)) = last.get(i)
                && *x == p.x
            {
                same[i] += 1;
                assert!(same[i] <= 2, "a flake is pinned at x {x}");
            } else {
                same[i] = 0;
            }
        }
        last = f.pieces().iter().map(|p| (p.x, p.y)).collect();
    }
}

/// M-a / M1: a hit within the corner band of a low top lands on it, whatever box (a taller overlapping one) is met first.
#[test]
fn a_corner_hit_lands_whatever_the_box_order() {
    let low = Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 140.0,
        y1: 300.0,
    };
    let tall = Solid {
        x0: 98.0,
        y0: 60.0,
        x1: 120.0,
        y1: 300.0,
    };
    for flip in [false, true] {
        let mut solids = Solids::with_capacity(4);
        if flip {
            solids.push(tall);
            solids.push(low);
        } else {
            solids.push(low);
            solids.push(tall);
        }
        let p = piece(100.5, 103.0, false);
        assert!(
            matches!(contact(&p, 90.0, 103.0, &solids), Contact::Top { .. }),
            "flip {flip}"
        );
    }
}

/// M4: under a top at the bar, nothing is put above the ceiling.
#[test]
fn a_lift_never_goes_over_the_ceiling() {
    let mut rng = EffectsRng::new(5);
    let mut solids = boxed(100.0, 41.0, 200.0, 300.0);
    solids.set_ceiling(40.0);
    let mut q = piece(150.0, 100.0, true);
    lift(&mut q, &solids, &mut rng);
    assert!(
        q.y >= 40.0 - 0.01,
        "the lift itself stays under the bar: {q:?}"
    );
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.throw(&[piece(150.0, 100.0, true), piece(120.0, 200.0, true)]);
    let mut piles = Piles::new();
    for _ in 0..30 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        for p in f.pieces() {
            assert!(p.y >= 40.0 - 0.01, "over the ceiling: {p:?}");
        }
    }
}

/// M5: a piece within its radius of a tall box's side is nudged out sideways, not put on the top.
#[test]
fn a_piece_at_a_side_is_nudged_out_not_lifted() {
    let mut rng = EffectsRng::new(6);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.throw(&[Piece {
        r: 2.5,
        ..piece(99.0, 200.0, true)
    }]);
    let mut piles = Piles::new();
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    let p = f.pieces().first().expect("kept");
    assert!(p.x < 100.0 && p.y > 150.0, "out sideways: {p:?}");
}

/// I-2: the grace is for the box a piece was thrown off, not one stacked under it in the same column.
#[test]
fn the_grace_does_not_reach_a_stacked_box() {
    let upper = Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 200.0,
        y1: 140.0,
    };
    let lower = Solid {
        x0: 100.0,
        y0: 150.0,
        x1: 200.0,
        y1: 300.0,
    };
    let mut solids = Solids::with_capacity(4);
    solids.push(upper);
    solids.push(lower);
    let from_upper = Piece {
        gx0: 100.0,
        gx1: 200.0,
        gy0: 100.0,
        age: 100.0,
        ..piece(150.0, 200.0, true)
    };
    assert!(
        inside(&from_upper, &solids),
        "in the lower box, off the upper"
    );
    assert!(
        !inside(
            &Piece {
                y: 120.0,
                ..from_upper
            },
            &solids
        ),
        "in its own box"
    );
    // A run: pieces thrown from inside and just above the upper box never end up inside the lower one.
    let mut rng = EffectsRng::new(21);
    let mut f = Field::new(0, 400.0, 400.0, &mut rng);
    let loose: Vec<Piece> = (0..40)
        .map(|i| Piece {
            vx: (i % 5) as f32 * 0.02 - 0.04,
            ..piece(
                105.0 + i as f32 * 2.2,
                if i % 2 == 0 { 120.0 } else { 96.0 },
                true,
            )
        })
        .collect();
    f.throw(&loose);
    let mut piles = Piles::new();
    for n in 0..400 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        for p in f.pieces() {
            assert!(!inside_box(p, &lower), "frame {n}: in the lower box: {p:?}");
        }
    }
}

/// M-d: a box that tops out at the bar, far from either end: the piece ends (it does not jump half the box's width).
#[test]
fn a_lift_that_would_jump_ends_the_piece() {
    let mut rng = EffectsRng::new(8);
    let mut solids = boxed(100.0, 41.0, 600.0, 300.0);
    solids.set_ceiling(40.0);
    let mut f = Field::new(0, 700.0, 300.0, &mut rng);
    f.throw(&[piece(350.0, 100.0, true)]);
    let mut piles = Piles::new();
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    assert!(
        f.pieces().is_empty(),
        "removed, not moved: {:?}",
        f.pieces()
    );
}

/// Jonas, 2026-12-18: a gone view's snow falls over the next seconds. With four full piles (about 2 700 flakes) and 130
/// flakes live, the budget (900) is never passed, nothing is lost, and the queue empties.
#[test]
fn a_gone_views_snow_drains_within_the_budget() {
    let mut rng = EffectsRng::new(17);
    let mut f = Field::new(WINTER_FLAKES, 2200.0, 600.0, &mut rng);
    let mut piles = Piles::new();
    let geoms: Vec<LedgeGeom> = (0..4)
        .map(|i| LedgeGeom {
            x: 50.0 + i as f32 * 500.0,
            top: 100.0,
            w: 400.0,
            max: 14.0,
            room: 1000.0,
            outline: Outline::Rounded(8.0),
        })
        .collect();
    piles.sync(
        geoms.iter().enumerate().map(|(i, g)| (i as u64, *g)),
        &mut rng,
        &mut Vec::new(),
    );
    piles
        .iter_mut()
        .for_each(crate::screens::effects::sim::pile::Pile::fill_still);
    let solids = Solids::with_capacity(4);
    for _ in 0..30 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
    }
    let mut out = Vec::new();
    let mut frames = 0;
    while frames == 0 || ((piles.orphans() > 0 || f.loose_count() > 0) && frames < 3000) {
        out.clear();
        piles.set_limit(f.room());
        piles.sync(std::iter::empty(), &mut rng, &mut out);
        f.throw(&out);
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        assert!(f.pieces().len() + f.frags().len() <= MAX_PIECES);
        frames += 1;
    }
    assert_eq!(piles.orphans(), 0, "the queue empties");
    assert_eq!(f.loose_count(), 0);
    assert_eq!(piles.lost(), 0.0);
    eprintln!(
        "drain: {frames} frames = {:.1} s",
        frames as f32 * 16.7 / 1000.0
    );
}

/// Jonas, 2026-12-18: loose snow that meets the side of a box breaks into fragments there, like a falling flake: it is gone in
/// a few steps, 2-3 fragments appear outside the wall, and it never turns back (its vx never reverses).
#[test]
fn a_loose_piece_hitting_a_side_breaks_into_fragments() {
    let mut rng = EffectsRng::new(21);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 400.0, &mut rng);
    let mut p = piece(80.0, 200.0, true);
    p.vx = 6.0;
    f.throw(&[p]);
    let mut piles = Piles::new();
    for step in 0..20 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        for p in f.pieces() {
            assert!(p.vx > 0.0, "step {step}: it turned back: {p:?}");
            assert!(p.x < 100.0, "step {step}: it is past the wall: {p:?}");
        }
    }
    assert!(f.pieces().is_empty(), "it broke: {:?}", f.pieces());
    assert!((2..=3).contains(&f.frags().len()), "{}", f.frags().len());
    for fr in f.frags() {
        assert!(fr.x < 100.0 && !solids.contains(fr.x, fr.y), "{fr:?}");
    }
}

/// With the field full a side hit makes at most the one fragment slot the piece frees (as for a flake), and the piece itself is
/// gone: a bounce would leave it in the field.
#[test]
fn a_side_hit_over_the_budget_still_removes_the_piece() {
    let mut rng = EffectsRng::new(22);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = Field::new(0, 400.0, 400.0, &mut rng);
    let mut hit = piece(80.0, 200.0, true);
    hit.vx = 30.0;
    hit.phase = 77.0;
    let mut all = vec![hit];
    all.extend((0..MAX_PIECES - 1).map(|i| piece(300.0 + (i % 80) as f32, 5.0, true)));
    f.throw(&all);
    assert_eq!(f.pieces().len(), MAX_PIECES);
    f.step_in(16.7, &mut Piles::new(), &solids, &mut rng);
    assert!(f.pieces().len() + f.frags().len() <= MAX_PIECES);
    assert!(
        f.pieces().iter().all(|p| p.phase != 77.0),
        "the piece that hit the wall is gone"
    );
    assert!(f.frags().len() <= 1, "{}", f.frags().len());
}

/// The corner lands (Jonas): a loose piece that enters a side within `CORNER_BAND` of the top ends there, quietly, with no
/// fragments; lower it breaks.
#[test]
fn a_loose_piece_in_the_corner_band_ends_quietly_and_below_it_breaks() {
    for (dy, breaks) in [(2.0, false), (8.0, true)] {
        let mut rng = EffectsRng::new(23);
        let solids = boxed(100.0, 100.0, 200.0, 300.0);
        let mut f = Field::new(0, 400.0, 400.0, &mut rng);
        let mut p = piece(80.0, 100.0 + dy, true);
        p.vx = 30.0;
        f.throw(&[p]);
        f.step_in(16.7, &mut Piles::new(), &solids, &mut rng);
        assert!(f.pieces().is_empty(), "gone at {dy}");
        assert_eq!(!f.frags().is_empty(), breaks, "fragments at {dy}");
    }
}

/// A bottom hit breaks into 2-3 fragments, all below the box.
#[test]
fn a_loose_piece_hitting_a_bottom_breaks_below_it() {
    for seed in 0..20 {
        let mut rng = EffectsRng::new(seed);
        let solids = boxed(100.0, 100.0, 200.0, 300.0);
        let mut f = Field::new(0, 400.0, 400.0, &mut rng);
        let mut p = piece(150.0, 302.0, true);
        p.vy = -6.0;
        f.throw(&[p]);
        f.step_in(16.7, &mut Piles::new(), &solids, &mut rng);
        assert!(f.pieces().is_empty());
        assert!((2..=3).contains(&f.frags().len()), "{}", f.frags().len());
        assert!(f.frags().iter().all(|g| g.y > 300.0), "{:?}", f.frags());
    }
}
