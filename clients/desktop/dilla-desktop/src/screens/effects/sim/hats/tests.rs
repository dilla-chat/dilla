use super::*;
use crate::screens::effects::sim::pile::Outline;
use crate::screens::effects::sim::spots::Role;

fn avatar(key: u64, top: f32, w: f32) -> Spot {
    Spot {
        key,
        x: 80.0,
        top,
        w,
        room: 6.0,
        outline: Outline::Circle,
        role: Role::Avatar,
        layer: 0,
        opacity: 1.0,
    }
}

fn row() -> Vec<Spot> {
    vec![
        avatar(1, 100.0, 30.0),
        avatar(2, 160.0, 30.0),
        avatar(3, 220.0, 28.0),
        avatar(4, 280.0, 24.0),
        Spot {
            role: Role::Composer,
            outline: Outline::Rounded(8.0),
            ..avatar(5, 400.0, 600.0)
        },
    ]
}

#[test]
fn every_wearing_avatar_gets_one_hat() {
    let mut rng = EffectsRng::new(1);
    let mut hats = Hats::new(HAT_RULES);
    let spots = row();
    hats.sync(&spots, &mut rng);
    hats.sync(&spots, &mut rng);
    let worn: Vec<WornHat> = hats.worn().collect();
    let mut keys: Vec<u64> = worn.iter().map(|h| h.key).collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![1, 2, 3],
        "one each, not on the 24 px one or the composer"
    );
    for h in &worn {
        let s = spots.iter().find(|s| s.key == h.key).unwrap();
        assert_eq!(h.s, s.scale(), "at the design size");
        assert!(h.tilt.abs() <= 0.2);
        assert!(
            h.y < s.top + s.w / 2.0 && h.x < s.x + s.w / 2.0,
            "on the upper left rim"
        );
        assert!(hats.wears(h.key));
    }
    assert!(!hats.wears(4));
    // An avatar that goes takes its hat.
    hats.sync(&spots[1..], &mut rng);
    assert!(!hats.wears(1));
    assert_eq!(hats.len(), 2);
}

/// For Jonas 6, (b): worn things follow their ledge.
#[test]
fn a_hat_follows_its_avatar_when_it_scrolls() {
    let mut rng = EffectsRng::new(2);
    let mut hats = Hats::new(HAT_RULES);
    let mut spots = row();
    hats.sync(&spots, &mut rng);
    let before: Vec<WornHat> = hats.worn().collect();
    for s in &mut spots {
        s.top -= 37.5;
    }
    hats.sync(&spots, &mut rng);
    let after: Vec<WornHat> = hats.worn().collect();
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a.key, b.key);
        assert!(
            (a.y - 37.5 - b.y).abs() < 1e-4 && a.x == b.x,
            "it moved with its avatar"
        );
        assert_eq!(
            (a.tilt, a.variant, a.scale),
            (b.tilt, b.variant, b.scale),
            "the same hat"
        );
    }
}

#[test]
fn a_knocked_hat_falls_as_a_body_and_comes_back() {
    let mut rng = EffectsRng::new(3);
    let mut hats = Hats::new(HAT_RULES);
    let spots = row();
    hats.sync(&spots, &mut rng);
    let mut bodies = Bodies::new();
    // The pointer on the first hat's anchor takes it at once.
    let first = hats.worn().find(|h| h.key == 1).unwrap();
    hats.brush((first.x, first.y), 1.2, &mut bodies, &mut rng);
    assert_eq!(bodies.len(), 1, "one body");
    assert!(
        !hats.wears(1) && hats.wears(2) && hats.wears(3),
        "only that one"
    );
    let b = *bodies.iter().next().unwrap();
    assert_eq!((b.x, b.y), (first.x, first.y));
    assert_eq!(
        body_look(b.item),
        (first.variant, (first.s * 1000.0).round() / 1000.0)
    );
    assert!(hats.moving());
    // It falls, leaves, and the hat comes back within 6.2 s, popping in.
    let mut seen_pop = false;
    for _ in 0..(6600.0 / 16.7) as usize {
        hats.step(16.7, 1.0, &mut bodies, &mut rng);
        bodies.step(1.0, 600.0);
        seen_pop |= hats.worn().any(|h| h.key == 1 && h.scale < 1.0);
    }
    assert!(bodies.is_empty(), "the body left below");
    assert!(hats.wears(1) && seen_pop, "it came back, popping in");
    // A knock wobbles every hat and never takes them all.
    for seed in 0..32 {
        let mut rng = EffectsRng::new(seed);
        let mut hats = Hats::new(Rules {
            chance: 1.0,
            ..HAT_RULES
        });
        hats.sync(&spots, &mut rng);
        let mut bodies = Bodies::new();
        hats.knock(1.0, 3.2, &mut rng);
        assert!(hats.worn().all(|h| h.wobble == 1.0));
        for _ in 0..40 {
            hats.step(16.7, 1.0, &mut bodies, &mut rng);
        }
        assert_eq!(bodies.len(), 2, "seed {seed}: two of three flew");
        assert_eq!(hats.worn().count(), 1);
    }
}

