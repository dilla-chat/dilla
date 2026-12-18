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

/// Jonas, 2026-12-18: snow of a view that is gone falls over the next frames as room frees; none is lost.
#[test]
fn a_gone_views_snow_falls_over_time() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let before: f32 = snow_in(&piles).iter().sum();
    piles.set_limit(770);
    let mut out = Vec::new();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.iter().count(), 0, "not drawn");
    assert_eq!(piles.orphans(), 4, "kept, to fall");
    assert!(out.len() <= 770 && out.len() > 700, "{}", out.len());
    let mut thrown = out.len();
    let mut per_pile = [0usize; 4];
    for g in 0..4 {
        per_pile[g] += thrown_over(&out, &geoms[g]);
    }
    let mut frames = 1;
    while piles.orphans() > 0 && frames < 200 {
        // A frame later: what fell has gone (the field's room is free again).
        out.clear();
        piles.sync(std::iter::empty(), &mut rng, &mut out);
        assert!(out.len() <= 770);
        thrown += out.len();
        for g in 0..4 {
            per_pile[g] += thrown_over(&out, &geoms[g]);
        }
        frames += 1;
    }
    assert_eq!(piles.orphans(), 0, "the queue empties");
    assert_eq!(piles.lost(), 0.0, "nothing is lost");
    // The bounds are exact: a column's last flake rounds up (at most one flake per column more), and a column under
    // KNOCK_MIN_H is not shed (at most that much per column less).
    let columns: f32 = geoms.iter().map(|g| columns(g.w) as f32).sum();
    let fell = thrown as f32 * SNOW_PER_FLAKE;
    assert!(
        fell >= before - columns * KNOCK_MIN_H && fell <= before + columns * SNOW_PER_FLAKE,
        "all of it fell: {fell} of {before}"
    );
    for g in 0..4 {
        assert!(
            per_pile[g] > thrown / 4 - thrown / 20,
            "pile {g} fell its share: {per_pile:?}"
        );
    }
    eprintln!("drain: {frames} frames of room 770 for {thrown} flakes");
}

/// A further view change appends to the queue.
#[test]
fn a_second_view_change_appends_to_the_queue() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(300);
    let mut out = Vec::new();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.orphans(), 4);
    // The next view has piles of its own, keyed differently, and then goes too.
    out.clear();
    piles.sync(
        geoms.iter().enumerate().map(|(i, g)| (10 + i as u64, *g)),
        &mut rng,
        &mut out,
    );
    piles.iter_mut().for_each(Pile::fill_still);
    out.clear();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.orphans(), 8, "the two views' piles wait together");
    assert_eq!(piles.lost(), 0.0);
}

/// More gone piles than the queue holds: the oldest are released, and it is counted.
#[test]
fn an_overflowing_queue_releases_the_oldest() {
    let mut rng = EffectsRng::new(5);
    let g = |i: usize| LedgeGeom {
        x: 10.0 + i as f32 * 30.0,
        top: 100.0,
        w: 25.0,
        max: 8.0,
        room: 100.0,
        outline: Outline::Rounded(0.0),
    };
    let mut piles = Piles::new();
    piles.sync(
        (0..300).map(|i| (i as u64, g(i))),
        &mut rng,
        &mut Vec::new(),
    );
    piles.iter_mut().for_each(Pile::fill_still);
    piles.set_limit(0);
    piles.sync(std::iter::empty(), &mut rng, &mut Vec::new());
    assert_eq!(piles.orphans(), MAX_ORPHANS);
    assert!(piles.lost() > 0.0, "the oldest 44 were released");
}

/// A key that comes back takes its snow back (no view change after all).
#[test]
fn a_key_that_returns_takes_its_snow_back() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let before = snow_in(&piles);
    piles.set_limit(0);
    let mut out = Vec::new();
    piles.sync(std::iter::empty(), &mut rng, &mut out);
    assert_eq!(piles.orphans(), 4);
    piles.sync(
        geoms.iter().enumerate().map(|(i, g)| (i as u64, *g)),
        &mut rng,
        &mut out,
    );
    assert_eq!(piles.orphans(), 0);
    assert!(out.is_empty());
    let after = snow_in(&piles);
    for i in 0..4 {
        assert!(
            (after[i] - before[i]).abs() < 1e-2,
            "{i}: {} vs {}",
            before[i],
            after[i]
        );
    }
}

