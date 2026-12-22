//! Which scene the shared seasonal calendar gives a day (spec §13). Pure: no clock, no I/O, no gpui.

use jiff::civil::Date;

use super::sim::Scene;
use super::sim::holidays;
use crate::seasonal::calendar::{Theme, theme_for, window_of};

/// The scene a theme has, shipped or not.
pub fn scene_of(theme: Theme) -> Scene {
    match theme {
        Theme::Winter => Scene::Winter,
        Theme::NewYear => Scene::NewYear,
        Theme::Valentines => Scene::Valentines,
        Theme::AprilFools => Scene::AprilFools,
        Theme::Easter => Scene::Easter,
        Theme::WalpurgisNight => Scene::Walpurgis,
        Theme::Midsummer => Scene::Midsummer,
        Theme::Halloween => Scene::Halloween,
        Theme::Lucia => Scene::Lucia,
        Theme::Christmas => Scene::Christmas,
        Theme::Birthday => Scene::Birthday,
    }
}

impl Scene {
    /// The scene a theme draws: its own once its slice has shipped (`holidays::ready`), else none.
    pub fn for_theme(theme: Theme) -> Option<Scene> {
        Some(scene_of(theme)).filter(|s| holidays::ready(*s))
    }
}

/// The scene on `date`: the winning theme's own once it is ready, else plain winter snow on any day inside winter's
/// window (Jonas, 2026-12-19: a holiday inside winter snows as winter until its effect ships). The sounds' theme of the
/// day is not changed.
pub fn scene_for(date: Date) -> Option<Scene> {
    let theme = theme_for(date)?;
    Scene::for_theme(theme).or_else(|| window_of(Theme::Winter, date).map(|_| Scene::Winter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn scene_for_follows_the_calendar() {
        for day in [date(2027, 11, 30), date(2028, 1, 7)] {
            assert_eq!(scene_for(day), None, "{day}");
        }
        for day in [date(2027, 12, 1), date(2027, 12, 20), date(2028, 1, 6)] {
            assert_eq!(scene_for(day), Some(Scene::Winter), "{day}");
        }
        // A day with no theme has no scene.
        assert_eq!(theme_for(date(2029, 3, 3)), None);
        assert_eq!(scene_for(date(2029, 3, 3)), None);
    }

    #[test]
    fn a_theme_has_its_own_scene_once_ready() {
        for &theme in Theme::ALL {
            assert_eq!(
                Scene::for_theme(theme).is_some(),
                holidays::ready(scene_of(theme)),
                "{theme:?}"
            );
            if let Some(s) = Scene::for_theme(theme) {
                assert_eq!(s, scene_of(theme));
            }
        }
        // Every scene but winter belongs to exactly one theme.
        for scene in Scene::ALL {
            let n = Theme::ALL.iter().filter(|t| scene_of(**t) == scene).count();
            assert_eq!(n, 1, "{scene:?}");
        }
    }

    /// Lucia, Christmas and New Year keep their sounds theme and snow as winter until their slice ships, then draw their
    /// own scene.
    #[test]
    fn winter_days_snow_until_their_holiday_is_ready() {
        let mut day = date(2027, 12, 1);
        while day <= date(2028, 1, 6) {
            let theme = theme_for(day).expect("winter has a theme every day");
            let own = scene_of(theme);
            let want = if holidays::ready(own) {
                own
            } else {
                Scene::Winter
            };
            assert_eq!(scene_for(day), Some(want), "{day}");
            day = day.tomorrow().unwrap();
        }
    }

    /// A holiday outside winter draws nothing until its slice ships (so this test needs no edit when one does).
    #[test]
    fn outside_winter_a_holiday_waits_for_its_slice() {
        let mut firsts = Vec::new();
        let mut day = date(2028, 1, 7);
        while day < date(2028, 11, 30) {
            if let Some(theme) = theme_for(day)
                && !firsts.iter().any(|(t, _)| *t == theme)
            {
                firsts.push((theme, day));
            }
            day = day.tomorrow().unwrap();
        }
        assert!(firsts.len() >= 7, "{firsts:?}");
        for (theme, first) in firsts {
            assert!(window_of(Theme::Winter, first).is_none(), "{theme:?}");
            let scene = scene_of(theme);
            assert_eq!(
                scene_for(first).is_none(),
                !holidays::ready(scene),
                "{theme:?}"
            );
            if holidays::ready(scene) {
                assert_eq!(scene_for(first), Some(scene), "{theme:?}");
            }
        }
    }
}