/// While paused (no step, no randomness): the hats follow their avatars, a gone avatar's hat goes, and no hat is added.
#[test]
fn follow_moves_and_drops_hats_but_adds_none() {
    let mut rng = EffectsRng::new(9);
    let mut hats = Hats::new(HAT_RULES);
    let mut spots = row();
    hats.sync(&spots, &mut rng);
    let before: Vec<WornHat> = hats.worn().collect();
    for s in &mut spots {
        s.top += 50.0;
    }
    spots.retain(|s| s.key != 2);
    spots.push(avatar(9, 500.0, 30.0));
    hats.follow(&spots);
    let after: Vec<WornHat> = hats.worn().collect();
    assert!(!hats.wears(2), "its avatar went");
    assert!(!hats.wears(9), "a new avatar waits for a step");
    for a in &after {
        let b = before.iter().find(|b| b.key == a.key).unwrap();
        assert!((a.y - b.y - 50.0).abs() < 1e-4 && (a.tilt, a.variant) == (b.tilt, b.variant));
    }
    assert_eq!(after.len(), before.len() - 1);
}

/// A new message's hat comes in with it; the hats above stay as they are.
#[test]
fn a_hat_is_as_faint_as_its_avatar() {
    let mut rng = EffectsRng::new(4);
    let mut hats = Hats::new(HAT_RULES);
    let mut spots = row();
    hats.sync(&spots, &mut rng);
    spots.push(Spot {
        opacity: 0.0,
        ..avatar(9, 340.0, 30.0)
    });
    let of = |hats: &Hats, key| hats.worn().find(|h| h.key == key).unwrap().opacity;
    for opacity in [0.0, 0.4, 1.0] {
        spots.last_mut().unwrap().opacity = opacity;
        hats.sync(&spots, &mut rng);
        assert_eq!(of(&hats, 9), opacity);
        assert_eq!(of(&hats, 1), 1.0, "one that was there does not blink");
    }
}

/// Review focus 3: the pointer and a shake throw no hat off an avatar that is still fading in.
#[test]
fn a_hat_still_fading_in_does_not_fly() {
    let mut rng = EffectsRng::new(5);
    let mut bodies = Bodies::new();
    let mut hats = Hats::new(Rules {
        chance: 1.0,
        ..HAT_RULES
    });
    let faint: Vec<Spot> = row()
        .into_iter()
        .map(|s| Spot { opacity: 0.4, ..s })
        .collect();
    hats.sync(&faint, &mut rng);
    let first = hats.worn().find(|h| h.key == 1).unwrap();
    hats.brush((first.x, first.y), 1.2, &mut bodies, &mut rng);
    assert!(
        hats.wears(1) && bodies.is_empty(),
        "the pointer leaves it on"
    );
    hats.knock(1.0, 3.2, &mut rng);
    for _ in 0..40 {
        hats.step(16.7, 1.0, &mut bodies, &mut rng);
    }
    assert!(bodies.is_empty(), "no hat at full strength falls off it");
    // Once the avatar is in, the pointer takes the hat as ever.
    let mut hats = Hats::new(HAT_RULES);
    hats.sync(&faint, &mut rng);
    hats.sync(&row(), &mut rng);
    hats.brush((first.x, first.y), 1.2, &mut bodies, &mut rng);
    assert_eq!(bodies.len(), 1);
}

/// In the last frames of its avatar's entrance a hat looks whole: shaken off then, it falls as any other and does not just
/// vanish. A fainter one goes without a body.
#[test]
fn a_hat_all_but_faded_in_falls_as_a_whole_one() {
    for (opacity, falls) in [(0.96, true), (0.9, false)] {
        let mut rng = EffectsRng::new(5);
        let mut bodies = Bodies::new();
        let mut hats = Hats::new(Rules {
            chance: 1.0,
            ..HAT_RULES
        });
        let spots: Vec<Spot> = row().into_iter().map(|s| Spot { opacity, ..s }).collect();
        hats.sync(&spots, &mut rng);
        let gone = hats.knock(1.0, 3.2, &mut rng);
        assert!(gone > 0);
        for _ in 0..40 {
            hats.step(16.7, 1.0, &mut bodies, &mut rng);
        }
        assert_eq!(hats.worn().count(), 3 - gone, "the knocked hats are off");
        assert_eq!(bodies.len(), if falls { gone } else { 0 }, "at {opacity}");
        // The pointer takes the one and leaves the other.
        let mut hats = Hats::new(HAT_RULES);
        hats.sync(&spots, &mut rng);
        let first = hats.worn().find(|h| h.key == 1).unwrap();
        hats.brush((first.x, first.y), 1.2, &mut Bodies::new(), &mut rng);
        assert_eq!(hats.wears(1), !falls, "the pointer at {opacity}");
    }
}