/// A ledge that shrinks below the minimum width is gone, and its snow waits as an orphan (M3).
#[test]
fn a_ledge_that_shrinks_away_keeps_its_snow_to_fall() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(0);
    piles.sync(
        std::iter::once((
            0u64,
            LedgeGeom {
                w: 10.0,
                ..geoms[0]
            },
        )),
        &mut rng,
        &mut Vec::new(),
    );
    assert_eq!(piles.orphans(), 4);
    assert_eq!(piles.lost(), 0.0);
}

/// I-A: while nothing may fall (limit 0: a viewer, a covering card, Still) a reflow sheds nothing: the piles follow their
/// boxes with all their snow.
#[test]
fn with_no_room_a_reflow_sheds_nothing() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    let before = snow_in(&piles);
    piles.set_limit(0);
    let mut out = Vec::new();
    piles.sync(
        geoms
            .iter()
            .enumerate()
            .map(|(i, g)| (i as u64, LedgeGeom { x: g.x + 9.0, ..*g })),
        &mut rng,
        &mut out,
    );
    assert!(out.is_empty());
    let after = snow_in(&piles);
    for i in 0..4 {
        assert!((after[i] - before[i]).abs() < 1e-2);
    }
}

/// I-B: a ledge that changes width keeps the same amount of snow (its area): narrower piles grow taller.
#[test]
fn a_width_change_keeps_the_amount_of_snow() {
    for (w0, w1) in [
        (400.0, 200.0),
        (200.0, 400.0),
        (400.0, 333.0),
        (120.0, 800.0),
    ] {
        let mut rng = EffectsRng::new(5);
        let g = LedgeGeom {
            w: w0,
            max: 14.0,
            room: 1000.0,
            ..geom(w0, 14.0)
        };
        let mut piles = Piles::new();
        piles.sync([(1, g)].into_iter(), &mut rng, &mut Vec::new());
        piles.iter_mut().for_each(Pile::fill_still);
        let area = |piles: &Piles| {
            piles
                .iter()
                .map(|p| p.heights().iter().sum::<f32>() * p.geom.w / p.heights().len() as f32)
                .sum::<f32>()
        };
        let before = area(&piles);
        piles.set_limit(0);
        let mut out = Vec::new();
        piles.sync(
            [(1, LedgeGeom { w: w1, ..g })].into_iter(),
            &mut rng,
            &mut out,
        );
        assert!(out.is_empty());
        let after = area(&piles);
        assert!(
            (after - before).abs() < 1e-2 * before.max(1.0),
            "{w0} to {w1}: {before} vs {after}"
        );
    }
}

/// I-C: snow over its cap (waiting to fall) is not drawn over the cap.
#[test]
fn snow_over_its_cap_is_drawn_at_the_cap() {
    let mut rng = EffectsRng::new(5);
    let g = LedgeGeom {
        max: 14.0,
        room: 1000.0,
        ..geom(100.0, 14.0)
    };
    let mut piles = Piles::new();
    piles.sync([(1, g)].into_iter(), &mut rng, &mut Vec::new());
    piles.iter_mut().for_each(Pile::fill_still);
    piles.set_limit(0);
    let tight = LedgeGeom { room: 4.0, ..g };
    piles.sync([(1, tight)].into_iter(), &mut rng, &mut Vec::new());
    let p = piles.iter().next().unwrap();
    assert!(
        p.heights().iter().any(|h| *h > 4.5),
        "the snow is still stored"
    );
    let mut outline = Vec::new();
    assert!(p.outline(&mut outline));
    let top = outline.iter().map(|(_, y)| *y).fold(f32::MAX, f32::min);
    assert!(top >= g.top - 4.0 - 0.01, "drawn over the cap: {top}");
}

/// I-D: what is left in a pile that still has its box stays there until the next reflow; only snow over the cap falls.
#[test]
fn the_leftover_stays_piled_until_the_next_reflow() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(770);
    let moved: Vec<(u64, LedgeGeom)> = geoms
        .iter()
        .enumerate()
        .map(|(i, g)| (i as u64, LedgeGeom { x: g.x + 3.0, ..*g }))
        .collect();
    piles.sync(moved.iter().copied(), &mut rng, &mut Vec::new());
    let after = snow_in(&piles);
    piles.set_limit(900);
    for _ in 0..10 {
        let mut out = Vec::new();
        piles.sync(moved.iter().copied(), &mut rng, &mut out);
        assert!(out.is_empty());
    }
    assert_eq!(snow_in(&piles), after);
}

