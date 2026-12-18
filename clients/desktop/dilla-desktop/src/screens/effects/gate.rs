//! Temporary: Phase B replaces this with `effects::scene_for` over the seasonal-sounds resolver.
use super::sim::Scene;

pub const WINTER_FROM: (i8, i8) = (12, 1);
pub const WINTER_THROUGH: (i8, i8) = (1, 6);

/// 1 Dec through 6 Jan, local date (the range wraps the new year).
pub fn winter_on(date: jiff::civil::Date) -> bool {
    let md = (date.month(), date.day());
    md >= WINTER_FROM || md <= WINTER_THROUGH
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EffectsGate {
    #[default]
    Auto,
    On(jiff::civil::Date),
    Off,
}

/// `test_build` = cfg!(any(test, feature = "test-hooks")): Auto never uses the clock there.
pub fn scene_for(gate: EffectsGate, today: jiff::civil::Date, test_build: bool) -> Option<Scene> {
    let date = match gate {
        EffectsGate::Off => return None,
        EffectsGate::On(d) => d,
        EffectsGate::Auto if test_build => return None,
        EffectsGate::Auto => today,
    };
    winter_on(date).then_some(Scene::Winter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn winter_is_1_dec_to_6_jan() {
        assert!(!winter_on(date(2026, 11, 30)));
        assert!(winter_on(date(2026, 12, 1)));
        assert!(winter_on(date(2026, 12, 31)));
        assert!(winter_on(date(2027, 1, 1)));
        assert!(winter_on(date(2027, 1, 6)));
        assert!(!winter_on(date(2027, 1, 7)));
        assert!(!winter_on(date(2027, 7, 1)));
    }

    #[test]
    fn tests_never_snow_by_the_real_clock() {
        let dec = date(2026, 12, 18);
        assert_eq!(scene_for(EffectsGate::Auto, dec, true), None);
        assert_eq!(
            scene_for(EffectsGate::Auto, dec, false),
            Some(Scene::Winter)
        );
        // The flag the layer will pass is true in this build, so the real clock never snows here.
        let test_build = cfg!(any(test, feature = "test-hooks"));
        assert_eq!(scene_for(EffectsGate::Auto, dec, test_build), None);
        for tb in [true, false] {
            assert_eq!(
                scene_for(EffectsGate::On(date(2026, 12, 24)), dec, tb),
                Some(Scene::Winter)
            );
            assert_eq!(scene_for(EffectsGate::On(date(2027, 2, 1)), dec, tb), None);
            assert_eq!(scene_for(EffectsGate::Off, dec, tb), None);
        }
    }
}
