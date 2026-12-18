use super::*;

fn geom(w: f32, max: f32) -> LedgeGeom {
    LedgeGeom {
        x: 50.0,
        top: 100.0,
        w,
        max,
        room: 1000.0,
        outline: Outline::Rounded(8.0),
    }
}

/// One landing of radius `r` on column `c` of `pile`, crossing its surface.
fn land_on(pile: &mut Pile, c: usize, r: f32, rng: &mut EffectsRng) -> Landing {
    let x = pile.geom.x + (c as f32 + 0.5) * (pile.geom.w / pile.heights().len() as f32);
    let s = pile.geom.top + pile.dip(c) - pile.heights()[c];
    pile.land(x, s - 1.0, s + 1.0, r, rng)
}

fn pile_of(g: LedgeGeom, v: f32) -> Pile {
    let mut p = Pile::new(g);
    for c in 0..p.heights().len() {
        let cap = p.cap(c);
        // fill by landing until the column holds `v` or its cap
        let mut rng = EffectsRng::new(1);
        while p.heights()[c] < v.min(cap) - 1e-3 {
            land_on(&mut p, c, 2.5, &mut rng);
        }
    }
    p
}

#[test]
fn landing_spreads_over_five_columns() {
    let mut rng = EffectsRng::new(7);
    let mut p = Pile::new(geom(100.0, 8.0));
    assert_eq!(p.heights().len(), 50);
    assert_eq!(land_on(&mut p, 10, 2.0, &mut rng), Landing::Settled);
    for (c, w) in [(8, 0.1), (9, 0.2), (10, 0.34), (11, 0.2), (12, 0.1)] {
        assert!(
            (p.heights()[c] - 1.8 * w).abs() < 1e-5,
            "col {c}: {}",
            p.heights()[c]
        );
    }
    let total: f32 = p.heights().iter().sum();
    assert!((total - 1.8 * 0.94).abs() < 1e-4);
}

#[test]
fn the_maximum_tapers_at_the_ends() {
    let p = Pile::new(geom(100.0, 8.0));
    assert!(p.cap(0) < 1.0);
    assert!((p.cap(25) - 8.0).abs() < 1e-5);
    let c = Pile::new(LedgeGeom {
        outline: Outline::Circle,
        ..geom(28.0, 4.0)
    });
    let n = c.heights().len();
    let full = (0..n).filter(|&i| (c.cap(i) - 4.0).abs() < 1e-5).count();
    assert!(
        full >= 1 && (full as f32 / n as f32) <= 0.2,
        "{full} of {n}"
    );
    assert!(c.cap(0) < 4.0 * 0.2);
}

#[test]
fn a_full_spot_lets_half_through() {
    let mut rng = EffectsRng::new(7);
    let mut p = pile_of(geom(100.0, 3.0), 3.0);
    let before = p.heights().to_vec();
    assert!((p.heights()[25] - 3.0).abs() < 1e-3);
    let x = 50.0 + 25.5 * 2.0;
    let s = p.geom.top + p.dip(25) - p.heights()[25];
    let mut pass = 0;
    for _ in 0..1000 {
        match p.land(x, s - 1.0, s + 1.0, 1.0, &mut rng) {
            Landing::PassThrough => pass += 1,
            Landing::Absorbed => {}
            other => panic!("{other:?}"),
        }
    }
    assert!((450..=550).contains(&pass), "{pass}");
    assert_eq!(p.heights(), &before[..]);
}

#[test]
fn a_pile_never_exceeds_its_room() {
    let mut rng = EffectsRng::new(7);
    let mut p = Pile::new(LedgeGeom {
        room: 4.0,
        ..geom(100.0, 9.0)
    });
    for i in 0..10_000 {
        land_on(&mut p, i % 50, 2.5, &mut rng);
    }
    for (c, h) in p.heights().iter().enumerate() {
        assert!(*h <= 4.0 + 1e-5, "col {c}: {h}");
    }
    assert!(p.heights().iter().cloned().fold(0.0, f32::max) > 3.5);
}

#[test]
fn the_outline_follows_a_circle_and_a_rounded_corner() {
    let p = Pile::new(geom(100.0, 8.0)); // Rounded(8), 50 columns of 2 px
    assert_eq!(p.dip(25), 0.0);
    // column 0 is centred at 1 px: d = 7, r = 8
    let want = 8.0 - (64.0f32 - 49.0).sqrt();
    assert!((p.dip(0) - want).abs() < 1e-5, "{}", p.dip(0));
    assert!((p.dip(49) - want).abs() < 1e-5);
    let sq = Pile::new(LedgeGeom {
        outline: Outline::Rounded(0.0),
        ..geom(100.0, 8.0)
    });
    assert!((0..50).all(|c| sq.dip(c) == 0.0));
    let circ = Pile::new(LedgeGeom {
        outline: Outline::Circle,
        ..geom(28.0, 4.0)
    });
    let n = circ.heights().len();
    let r = 14.0f32;
    let px = 0.5 * (28.0 / n as f32);
    let d = r - px;
    assert!((circ.dip(0) - (r - (r * r - d * d).sqrt())).abs() < 1e-5);
    assert!(circ.dip(n / 2) < circ.dip(0));
}