/// M1: random rounding makes no snow: what left the piles is what the flakes stand for, over many seeds.
#[test]
fn rounding_does_not_make_snow() {
    for seed in 1..20 {
        let mut rng = EffectsRng::new(seed);
        let (mut piles, geoms) = four_full_piles(&mut rng);
        let before: f32 = snow_in(&piles).iter().sum();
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
        let after: f32 = snow_in(&piles).iter().sum();
        let thrown = out.len() as f32 * SNOW_PER_FLAKE;
        assert!(
            (before - (after + thrown)).abs() < 0.02 * before,
            "seed {seed}: {before} vs {after} + {thrown}"
        );
        // M2: the room is used (the second pass hands on what rounding left).
        assert!(out.len() >= 745, "seed {seed}: {}", out.len());
    }
}

/// M5: a drag-resize reshapes the columns in place: nothing is allocated once they have been as wide.
#[test]
fn reshaping_allocates_nothing_after_the_first_reflows() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(0);
    let caps = |piles: &Piles| -> Vec<usize> {
        piles.entries.iter().map(|e| e.pile.h.capacity()).collect()
    };
    let step = |piles: &mut Piles, rng: &mut EffectsRng, k: usize| {
        let w = if k.is_multiple_of(2) {
            400.0
        } else {
            220.0 + (k % 5) as f32 * 20.0
        };
        piles.sync(
            geoms.iter().enumerate().map(|(i, g)| {
                (
                    i as u64,
                    LedgeGeom {
                        w,
                        x: g.x + k as f32,
                        ..*g
                    },
                )
            }),
            rng,
            &mut Vec::new(),
        );
    };
    for k in 0..4 {
        step(&mut piles, &mut rng, k);
    }
    let warm = caps(&piles);
    for k in 4..24 {
        step(&mut piles, &mut rng, k);
    }
    assert_eq!(caps(&piles), warm);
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

/// A knock over the room shares it: every pile gives up some snow, and none much more than the mean share (not the first
/// piles all of it and the last nothing).
#[test]
fn a_room_limited_knock_is_shared_between_the_piles() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, _) = four_full_piles(&mut rng);
    let before = snow_in(&piles);
    piles.set_limit(100);
    let mut out = Vec::new();
    piles.knock_all(0.75, 0.0, &mut rng, &mut out);
    assert!(out.len() <= 100 && out.len() > 80, "{}", out.len());
    let after = snow_in(&piles);
    let taken: Vec<f32> = before
        .iter()
        .zip(&after)
        .map(|(b, a)| (b - a) / b)
        .collect();
    let mean = taken.iter().sum::<f32>() / taken.len() as f32;
    for t in &taken {
        assert!(*t > 0.0, "every pile gives up some: {taken:?}");
        assert!(
            *t <= 1.5 * mean,
            "none gives much more than the mean: {taken:?}"
        );
    }
}

/// A room between the snow's flakes and the whole-flake count (each column rounds up to one) is still shared fairly: the
/// rounding is decided on the flake count, not on the snow.
#[test]
fn a_knock_with_a_room_between_snow_and_flake_count_is_shared() {
    let mut rng = EffectsRng::new(6);
    let (mut piles, _) = four_full_piles(&mut rng);
    // Thin snow (just over what a knock takes): every column rounds up to a whole flake, so the band is wide.
    for e in &mut piles.entries {
        e.pile.h.fill(0.5);
    }
    let share = 0.75;
    let snow: f32 = piles.entries.iter().map(|e| e.pile.knockable()).sum();
    let count: usize = piles
        .entries
        .iter()
        .map(|e| e.pile.flakes_at(share, false))
        .sum();
    let room = (snow * share / SNOW_PER_FLAKE) as usize + 3;
    assert!(room < count, "the band exists: {room} < {count}");
    let before = snow_in(&piles);
    piles.set_limit(room);
    let mut out = Vec::new();
    piles.knock_all(share, 0.0, &mut rng, &mut out);
    let after = snow_in(&piles);
    let taken: Vec<f32> = before
        .iter()
        .zip(&after)
        .map(|(b, a)| (b - a) / b)
        .collect();
    let mean = taken.iter().sum::<f32>() / taken.len() as f32;
    for t in &taken {
        assert!(*t > 0.0 && *t <= 1.5 * mean, "{taken:?}");
    }
}

