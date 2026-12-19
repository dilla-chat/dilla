//! Shake detection from horizontal window-origin samples. Pure: time comes in as a parameter.

/// px/ms, strictly faster.
pub const MIN_SPEED: f32 = 0.35;
const SHARE_BASE: f32 = 0.3;
const SHARE_PER_SPEED: f32 = 0.25;
const SHARE_MAX: f32 = 0.75;
const PUSH_BASE: f32 = 2.0;
const PUSH_PER_SPEED: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knock {
    pub share: f32,
    pub push: f32,
}

/// The share of each pile a knock takes: min(0.75, 0.3 + speed x 0.25).
pub fn knock_share(speed: f32) -> f32 {
    SHARE_MAX.min(SHARE_BASE + speed * SHARE_PER_SPEED)
}

/// "Shake it off" (the palette command): four knocks, each taking 0.6 of what is piled, pushing alternately right and left,
/// 110 to 120 ms apart (spec §8.3, `seasons.reference.js`). Each entry is the delay in ms from the command; the window
/// does not move.
pub const COMMAND: [(f32, Knock); 4] = [
    (
        0.0,
        Knock {
            share: 0.6,
            push: 3.2,
        },
    ),
    (
        110.0,
        Knock {
            share: 0.6,
            push: -3.2,
        },
    ),
    (
        230.0,
        Knock {
            share: 0.6,
            push: 3.2,
        },
    ),
    (
        350.0,
        Knock {
            share: 0.6,
            push: -3.2,
        },
    ),
];

#[derive(Default)]
pub struct ShakeDetector {
    last_x: f32,
    last_t_ms: Option<f64>,
    /// Direction of the last fast movement (-1, 0, 1); a slow movement clears it.
    dir_was: i8,
    /// Movement reported by samples with no time since the last timed one.
    pending_dx: f32,
}

impl ShakeDetector {
    /// A horizontal origin sample. Returns the window's dx since the last sample and a knock on a reversal
    /// where both movements were faster than MIN_SPEED; push = -dir x (2 + |v| x 2).
    pub fn moved(&mut self, x: f32, t_ms: f64) -> (f32, Option<Knock>) {
        if !x.is_finite() || !t_ms.is_finite() {
            return (0.0, None);
        }
        let Some(last_t) = self.last_t_ms else {
            self.last_x = x;
            self.last_t_ms = Some(t_ms);
            return (0.0, None);
        };
        let dx = x - self.last_x;
        let dt = (t_ms - last_t) as f32;
        self.last_x = x;
        if dt <= 0.0 {
            // The move still shifts the snow, but the speed waits for a sample with time: it spans from the last
            // timed sample's x.
            self.pending_dx += dx;
            return (dx, None);
        }
        self.last_t_ms = Some(t_ms);
        let dx_timed = std::mem::take(&mut self.pending_dx) + dx;
        let v = dx_timed / dt;
        let speed = v.abs();
        if speed <= MIN_SPEED {
            self.dir_was = 0;
            return (dx, None);
        }
        let dir: i8 = if dx_timed > 0.0 { 1 } else { -1 };
        let reversed = self.dir_was != 0 && self.dir_was == -dir;
        self.dir_was = dir;
        let knock = reversed.then(|| Knock {
            share: knock_share(speed),
            push: -f32::from(dir) * (PUSH_BASE + speed * PUSH_PER_SPEED),
        });
        (dx, knock)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples every 10 ms at `v` px/ms, starting at x = 0.
    fn run(v: &[f32]) -> Vec<Option<Knock>> {
        let mut d = ShakeDetector::default();
        let mut x = 0.0;
        let mut out = vec![d.moved(x, 0.0).1];
        for (i, v) in v.iter().enumerate() {
            x += v * 10.0;
            out.push(d.moved(x, 10.0 * (i + 1) as f64).1);
        }
        out
    }

    #[test]
    fn the_command_is_four_alternating_knocks() {
        let delays: Vec<f32> = COMMAND.iter().map(|(d, _)| *d).collect();
        assert_eq!(delays, [0.0, 110.0, 230.0, 350.0]);
        for pair in COMMAND.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            assert!((110.0..=120.0).contains(&gap), "gap {gap}");
            assert!(pair[0].1.push * pair[1].1.push < 0.0, "alternating");
        }
        assert!(COMMAND[0].1.push > 0.0, "starts positive");
        assert!(COMMAND.iter().all(|(_, k)| (k.share - 0.6).abs() < 1e-6));
    }

    #[test]
    fn a_nan_sample_is_ignored() {
        let mut d = ShakeDetector::default();
        d.moved(0.0, 0.0);
        d.moved(100.0, 10.0);
        assert_eq!(d.moved(f32::NAN, 20.0), (0.0, None));
        assert_eq!(d.moved(0.0, f32::NAN.into()), (0.0, None));
    }

    /// A sample with no time still reports its move, and the next timed speed spans from the last timed sample.
    #[test]
    fn an_untimed_sample_keeps_the_speed_honest() {
        let mut d = ShakeDetector::default();
        d.moved(0.0, 0.0);
        assert_eq!(d.moved(100.0, 0.0), (100.0, None));
        // 100 + 100 px over 100 ms is 2 px/ms right; then a fast move left reverses it
        assert_eq!(d.moved(200.0, 100.0).0, 100.0);
        let (_, knock) = d.moved(0.0, 200.0);
        let k = knock.expect("a reversal");
        assert!(
            (k.share - knock_share(2.0)).abs() < 1e-6,
            "left at 2 px/ms: {}",
            k.share
        );
    }

    #[test]
    fn the_knock_share_by_speed() {
        for s in [0.2_f32, 0.35] {
            assert!(run(&[s, -s]).iter().all(Option::is_none), "{s}");
        }
        assert!((knock_share(1.0) - 0.55).abs() < 1e-6);
        assert!((knock_share(3.0) - 0.75).abs() < 1e-6);
        let k = run(&[1.0, -1.0])[2].expect("a knock");
        assert!((k.share - 0.55).abs() < 1e-5);
    }

    #[test]
    fn vertical_movement_alone_does_nothing() {
        let mut d = ShakeDetector::default();
        for i in 0..20 {
            assert_eq!(d.moved(100.0, f64::from(i) * 10.0), (0.0, None));
        }
    }

    #[test]
    fn the_push_is_the_way_the_window_was_going() {
        let right_then_left = run(&[2.0, -2.0])[2].unwrap();
        assert!(right_then_left.push > 0.0, "was going right");
        assert!((right_then_left.push - (2.0 + 2.0 * 2.0)).abs() < 1e-5);
        let left_then_right = run(&[-2.0, 2.0])[2].unwrap();
        assert!(left_then_right.push < 0.0);
    }

    #[test]
    fn a_slow_movement_between_clears_the_reversal() {
        assert!(run(&[2.0, 0.1, -2.0]).iter().all(Option::is_none));
        assert!(run(&[2.0, 2.0, -2.0])[3].is_some());
    }

    #[test]
    fn dx_is_reported_and_reset_forgets() {
        let mut d = ShakeDetector::default();
        d.moved(5.0, 0.0);
        assert_eq!(d.moved(12.0, 10.0).0, 7.0);
        d.reset();
        assert_eq!(d.moved(50.0, 20.0), (0.0, None));
    }
}