#[test]
fn a_brush_touches_only_columns_within_16_px() {
    let mut rng = EffectsRng::new(7);
    let mut out = Vec::new();
    let mut piles = Piles::new();
    let g = geom(100.0, 8.0);
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    piles.iter_mut().for_each(Pile::fill_still);
    let before = piles.iter().next().unwrap().heights().to_vec();
    // pointer at x = 100 (column 25 centre is 101), at the top edge
    piles.brush(100.0, 100.0, 1.0, &mut rng, &mut out);
    let after = piles.iter().next().unwrap().heights().to_vec();
    for c in 0..50 {
        let cx = 50.0 + (c as f32 + 0.5) * 2.0;
        if (cx - 100.0).abs() <= 16.0 {
            assert!((after[c] - before[c] * 0.2).abs() < 1e-4, "col {c}");
        } else {
            assert_eq!(after[c], before[c], "col {c}");
        }
    }
    assert!(!out.is_empty() && out.iter().all(|p| p.loose));
    // 27 above or 23 below does nothing
    let snapshot = after.clone();
    out.clear();
    piles.brush(100.0, 100.0 - 27.0, 1.0, &mut rng, &mut out);
    piles.brush(100.0, 100.0 + 23.0, 1.0, &mut rng, &mut out);
    assert_eq!(piles.iter().next().unwrap().heights(), &snapshot[..]);
    assert!(out.is_empty());
    // 25 above is inside
    piles.brush(100.0, 100.0 - 25.0, 1.0, &mut rng, &mut out);
    assert_ne!(piles.iter().next().unwrap().heights(), &snapshot[..]);
}

#[test]
fn still_piles_are_40_percent_of_the_tapered_max() {
    let mut p = Pile::new(geom(100.0, 8.0));
    p.fill_still();
    for c in 0..50 {
        assert!((p.heights()[c] - 0.4 * p.cap(c)).abs() < 1e-5);
    }
    assert!((p.heights()[25] - 3.2).abs() < 1e-5);
}