/// A flake meets an over-cap column at the drawn (capped) surface, not at the stored one above it: it is not absorbed in
/// the air over the visible pile, and it ends within a step of the drawn surface (and makes no snow).
#[test]
fn a_flake_lands_on_the_drawn_surface_of_an_over_cap_column() {
    let mut rng = EffectsRng::new(31);
    let g = LedgeGeom {
        x: 0.0,
        top: 100.0,
        w: 400.0,
        max: 14.0,
        room: 1000.0,
        outline: Outline::Rounded(8.0),
    };
    let mut pile = Pile::new(g);
    let c = pile.h.len() / 2;
    let cap = pile.cap(c);
    pile.h[c] = cap + 10.0;
    let x = (c as f32 + 0.5) * g.w / pile.h.len() as f32;
    let (stored, drawn) = (g.top - pile.h[c], g.top - cap);
    assert!(stored < drawn - 5.0);
    // Crossing the stored surface, high over the drawn pile: still in the air.
    assert_eq!(
        pile.land(x, stored - 0.5, stored + 0.5, 1.0, &mut rng),
        Landing::Missed
    );
    // Crossing the drawn surface: it ends there (absorbed, as the column is full), within a step, never above it.
    let hit = pile.land(x, drawn - 0.5, drawn + 0.5, 1.0, &mut rng);
    assert!(
        matches!(hit, Landing::Absorbed | Landing::PassThrough),
        "{hit:?}"
    );
    assert_eq!(pile.h[c], cap + 10.0, "no snow was made or taken");
}

/// Never thinned: a flake that settles beside a column over its cap (snow waiting to fall after a narrowing) does not cut
/// that column down to the cap.
#[test]
fn a_flake_beside_an_over_cap_column_leaves_it_whole() {
    let mut rng = EffectsRng::new(32);
    let g = LedgeGeom {
        x: 0.0,
        top: 100.0,
        w: 400.0,
        max: 14.0,
        room: 1000.0,
        outline: Outline::Rounded(8.0),
    };
    let mut pile = Pile::new(g);
    let c = pile.h.len() / 2;
    pile.h[c + 1] = pile.cap(c + 1) + 10.0;
    let over = pile.h[c + 1];
    assert_eq!(land_on(&mut pile, c, 1.0, &mut rng), Landing::Settled);
    assert_eq!(pile.h[c + 1], over);
}

/// The piled total is conserved when a flake lands beside the columns a narrowing left over their cap.
#[test]
fn a_landing_after_a_narrowing_conserves_the_piled_snow() {
    let mut rng = EffectsRng::new(33);
    let g = LedgeGeom {
        x: 0.0,
        top: 100.0,
        w: 400.0,
        max: 14.0,
        room: 1000.0,
        outline: Outline::Rounded(8.0),
    };
    let mut pile = Pile::new(g);
    for c in 0..pile.h.len() {
        pile.h[c] = 0.9 * pile.cap(c);
    }
    let narrow = LedgeGeom { w: 200.0, ..g };
    pile.reshape(narrow, &mut Vec::new());
    let total = |p: &Pile| p.h.iter().sum::<f32>();
    let mid = pile.h.len() / 2;
    // One bare column among them: the flake settles there, and its neighbours are over their cap.
    pile.h[mid - 5] = 0.0;
    let before = total(&pile);
    assert!(
        (0..pile.h.len()).any(|c| pile.h[c] > pile.cap(c) + 1.0),
        "some columns are over"
    );
    assert_eq!(land_on(&mut pile, mid - 5, 1.0, &mut rng), Landing::Settled);
    assert!(
        total(&pile) >= before - 1e-3,
        "{before} -> {}",
        total(&pile)
    );
}

/// m3: the pointer is not over a gone pile's old span: a brush there sheds nothing from it.
#[test]
fn a_brush_skips_gone_piles() {
    let mut rng = EffectsRng::new(5);
    let (mut piles, geoms) = four_full_piles(&mut rng);
    piles.set_limit(0);
    piles.sync(std::iter::empty(), &mut rng, &mut Vec::new());
    assert_eq!(piles.orphans(), 4);
    piles.set_limit(900);
    let mut out = Vec::new();
    let g = geoms[1];
    piles.brush(g.x + g.w / 2.0, g.top - 5.0, 1.0, &mut rng, &mut out);
    assert!(out.is_empty(), "{}", out.len());
}
