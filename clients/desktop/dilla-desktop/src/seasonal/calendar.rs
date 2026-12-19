//! The holiday calendar (seasonal sounds spec S6): one table of themes, each with its date rule and its priority tier.
//! Every function walks [`CALENDAR`]; no date conditional lives anywhere else. Pure: no clock, no I/O, no UI. Dates
//! are the person's local dates and every window is inclusive.

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};

/// How far a run is followed, back or ahead, and how far ahead the next run is looked for. The birthday guarantees a
/// run every year, so a calendar predicate always finds one.
const SCAN_DAYS: i64 = 400;

/// A holiday with its own sound set, and `Winter` (effects only, Phase B): appended, nothing reordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    NewYear,
    Valentines,
    AprilFools,
    Easter,
    WalpurgisNight,
    Midsummer,
    Halloween,
    Lucia,
    Christmas,
    Birthday,
    Winter,
}

impl Theme {
    /// Every theme, in [`CALENDAR`] order.
    pub const ALL: &[Theme] = &[
        Theme::NewYear,
        Theme::Valentines,
        Theme::AprilFools,
        Theme::Easter,
        Theme::WalpurgisNight,
        Theme::Midsummer,
        Theme::Halloween,
        Theme::Lucia,
        Theme::Christmas,
        Theme::Birthday,
        Theme::Winter,
    ];

    /// The asset folder and the announced-list prefix. Never shown: two keep the handover's Swedish names.
    pub fn slug(self) -> &'static str {
        match self {
            Theme::NewYear => "new-year",
            Theme::Valentines => "valentines",
            Theme::AprilFools => "april-fools",
            Theme::Easter => "easter",
            Theme::WalpurgisNight => "valborg",
            Theme::Midsummer => "midsommar",
            Theme::Halloween => "halloween",
            Theme::Lucia => "lucia",
            Theme::Christmas => "christmas",
            Theme::Birthday => "birthday",
            Theme::Winter => "winter",
        }
    }

    /// The string key of the theme's English name (flow 21).
    pub fn name_key(self) -> &'static str {
        match self {
            Theme::NewYear => "seasonal.theme.newYear",
            Theme::Valentines => "seasonal.theme.valentines",
            Theme::AprilFools => "seasonal.theme.aprilFools",
            Theme::Easter => "seasonal.theme.easter",
            Theme::WalpurgisNight => "seasonal.theme.walpurgisNight",
            Theme::Midsummer => "seasonal.theme.midsummer",
            Theme::Halloween => "seasonal.theme.halloween",
            Theme::Lucia => "seasonal.theme.lucia",
            Theme::Christmas => "seasonal.theme.christmas",
            Theme::Birthday => "seasonal.theme.birthday",
            Theme::Winter => "seasonal.theme.winter",
        }
    }

    /// The theme whose [`Theme::slug`] is `s`.
    pub fn from_slug(s: &str) -> Option<Theme> {
        Theme::ALL.iter().copied().find(|theme| theme.slug() == s)
    }

    /// Whether the theme has a sound set. All the holidays do; `Winter` (effects only) does not.
    pub fn has_sounds(self) -> bool {
        match self {
            Theme::NewYear
            | Theme::Valentines
            | Theme::AprilFools
            | Theme::Easter
            | Theme::WalpurgisNight
            | Theme::Midsummer
            | Theme::Halloween
            | Theme::Lucia
            | Theme::Christmas
            | Theme::Birthday => true,
            Theme::Winter => false,
        }
    }
}

/// A theme's priority on a day two themes share. Declaration order is the priority, highest first; a tier is appended,
/// never reordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Birthday,
    SingleDay,
    MultiDay,
    /// Winter: under every holiday, so it wins only the days between them.
    Season,
}

/// When a theme is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// From `day`/`month` for `days` days, every year.
    Fixed { month: i8, day: i8, days: i8 },
    /// From Easter Sunday plus `from` days to Easter Sunday plus `to` days.
    Easter { from: i8, to: i8 },
    /// Midsummer Eve (the Friday on 19–25 June) and the Saturday after.
    MidsummerEve,
}

/// One row of [`CALENDAR`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub theme: Theme,
    pub rule: Rule,
    pub tier: Tier,
}