#[test]
fn a_ledge_that_moves_or_disappears_drops_its_pile() {
    let mut rng = EffectsRng::new(7);
    let mut out = Vec::new();
    let mut piles = Piles::new();
    let g = geom(100.0, 8.0);
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    piles.iter_mut().for_each(Pile::fill_still);
    let before = piles.iter().next().unwrap().heights().to_vec();
    // the same geometry keeps the heights and emits nothing
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    assert_eq!(piles.iter().next().unwrap().heights(), &before[..]);
    assert!(out.is_empty());
    // a 1 px move empties the pile and emits loose flakes
    piles.sync(
        [(1, LedgeGeom { x: g.x + 1.0, ..g })].into_iter(),
        &mut rng,
        &mut out,
    );
    assert!(
        piles
            .iter()
            .next()
            .unwrap()
            .heights()
            .iter()
            .all(|h| *h == 0.0)
    );
    assert!(!out.is_empty() && out.iter().all(|p| p.loose));
    // an absent key removes the pile (and drops what it held)
    piles.iter_mut().for_each(Pile::fill_still);
    out.clear();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 0);
    assert!(!out.is_empty());
    // a 19 px ledge is never kept, a 20 px one is
    piles.sync([(2, geom(19.0, 4.0))].into_iter(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 0);
    piles.sync([(2, geom(20.0, 4.0))].into_iter(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 1);
    piles.sync([(2, geom(19.0, 4.0))].into_iter(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 0);
}

#[test]
fn the_outline_is_smoothed_and_empty_piles_have_none() {
    let mut p = Pile::new(geom(100.0, 8.0));
    let mut pts = Vec::new();
    assert!(!p.outline(&mut pts));
    p.fill_still();
    assert!(p.outline(&mut pts));
    // 50 upper points + 2 end points + 50 lower points
    assert_eq!(pts.len(), 102);
    let top = pts[1..51].iter().map(|p| p.1).fold(f32::MAX, f32::min);
    assert!(top < 100.0 - 3.0);
    // the lower edge (right to left) is at most 1.2 px under each column's base (top + dip)
    let n = p.heights().len();
    for (j, pt) in pts[52..].iter().enumerate() {
        let base = 100.0 + p.dip(n - 1 - j);
        assert!(
            pt.1 <= base + 1.2 + 1e-4,
            "lower point {j}: {} > {}",
            pt.1,
            base + 1.2
        );
    }
}

#[test]
fn knocking_conserves_the_taken_snow_as_loose_pieces() {
    let mut rng = EffectsRng::new(7);
    let mut p = Pile::new(geom(100.0, 8.0));
    p.fill_still();
    // columns under 0.4 are left alone
    let knockable: f32 = p.heights().iter().filter(|h| **h >= 0.4).sum();
    let total: f32 = p.heights().iter().sum();
    let mut out = Vec::new();
    p.knock(0.5, 2.0, None, &mut rng, &mut out);
    let left: f32 = p.heights().iter().sum();
    assert!((left - (total - knockable * 0.5)).abs() < 1e-3);
    assert!(out.len() as f32 >= (knockable * 0.5) / 1.6);
    assert!(out.iter().all(|f| f.loose && (f.alpha - 0.85).abs() < 1e-6));
}

#[test]
fn a_shrinking_room_sends_the_excess_falling() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut out = Vec::new();
    let g = geom(100.0, 8.0);
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    piles.iter_mut().for_each(Pile::fill_still);
    let before: f32 = piles.iter().map(|p| p.heights().iter().sum::<f32>()).sum();
    let covered = LedgeGeom { room: 1.0, ..g };
    piles.sync([(1, covered)].into_iter(), &mut rng, &mut out);
    let after: f32 = piles.iter().map(|p| p.heights().iter().sum::<f32>()).sum();
    assert!(after < before, "clamped");
    assert!(
        !out.is_empty() && out.iter().all(|f| f.loose),
        "the excess falls as loose snow"
    );
}

#[test]
fn a_sub_threshold_drift_keeps_the_pile_anchored() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut out = Vec::new();
    let g = geom(100.0, 8.0);
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    // creeping by 0.01 px a frame within the tolerance: the anchor does not walk
    for step in 1..=4 {
        let drifted = LedgeGeom {
            x: g.x + step as f32 * 0.01,
            ..g
        };
        piles.sync([(1, drifted)].into_iter(), &mut rng, &mut out);
    }
    assert_eq!(piles.iter().next().expect("the pile").geom.x, g.x);
    // the drift adds up against the anchor: past the tolerance the pile drops and re-anchors where the ledge is
    for step in 5..=10 {
        let drifted = LedgeGeom {
            x: g.x + step as f32 * 0.01,
            ..g
        };
        piles.sync([(1, drifted)].into_iter(), &mut rng, &mut out);
    }
    assert!(piles.iter().next().expect("the pile").geom.x > g.x + 0.05);
}

#[test]
fn a_knock_share_above_one_takes_everything_and_no_more() {
    let mut rng = EffectsRng::new(7);
    let mut p = Pile::new(geom(100.0, 8.0));
    p.fill_still();
    let mut out = Vec::new();
    p.knock(3.0, 0.0, None, &mut rng, &mut out);
    assert!(p.heights().iter().all(|h| *h >= 0.0));
}

/// Four ledges, each with a full pile (about 700 flakes of snow), side by side.
fn four_full_piles(rng: &mut EffectsRng) -> (Piles, [LedgeGeom; 4]) {
    let g = |i: usize| LedgeGeom {
        x: 50.0 + i as f32 * 500.0,
        top: 100.0,
        w: 400.0,
        max: 14.0,
        room: 1000.0,
        outline: Outline::Rounded(8.0),
    };
    let geoms = [g(0), g(1), g(2), g(3)];
    let mut piles = Piles::new();
    piles.sync(
        geoms.iter().enumerate().map(|(i, g)| (i as u64, *g)),
        rng,
        &mut Vec::new(),
    );
    piles.iter_mut().for_each(Pile::fill_still);
    (piles, geoms)
}

fn snow_in(piles: &Piles) -> Vec<f32> {
    piles
        .iter()
        .map(|p| p.heights().iter().sum::<f32>())
        .collect()
}

fn thrown_over(out: &[Piece], g: &LedgeGeom) -> usize {
    out.iter().filter(|p| p.x >= g.x && p.x < g.x + g.w).count()
}

