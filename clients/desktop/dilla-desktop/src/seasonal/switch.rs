//! The one-holiday switch (seasonal sounds spec S8): switching seasonal sounds off lasts until the end of the current
//! run, or of the next one, and then it is on again by itself, with no timer. Pure.

use jiff::ToSpan;
use jiff::civil::Date;

use super::calendar::{Theme, next_run_after, run_containing, theme_for};

/// An `off_through` further ahead than this cannot have come from [`off_through_for`] (a stale audition or a clock
/// change), so it reads as on (S7).
pub const FAR_AHEAD_DAYS: i64 = 400;

/// Whether seasonal sounds are on: `off_through` is absent, before `today`, or more than [`FAR_AHEAD_DAYS`] ahead.
pub fn is_on(today: Date, off_through: Option<Date>) -> bool {
    is_on_at(today, today, off_through)
}

/// Whether the switch is on on `day`, as read on `today`: `off_through` is absent, before `day`, or more than
/// [`FAR_AHEAD_DAYS`] after `today`. Staleness is measured from today, the day the value is read, so a stale value
/// reads as on for every day asked about, not only for today.
pub fn is_on_at(today: Date, day: Date, off_through: Option<Date>) -> bool {
    match off_through {
        None => true,
        Some(off) => {
            off < day
                || today
                    .checked_add(FAR_AHEAD_DAYS.days())
                    .is_ok_and(|far| off > far)
        }
    }
}

/// The last day a switch-off on `today` covers: the end of the run of `active` containing `today`, else the end of the
/// next run, else `today`.
pub fn off_through_for(today: Date, active: impl Fn(Date) -> bool) -> Date {
    run_containing(today, &active)
        .or_else(|| next_run_after(today, &active))
        .map_or(today, |(_, end)| end)
}

/// The sound set for `today`: its theme when the switch is on and the theme has sounds, else `None` (the default set).
pub fn set_for(today: Date, off_through: Option<Date>) -> Option<Theme> {
    if !is_on(today, off_through) {
        return None;
    }
    theme_for(today).filter(|theme| theme.has_sounds())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seasonal::calendar::{CALENDAR, has_theme, window_of};
    use jiff::civil::date;

    #[test]
    fn switching_off_lasts_one_run() {
        // §13.9: winter counts as a holiday, so off in December lasts until 6 January.
        let off = off_through_for(date(2027, 12, 24), has_theme);
        assert_eq!(off, date(2028, 1, 6));
        assert!(!is_on(date(2028, 1, 6), Some(off)));
        assert!(is_on(date(2028, 1, 7), Some(off)));
        assert_eq!(set_for(date(2027, 12, 31), Some(off)), None);
        assert_eq!(set_for(date(2027, 12, 25), Some(off)), None);

        let off = off_through_for(date(2027, 11, 10), has_theme);
        assert_eq!(off, date(2028, 1, 6));
        assert!(!is_on(date(2027, 12, 13), Some(off)));
        assert_eq!(set_for(date(2027, 12, 13), Some(off)), None);

        assert_eq!(
            off_through_for(date(2029, 3, 30), has_theme),
            date(2029, 4, 2)
        );
    }

    #[test]
    fn new_year_is_one_run_across_the_year() {
        assert_eq!(
            off_through_for(date(2027, 12, 31), has_theme),
            date(2028, 1, 6)
        );
        assert_eq!(
            off_through_for(date(2027, 12, 28), has_theme),
            date(2028, 1, 6)
        );
        assert!(!is_on(date(2028, 1, 1), Some(date(2028, 1, 1))));
        assert!(is_on(date(2028, 1, 2), Some(date(2028, 1, 1))));
    }

    #[test]
    fn default_vectors_with_no_switch() {
        // Winter days (no sound set) and plain days play the default.
        for day in [date(2027, 12, 23), date(2028, 1, 2), date(2027, 6, 24)] {
            assert_eq!(set_for(day, None), None, "{day}");
        }
        let holidays = [
            (date(2029, 4, 1), Theme::AprilFools),
            (date(2029, 3, 31), Theme::Easter),
            (date(2029, 4, 2), Theme::Easter),
            (date(2027, 12, 31), Theme::NewYear),
            (date(2028, 1, 1), Theme::NewYear),
            (date(2027, 6, 25), Theme::Midsummer),
            (date(2027, 6, 26), Theme::Midsummer),
            (date(2027, 12, 13), Theme::Lucia),
            (date(2027, 12, 24), Theme::Christmas),
            (date(2027, 9, 23), Theme::Birthday),
        ];
        for (day, theme) in holidays {
            assert_eq!(set_for(day, None), Some(theme), "{day}");
        }
        // Every theme's own window in 2027 plays it on a day it wins.
        for entry in CALENDAR.iter().filter(|entry| entry.theme.has_sounds()) {
            let start = (1..=365)
                .filter_map(|n| date(2027, 1, 1).checked_add(jiff::Span::new().days(n)).ok())
                .find(|d| theme_for(*d) == Some(entry.theme));
            let start = start.unwrap_or_else(|| panic!("{:?} never wins in 2027", entry.theme));
            assert!(window_of(entry.theme, start).is_some());
            assert_eq!(set_for(start, None), Some(entry.theme));
        }
    }

    #[test]
    fn a_far_future_off_through_reads_on() {
        assert!(is_on(date(2027, 12, 24), Some(date(2029, 1, 29))));
        // The exact edge: 2028 is a leap year, so 400 days after 2027-12-24 is 2029-01-27.
        assert!(!is_on(date(2027, 12, 24), Some(date(2029, 1, 27))));
        assert!(is_on(date(2027, 12, 24), Some(date(2029, 1, 28))));
        assert!(!is_on(date(2027, 12, 24), Some(date(2027, 12, 26))));
        assert!(is_on(date(2027, 12, 24), None));
        assert!(is_on(date(2027, 12, 24), Some(date(2027, 12, 23))));
    }

    /// B2 fix round 1: on another day the switch reads as on `today` would, "too far ahead" measured from today, not
    /// from that day.
    #[test]
    fn far_ahead_is_measured_from_today() {
        let today = date(2027, 12, 24);
        // More than 400 days after today (stale) but within 400 days of the day asked about: on.
        assert!(is_on_at(today, date(2028, 12, 1), Some(date(2029, 2, 10))));
        // The edge from today (2029-01-27) is a real switch-off: off through it, on after it.
        let off = Some(date(2029, 1, 27));
        assert!(!is_on_at(today, date(2028, 12, 1), off));
        assert!(!is_on_at(today, date(2029, 1, 27), off));
        assert!(is_on_at(today, date(2029, 1, 28), off));
        // On today itself it is `is_on`.
        for off in [
            None,
            Some(date(2027, 12, 23)),
            Some(date(2028, 1, 6)),
            Some(date(2029, 2, 10)),
        ] {
            assert_eq!(is_on_at(today, today, off), is_on(today, off), "{off:?}");
        }
    }

    /// Review minors: with no run anywhere, a switch-off covers today alone.
    #[test]
    fn with_no_run_off_through_is_today() {
        let d = date(2027, 7, 1);
        assert_eq!(off_through_for(d, |_| false), d);
    }
}