/// The one table. The windows are the handover's, exactly; the birthday is 23 September (Jonas, 2026-12-18). Winter
/// (effects Phase B) is 1 December to 6 January.
pub const CALENDAR: &[Entry] = &[
    Entry {
        theme: Theme::NewYear,
        rule: Rule::Fixed {
            month: 12,
            day: 31,
            days: 2,
        },
        tier: Tier::MultiDay,
    },
    Entry {
        theme: Theme::Valentines,
        rule: Rule::Fixed {
            month: 2,
            day: 14,
            days: 1,
        },
        tier: Tier::SingleDay,
    },
    Entry {
        theme: Theme::AprilFools,
        rule: Rule::Fixed {
            month: 4,
            day: 1,
            days: 1,
        },
        tier: Tier::SingleDay,
    },
    Entry {
        theme: Theme::Easter,
        rule: Rule::Easter { from: -2, to: 1 },
        tier: Tier::MultiDay,
    },
    Entry {
        theme: Theme::WalpurgisNight,
        rule: Rule::Fixed {
            month: 4,
            day: 30,
            days: 1,
        },
        tier: Tier::SingleDay,
    },
    Entry {
        theme: Theme::Midsummer,
        rule: Rule::MidsummerEve,
        tier: Tier::MultiDay,
    },
    Entry {
        theme: Theme::Halloween,
        rule: Rule::Fixed {
            month: 10,
            day: 31,
            days: 1,
        },
        tier: Tier::SingleDay,
    },
    Entry {
        theme: Theme::Lucia,
        rule: Rule::Fixed {
            month: 12,
            day: 13,
            days: 1,
        },
        tier: Tier::SingleDay,
    },
    Entry {
        theme: Theme::Christmas,
        rule: Rule::Fixed {
            month: 12,
            day: 24,
            days: 3,
        },
        tier: Tier::MultiDay,
    },
    Entry {
        theme: Theme::Birthday,
        rule: Rule::Fixed {
            month: 9,
            day: 23,
            days: 1,
        },
        tier: Tier::Birthday,
    },
    Entry {
        theme: Theme::Winter,
        rule: Rule::Fixed {
            month: 12,
            day: 1,
            days: 37,
        },
        tier: Tier::Season,
    },
];

/// The years the Gregorian rules cover: a hand-typed debug date outside them gives no window, never a panic.
const YEARS: std::ops::RangeInclusive<i16> = 1583..=9999;

/// Easter Sunday (Western, Gregorian): the handover's anonymous Gregorian algorithm, integer division throughout.
/// `None` outside [`YEARS`].
pub fn easter_sunday(year: i16) -> Option<Date> {
    if !YEARS.contains(&year) {
        return None;
    }
    let y = i32::from(year);
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    // Always March or April, day 1–31: both fit an i8.
    Date::new(year, month as i8, day as i8).ok()
}

/// Midsummer Eve: the Friday on 19–25 June. `None` outside [`YEARS`].
pub fn midsummer_eve(year: i16) -> Option<Date> {
    if !YEARS.contains(&year) {
        return None;
    }
    let first = Date::new(year, 6, 19).ok()?;
    let to_friday = (Weekday::Friday.to_monday_zero_offset()
        - first.weekday().to_monday_zero_offset())
    .rem_euclid(7);
    Date::new(year, 6, 19 + to_friday).ok()
}

/// The window `rule` gives in the year `year` (the one starting that year), or `None` when that year has no such date.
fn window_in(rule: Rule, year: i16) -> Option<(Date, Date)> {
    let (start, last) = match rule {
        Rule::Fixed { month, day, days } => {
            if !YEARS.contains(&year) {
                return None;
            }
            (Date::new(year, month, day).ok()?, i64::from(days) - 1)
        }
        Rule::Easter { from, to } => {
            let start = easter_sunday(year)?
                .checked_add(i64::from(from).days())
                .ok()?;
            (start, i64::from(to) - i64::from(from))
        }
        Rule::MidsummerEve => (midsummer_eve(year)?, 1),
    };
    Some((start, start.checked_add(last.days()).ok()?))
}

/// The span of `theme`'s own rule that contains `date`, whatever wins that day by priority. A window that starts in
/// one year and ends in the next (New Year) is found from either side.
pub fn window_of(theme: Theme, date: Date) -> Option<(Date, Date)> {
    let entry = CALENDAR.iter().find(|entry| entry.theme == theme)?;
    [date.year().checked_sub(1)?, date.year()]
        .into_iter()
        .filter_map(|year| window_in(entry.rule, year))
        .find(|(start, end)| *start <= date && date <= *end)
}