/// Jonas, 2026-12-18: snow is never thinned. A resize that moves every pile with more snow than the room: as much as fits
/// falls, the same share of each pile, and the rest stays piled on its box (at its new place).
#[test]
fn what_does_not_fit_stays_piled_on_its_box() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let before = snow_in(&piles);
    let flakes: usize = piles.iter().map(Pile::flakes).sum();
    assert!(flakes > 2000, "more than the room: {flakes}");
    piles.set_limit(770);
    let mut out = Vec::new();
    piles.sync(
        geoms
            .iter()
            .enumerate()
            .map(|(i, g)| (i as u64, LedgeGeom { x: g.x + 3.0, ..*g })),
        &mut rng,
        &mut out,
    );
    assert!(out.len() <= 770, "within the room: {}", out.len());
    assert!(out.len() > 700, "as much as fits falls: {}", out.len());
    let after = snow_in(&piles);
    assert_eq!(piles.lost(), 0.0, "nothing is lost while the boxes exist");
    for i in 0..4 {
        assert!(
            after[i] > 0.0 && after[i] < before[i],
            "pile {i} kept some and shed some"
        );
        // Fair: the same share of each pile fell.
        let share = 1.0 - after[i] / before[i];
        let first = 1.0 - after[0] / before[0];
        assert!(
            (share - first).abs() < 0.05,
            "pile {i} shed {share}, pile 0 {first}"
        );
        let n = thrown_over(&out, &geoms[i]);
        assert!(
            (n as f32 - out.len() as f32 / 4.0).abs() < 0.1 * out.len() as f32 / 4.0,
            "pile {i} threw {n}"
        );
        // The pile is at its new place.
        assert_eq!(piles.iter().nth(i).unwrap().geom.x, geoms[i].x + 3.0);
        // Nothing missing: each flake stands for at most SNOW_PER_FLAKE.
        assert!(
            (before[i] - after[i]) <= n as f32 * SNOW_PER_FLAKE + 1.0
                && (before[i] - after[i]) > 0.8 * n as f32 * SNOW_PER_FLAKE - 3.0,
            "pile {i}: {} px gone for {n} flakes",
            before[i] - after[i]
        );
    }
    // The rest falls on the next frames, as room frees (the layer moves the piles again by then: here, one more reflow
    // a frame).
    piles.set_limit(900);
    for k in 2..12 {
        out.clear();
        piles.sync(
            geoms.iter().enumerate().map(|(i, g)| {
                (
                    i as u64,
                    LedgeGeom {
                        x: g.x + 3.0 * k as f32,
                        ..*g
                    },
                )
            }),
            &mut rng,
            &mut out,
        );
        assert!(out.len() <= 900);
    }
    assert!(
        snow_in(&piles).iter().all(|h| *h < 0.5),
        "all of it falls once there is room: {:?}",
        snow_in(&piles)
    );
}

/// With room, all of it falls off (the rule).
#[test]
fn all_of_it_falls_when_there_is_room() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let flakes: usize = piles.iter().map(Pile::flakes).sum();
    piles.set_limit(flakes + 10);
    let mut out = Vec::new();
    piles.sync(
        geoms
            .iter()
            .enumerate()
            .map(|(i, g)| (i as u64, LedgeGeom { x: g.x + 3.0, ..*g })),
        &mut rng,
        &mut out,
    );
    assert!(snow_in(&piles).iter().all(|h| *h < 0.01));
    assert!(out.len() >= flakes - 4 * 200 / 4 && out.len() <= flakes + 10);
}

/// The only snow that is lost: piles whose ledge is gone (a view change) and that did not fit in the room.
#[test]
fn only_a_pile_without_its_box_loses_snow() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let before: f32 = snow_in(&piles).iter().sum();
    piles.set_limit(770);
    let mut out = Vec::new();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 0);
    assert!(out.len() <= 770 && out.len() > 700);
    for g in &geoms {
        let n = thrown_over(&out, g);
        assert!(
            n + 40 >= out.len() / 4 && n <= out.len() / 4 + 40,
            "a fair share each: {n} of {}",
            out.len()
        );
    }
    let lost = piles.lost();
    eprintln!(
        "lost {lost} px of {before} px ({:.0}%)",
        100.0 * lost / before
    );
    assert!(lost > 0.0 && lost < before);
}

/// Hidden: reflows pile up in `out` without ever passing the room, and nothing is lost while the boxes exist.
#[test]
fn repeated_reflows_stay_within_the_room() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(770);
    let mut out = Vec::new();
    for k in 1..=20 {
        piles.sync(
            geoms.iter().enumerate().map(|(i, g)| {
                (
                    i as u64,
                    LedgeGeom {
                        x: g.x + k as f32 * 3.0,
                        ..*g
                    },
                )
            }),
            &mut rng,
            &mut out,
        );
        assert!(out.len() <= 770, "reflow {k}: {}", out.len());
    }
    assert_eq!(piles.lost(), 0.0);
}

/// A knock (a shake, a brush) never takes more than `out` has room for: the rest stays in its column.
#[test]
fn a_knock_stays_within_the_room() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, _) = four_full_piles(&mut rng);
    let before: f32 = snow_in(&piles).iter().sum();
    piles.set_limit(50);
    let mut out = Vec::new();
    piles.knock_all(1.0, 0.0, &mut rng, &mut out);
    assert!(out.len() <= 50, "{}", out.len());
    let after: f32 = snow_in(&piles).iter().sum();
    assert!(
        after > before - 50.0 * SNOW_PER_FLAKE - 1.0,
        "nothing vanished: {before} -> {after}"
    );
}
