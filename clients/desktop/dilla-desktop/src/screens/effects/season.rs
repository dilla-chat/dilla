//! Which scene the shared seasonal calendar gives a day (spec §13). Pure: no clock, no I/O, no gpui.

use jiff::civil::Date;

use super::sim::Scene;
use crate::seasonal::calendar::{Theme, theme_for, window_of};

impl Scene {
    /// The scene a theme draws. Only winter has one; every other theme gets its own in its Phase C slice.
    pub fn for_theme(theme: Theme) -> Option<Scene> {
        match theme {
            Theme::Winter => Some(Scene::Winter),
            Theme::NewYear
            | Theme::Valentines
            | Theme::AprilFools
            | Theme::Easter
            | Theme::WalpurgisNight
            | Theme::Midsummer
            | Theme::Halloween
            | Theme::Lucia
            | Theme::Christmas
            | Theme::Birthday => None,
        }
    }
}

/// The scene on `date`: the winning theme's own, else plain winter snow on any day inside winter's window (Jonas,
/// 2026-12-19: Lucia, Christmas and New Year snow as winter while their own effects are parked). The sounds' theme of
/// the day is not changed.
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
        for day in [
            date(2027, 12, 1),
            date(2027, 12, 13),
            date(2027, 12, 24),
            date(2027, 12, 31),
            date(2028, 1, 6),
        ] {
            assert_eq!(scene_for(day), Some(Scene::Winter), "{day}");
        }
        for day in [date(2027, 11, 30), date(2028, 1, 7), date(2029, 4, 1)] {
            assert_eq!(scene_for(day), None, "{day}");
        }
    }

    /// Jonas's decision: the higher-tier holidays inside winter keep their sounds theme, and snow as winter.
    #[test]
    fn holidays_inside_winter_keep_their_sounds_and_snow() {
        for (day, theme) in [
            (date(2027, 12, 13), Theme::Lucia),
            (date(2027, 12, 24), Theme::Christmas),
            (date(2027, 12, 25), Theme::Christmas),
            (date(2027, 12, 26), Theme::Christmas),
            (date(2027, 12, 31), Theme::NewYear),
            (date(2028, 1, 1), Theme::NewYear),
        ] {
            assert_eq!(theme_for(day), Some(theme), "{day}");
            assert_eq!(scene_for(day), Some(Scene::Winter), "{day}");
        }
        // Every day of the window snows.
        let mut day = date(2027, 12, 1);
        while day <= date(2028, 1, 6) {
            assert_eq!(scene_for(day), Some(Scene::Winter), "{day}");
            day = day.tomorrow().unwrap();
        }
    }

    #[test]
    fn only_winter_has_a_scene() {
        for &theme in Theme::ALL {
            assert_eq!(
                Scene::for_theme(theme).is_some(),
                theme == Theme::Winter,
                "{theme:?}"
            );
        }
    }
}