/// The theme that wins among `active`: the highest tier, then the earliest in [`CALENDAR`].
pub fn pick(active: &[Theme]) -> Option<Theme> {
    CALENDAR
        .iter()
        .enumerate()
        .filter(|(_, entry)| active.contains(&entry.theme))
        .min_by_key(|(row, entry)| (entry.tier, *row))
        .map(|(_, entry)| entry.theme)
}

/// The theme of `date`, or `None` for the default set. Never reads the clock.
pub fn theme_for(date: Date) -> Option<Theme> {
    let active: Vec<Theme> = CALENDAR
        .iter()
        .map(|entry| entry.theme)
        .filter(|theme| window_of(*theme, date).is_some())
        .collect();
    pick(&active)
}

/// Whether any theme is active on `date`: the sounds' run predicate.
pub fn has_theme(date: Date) -> bool {
    theme_for(date).is_some()
}

/// The run (the maximal stretch of days on which `active` holds) that contains `date`, followed at most
/// [`SCAN_DAYS`] each way.
pub fn run_containing(date: Date, active: impl Fn(Date) -> bool) -> Option<(Date, Date)> {
    if !active(date) {
        return None;
    }
    let (mut start, mut end) = (date, date);
    for _ in 0..SCAN_DAYS {
        match start.yesterday() {
            Ok(before) if active(before) => start = before,
            _ => break,
        }
    }
    for _ in 0..SCAN_DAYS {
        match end.tomorrow() {
            Ok(after) if active(after) => end = after,
            _ => break,
        }
    }
    Some((start, end))
}

/// The first run that starts after `date`, looked for at most [`SCAN_DAYS`] ahead.
pub fn next_run_after(date: Date, active: impl Fn(Date) -> bool) -> Option<(Date, Date)> {
    let mut held = active(date);
    let mut day = date;
    for _ in 0..SCAN_DAYS {
        day = day.tomorrow().ok()?;
        let now = active(day);
        if now && !held {
            return run_containing(day, &active);
        }
        held = now;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn easter_and_midsummer_dates() {
        let cases = [
            (
                2027,
                date(2027, 3, 26),
                date(2027, 3, 28),
                date(2027, 3, 29),
                date(2027, 6, 25),
            ),
            (
                2028,
                date(2028, 4, 14),
                date(2028, 4, 16),
                date(2028, 4, 17),
                date(2028, 6, 23),
            ),
            (
                2029,
                date(2029, 3, 30),
                date(2029, 4, 1),
                date(2029, 4, 2),
                date(2029, 6, 22),
            ),
            (
                2030,
                date(2030, 4, 19),
                date(2030, 4, 21),
                date(2030, 4, 22),
                date(2030, 6, 21),
            ),
        ];
        for (year, friday, sunday, monday, eve) in cases {
            let easter = easter_sunday(year);
            assert_eq!(easter, Some(sunday), "Easter Sunday {year}");
            assert_eq!(
                window_of(Theme::Easter, sunday),
                Some((friday, monday)),
                "Easter {year}"
            );
            assert_eq!(midsummer_eve(year), Some(eve), "Midsummer Eve {year}");
            assert_eq!(eve.weekday(), Weekday::Friday);
        }
    }

    #[test]
    fn the_handover_vectors_resolve() {
        let cases = [
            (date(2029, 4, 1), Some(Theme::AprilFools)),
            (date(2029, 3, 31), Some(Theme::Easter)),
            (date(2029, 4, 2), Some(Theme::Easter)),
            (date(2027, 12, 31), Some(Theme::NewYear)),
            (date(2028, 1, 1), Some(Theme::NewYear)),
            (date(2028, 1, 2), Some(Theme::Winter)),
            (date(2027, 6, 25), Some(Theme::Midsummer)),
            (date(2027, 6, 26), Some(Theme::Midsummer)),
            (date(2027, 6, 24), None),
            (date(2027, 12, 13), Some(Theme::Lucia)),
            (date(2027, 12, 23), Some(Theme::Winter)),
            (date(2027, 12, 24), Some(Theme::Christmas)),
            (date(2027, 9, 23), Some(Theme::Birthday)),
            (date(2027, 2, 14), Some(Theme::Valentines)),
            (date(2027, 4, 30), Some(Theme::WalpurgisNight)),
            (date(2027, 10, 31), Some(Theme::Halloween)),
            (date(2027, 12, 26), Some(Theme::Christmas)),
            (date(2027, 12, 27), Some(Theme::Winter)),
        ];
        for (day, theme) in cases {
            assert_eq!(theme_for(day), theme, "{day}");
            assert_eq!(has_theme(day), theme.is_some(), "{day}");
        }
    }

    #[test]
    fn priority_is_birthday_then_single_then_multi() {
        assert_eq!(
            pick(&[Theme::Easter, Theme::AprilFools]),
            Some(Theme::AprilFools)
        );
        assert_eq!(
            pick(&[Theme::Christmas, Theme::Birthday, Theme::Lucia]),
            Some(Theme::Birthday)
        );
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn ties_go_by_table_order() {
        let first = CALENDAR
            .iter()
            .map(|entry| entry.theme)
            .find(|theme| matches!(theme, Theme::Christmas | Theme::Easter));
        assert_eq!(first, Some(Theme::Easter));
        assert_eq!(pick(&[Theme::Christmas, Theme::Easter]), first);
        assert_eq!(pick(&[Theme::Easter, Theme::Christmas]), first);
    }

    #[test]
    fn windows_follow_the_rule_not_the_priority() {
        assert_eq!(
            window_of(Theme::Easter, date(2029, 4, 2)),
            Some((date(2029, 3, 30), date(2029, 4, 2)))
        );
        assert_eq!(
            window_of(Theme::Easter, date(2029, 4, 1)),
            Some((date(2029, 3, 30), date(2029, 4, 2)))
        );
        assert_eq!(
            window_of(Theme::NewYear, date(2028, 1, 1)),
            Some((date(2027, 12, 31), date(2028, 1, 1)))
        );
        assert_eq!(window_of(Theme::Christmas, date(2027, 12, 27)), None);
    }

    #[test]
    fn runs_merge_adjacent_themes() {
        assert_eq!(
            run_containing(date(2029, 4, 1), has_theme),
            Some((date(2029, 3, 30), date(2029, 4, 2)))
        );
        assert_eq!(
            run_containing(date(2027, 12, 23), has_theme),
            Some((date(2027, 12, 1), date(2028, 1, 6)))
        );
        assert_eq!(
            next_run_after(date(2027, 11, 10), has_theme),
            Some((date(2027, 12, 1), date(2028, 1, 6)))
        );
    }

    #[test]
    fn the_year_end_is_one_run() {
        assert_eq!(
            run_containing(date(2028, 1, 1), has_theme),
            Some((date(2027, 12, 1), date(2028, 1, 6)))
        );
        assert_eq!(
            run_containing(date(2027, 12, 31), has_theme),
            Some((date(2027, 12, 1), date(2028, 1, 6)))
        );
    }

    #[test]
    fn runs_take_any_predicate() {
        assert_eq!(
            run_containing(date(2027, 12, 5), |d: Date| d.month() == 12),
            Some((date(2027, 12, 1), date(2027, 12, 31)))
        );
        assert_eq!(run_containing(date(2027, 12, 5), |_| false), None);
        assert_eq!(next_run_after(date(2027, 12, 5), |_| false), None);
    }

    #[test]
    fn the_calendar_is_one_table() {
        assert_eq!(CALENDAR.len(), Theme::ALL.len());
        for &theme in Theme::ALL {
            assert_eq!(
                CALENDAR.iter().filter(|entry| entry.theme == theme).count(),
                1,
                "{theme:?}"
            );
            assert_eq!(Theme::from_slug(theme.slug()), Some(theme));
            assert_eq!(theme.has_sounds(), theme != Theme::Winter, "{theme:?}");
        }
        assert!(!Theme::Winter.has_sounds());
        assert_eq!(Theme::from_slug("winter"), Some(Theme::Winter));
        assert_eq!(Theme::from_slug("valborg"), Some(Theme::WalpurgisNight));
        assert_eq!(Theme::WalpurgisNight.slug(), "valborg");
        assert_eq!(Theme::from_slug("midsommar"), Some(Theme::Midsummer));
        assert_eq!(Theme::Midsummer.slug(), "midsommar");
        assert_eq!(Theme::from_slug("default"), None);
        let tier = |theme: Theme| CALENDAR.iter().find(|e| e.theme == theme).map(|e| e.tier);
        assert_eq!(tier(Theme::Birthday), Some(Tier::Birthday));
        for theme in [
            Theme::Valentines,
            Theme::AprilFools,
            Theme::WalpurgisNight,
            Theme::Halloween,
            Theme::Lucia,
        ] {
            assert_eq!(tier(theme), Some(Tier::SingleDay), "{theme:?}");
        }
        for theme in [
            Theme::NewYear,
            Theme::Easter,
            Theme::Midsummer,
            Theme::Christmas,
        ] {
            assert_eq!(tier(theme), Some(Tier::MultiDay), "{theme:?}");
        }
        assert!(Tier::Birthday < Tier::SingleDay);
        assert!(Tier::SingleDay < Tier::MultiDay);
        assert_eq!(tier(Theme::Winter), Some(Tier::Season));
        assert!(Tier::MultiDay < Tier::Season);
    }

    /// Phase B §2: winter fills 1 Dec – 6 Jan under the holidays, which still win their own days.
    #[test]
    fn the_section_2_sequence() {
        for day in [
            date(2027, 12, 12),
            date(2027, 12, 14),
            date(2027, 12, 23),
            date(2027, 12, 27),
            date(2027, 12, 30),
            date(2028, 1, 2),
            date(2028, 1, 6),
        ] {
            assert_eq!(theme_for(day), Some(Theme::Winter), "{day}");
        }
        assert_eq!(theme_for(date(2027, 12, 13)), Some(Theme::Lucia));
        assert_eq!(theme_for(date(2027, 12, 24)), Some(Theme::Christmas));
        assert_eq!(theme_for(date(2027, 12, 26)), Some(Theme::Christmas));
        assert_eq!(theme_for(date(2027, 12, 31)), Some(Theme::NewYear));
        assert_eq!(theme_for(date(2028, 1, 1)), Some(Theme::NewYear));
        assert_eq!(theme_for(date(2027, 11, 30)), None);
        assert_eq!(theme_for(date(2028, 1, 7)), None);
        assert_eq!(theme_for(date(2029, 4, 1)), Some(Theme::AprilFools));
        assert_eq!(theme_for(date(2029, 3, 31)), Some(Theme::Easter));
        assert_eq!(theme_for(date(2029, 4, 2)), Some(Theme::Easter));
    }

    #[test]
    fn winter_is_one_window_across_the_year() {
        for day in [date(2027, 12, 1), date(2027, 12, 24), date(2028, 1, 6)] {
            assert_eq!(
                window_of(Theme::Winter, day),
                Some((date(2027, 12, 1), date(2028, 1, 6))),
                "{day}"
            );
        }
    }

    /// Review minors: the table and `ALL` list the themes in one order.
    #[test]
    fn all_and_the_calendar_share_one_order() {
        let table: Vec<Theme> = CALENDAR.iter().map(|entry| entry.theme).collect();
        assert_eq!(table, Theme::ALL.to_vec());
    }

    /// Review minors: two themes of different tiers, the single day wins.
    #[test]
    fn a_single_day_beats_a_multi_day_theme() {
        assert_eq!(pick(&[Theme::NewYear, Theme::Lucia]), Some(Theme::Lucia));
    }

    /// Review minors: Midsummer Eve 2026 is 19 June (the first day it can be); 27 June 2027 is past the window.
    #[test]
    fn midsummer_at_its_edges() {
        assert_eq!(midsummer_eve(2026), Some(date(2026, 6, 19)));
        assert_eq!(
            window_of(Theme::Midsummer, date(2026, 6, 20)),
            Some((date(2026, 6, 19), date(2026, 6, 20)))
        );
        assert_eq!(window_of(Theme::Midsummer, date(2027, 6, 27)), None);
        assert_eq!(theme_for(date(2027, 6, 27)), None);
    }

    /// Review minors: a year the Gregorian rules do not cover (a hand-typed debug date) gives no date, never a panic.
    #[test]
    fn years_out_of_range_give_none() {
        assert_eq!(easter_sunday(1582), None);
        assert_eq!(midsummer_eve(1582), None);
        assert_eq!(easter_sunday(10_000), None);
        assert_eq!(midsummer_eve(10_000), None);
        assert!(easter_sunday(1583).is_some());
        assert!(midsummer_eve(9999).is_some());
        for theme in Theme::ALL {
            assert_eq!(window_of(*theme, date(1582, 6, 20)), None, "{theme:?}");
        }
        assert_eq!(window_of(Theme::NewYear, date(9999, 12, 31)), None);
    }
}
