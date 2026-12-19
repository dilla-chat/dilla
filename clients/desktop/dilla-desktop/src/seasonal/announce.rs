//! Whether a holiday's toast is due, and the announced list (seasonal sounds spec S7, S9, S11). Knows only the
//! calendar: it reads no switch. Pure.

use jiff::civil::Date;

use super::calendar::{Theme, theme_for, window_of};

/// A holiday window to toast: the theme that wins today and its own rule's window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub theme: Theme,
    pub start: Date,
    pub end: Date,
}

impl Announcement {
    /// The announced-list entry: `"<slug>:<window start>"`, for example `"christmas:2027-12-24"`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.theme.slug(), self.start)
    }

    /// Whether the window is one day long (the toast then says "today").
    pub fn single_day(&self) -> bool {
        self.start == self.end
    }
}

/// The toast due on `today`: the theme that wins today, when its window is not in `announced`.
pub fn due(today: Date, announced: &[String]) -> Option<Announcement> {
    let theme = theme_for(today)?;
    let (start, end) = window_of(theme, today)?;
    let a = Announcement { theme, start, end };
    let id = a.id();
    (!announced.contains(&id)).then_some(a)
}

/// What is on for the person: the sounds half and the effects half of a holiday's toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub sounds: bool,
    pub effects: bool,
}

/// `parts` as the theme can have them: a theme without a sound set (winter) never has the sounds half, whatever was
/// asked. Every reader of `Parts` (the toast's text, Turn off's writes) goes through this.
pub fn effective(a: &Announcement, parts: Parts) -> Parts {
    Parts {
        sounds: parts.sounds && a.theme.has_sounds(),
        effects: parts.effects,
    }
}

/// The toast's string key, or `None` when nothing is on (nothing shows and nothing is recorded). Winter has no sound
/// set: its toast is the effects half alone, whatever `parts.sounds` says. Otherwise the key names what is on: sounds
/// and effects, sounds, or effects, each "today" for a single-day window and "until" for a longer one.
pub fn notice_key(a: &Announcement, parts: Parts) -> Option<&'static str> {
    let parts = effective(a, parts);
    if a.theme == Theme::Winter {
        return parts.effects.then_some("seasonal.toast.winter");
    }
    let single = a.single_day();
    match (parts.sounds, parts.effects) {
        (true, true) if single => Some("seasonal.toast.bothToday"),
        (true, true) => Some("seasonal.toast.bothUntil"),
        (true, false) if single => Some("seasonal.toast.today"),
        (true, false) => Some("seasonal.toast.until"),
        (false, true) if single => Some("seasonal.toast.effectsToday"),
        (false, true) => Some("seasonal.toast.effectsUntil"),
        (false, false) => None,
    }
}

/// The string key of the toast that says what Turn off switched off, or `None` when nothing was on.
pub fn turned_off_key(a: &Announcement, parts: Parts) -> Option<&'static str> {
    let parts = effective(a, parts);
    if a.theme == Theme::Winter {
        return parts.effects.then_some("seasonal.toast.winterTurnedOff");
    }
    match (parts.sounds, parts.effects) {
        (true, true) => Some("seasonal.toast.bothTurnedOff"),
        (true, false) => Some("seasonal.toast.turnedOff"),
        (false, true) => Some("seasonal.toast.effectsTurnedOff"),
        (false, false) => None,
    }
}

/// The window an announced-list entry names, if it reads as `"<slug>:<start>"` and `start` begins a window of that
/// theme.
fn window_named(entry: &str) -> Option<(Date, Date)> {
    let (slug, start) = entry.split_once(':')?;
    let start: Date = start.parse().ok()?;
    let window = window_of(Theme::from_slug(slug)?, start)?;
    (window.0 == start).then_some(window)
}

/// The announced list after `shown` is toasted on `today`: `shown`'s id added, and every entry dropped whose window
/// ended before `today` or starts after it (or that cannot be read).
pub fn record(announced: &[String], shown: &Announcement, today: Date) -> Vec<String> {
    let id = shown.id();
    let mut kept: Vec<String> = announced
        .iter()
        .filter(|entry| **entry != id)
        .filter(|entry| {
            window_named(entry).is_some_and(|(start, end)| start <= today && today <= end)
        })
        .cloned()
        .collect();
    kept.push(id);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    const SOUNDS: Parts = Parts {
        sounds: true,
        effects: false,
    };

    #[test]
    fn due_once_per_window() {
        let a = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        assert_eq!(
            a,
            Announcement {
                theme: Theme::Christmas,
                start: date(2027, 12, 24),
                end: date(2027, 12, 26),
            }
        );
        assert_eq!(a.id(), "christmas:2027-12-24");
        let rec = record(&[], &a, date(2027, 12, 24));
        assert_eq!(rec, vec!["christmas:2027-12-24".to_owned()]);
        assert_eq!(due(date(2027, 12, 25), &rec), None);
        assert_eq!(due(date(2027, 12, 26), &rec), None);
    }

    #[test]
    fn the_2029_overlap_toasts_twice_not_three_times() {
        let mut announced: Vec<String> = Vec::new();
        let mut shown = Vec::new();
        let mut day = date(2029, 3, 29);
        while day <= date(2029, 4, 3) {
            if let Some(a) = due(day, &announced) {
                announced = record(&announced, &a, day);
                shown.push((day, a.theme));
            }
            day = day.tomorrow().unwrap();
        }
        assert_eq!(
            shown,
            vec![
                (date(2029, 3, 30), Theme::Easter),
                (date(2029, 4, 1), Theme::AprilFools),
            ]
        );
    }

    #[test]
    fn new_year_is_announced_once_across_the_year() {
        let a = due(date(2027, 12, 31), &[]).expect("New Year is due");
        assert_eq!(a.theme, Theme::NewYear);
        let rec = record(&[], &a, date(2027, 12, 31));
        assert_eq!(due(date(2028, 1, 1), &rec), None);
        let other = Announcement {
            theme: Theme::Valentines,
            start: date(2028, 2, 14),
            end: date(2028, 2, 14),
        };
        let again = record(&rec, &other, date(2028, 1, 1));
        assert!(
            again.contains(&"new-year:2027-12-31".to_owned()),
            "{again:?}"
        );
        let same = record(&rec, &a, date(2028, 1, 1));
        assert_eq!(same, vec!["new-year:2027-12-31".to_owned()]);
    }

    #[test]
    fn record_drops_ended_windows() {
        let lucia = due(date(2027, 12, 13), &[]).expect("Lucia is due");
        let rec = record(&[], &lucia, date(2027, 12, 13));
        let christmas = due(date(2027, 12, 24), &rec).expect("Christmas is due");
        let rec = record(&rec, &christmas, date(2027, 12, 24));
        assert_eq!(rec, vec!["christmas:2027-12-24".to_owned()]);
    }

    #[test]
    fn record_drops_entries_that_start_later() {
        let christmas = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        let rec = record(
            &[
                "christmas:2030-12-24".to_owned(),
                "nonsense".to_owned(),
                "christmas:nope".to_owned(),
            ],
            &christmas,
            date(2027, 12, 24),
        );
        assert_eq!(rec, vec!["christmas:2027-12-24".to_owned()]);
    }

    /// A sounds holiday missed on its own days is never toasted later: the day after Midsummer, nothing is due.
    #[test]
    fn a_missed_holiday_is_never_due_later() {
        assert_eq!(
            window_of(Theme::Midsummer, date(2027, 6, 26)),
            Some((date(2027, 6, 25), date(2027, 6, 26)))
        );
        assert_eq!(due(date(2027, 6, 27), &[]), None);
        assert_eq!(due(date(2027, 11, 1), &[]), None, "Halloween is over");
    }

    #[test]
    fn winter_is_due_under_a_missed_lucia() {
        // Lucia's day has passed; winter's window, under it, is what is due.
        let a = due(date(2027, 12, 14), &[]).expect("winter is due");
        assert_eq!(
            a,
            Announcement {
                theme: Theme::Winter,
                start: date(2027, 12, 1),
                end: date(2028, 1, 6),
            }
        );
        assert_eq!(a.id(), "winter:2027-12-01");
    }

    #[test]
    fn winter_is_announced_once_per_winter() {
        let winter = due(date(2027, 12, 2), &[]).expect("winter is due");
        let rec = record(&[], &winter, date(2027, 12, 2));
        assert_eq!(due(date(2027, 12, 20), &rec), None);
        assert_eq!(due(date(2028, 1, 5), &rec), None);
        let christmas = due(date(2027, 12, 24), &rec).expect("Christmas is due");
        assert_eq!(christmas.theme, Theme::Christmas);
        let rec = record(&rec, &christmas, date(2027, 12, 24));
        assert!(rec.contains(&"winter:2027-12-01".to_owned()), "{rec:?}");
        assert_eq!(notice_key(&winter, SOUNDS), None);
    }

    #[test]
    fn nothing_is_due_on_a_plain_day() {
        for day in [
            date(2027, 11, 30),
            date(2028, 1, 7),
            date(2027, 6, 24),
            date(2027, 3, 3),
        ] {
            assert_eq!(due(day, &[]), None, "{day}");
        }
    }

    const BOTH: Parts = Parts {
        sounds: true,
        effects: true,
    };
    const EFFECTS: Parts = Parts {
        sounds: false,
        effects: true,
    };
    const NEITHER: Parts = Parts {
        sounds: false,
        effects: false,
    };

    #[test]
    fn notice_key_names_what_is_on() {
        let christmas = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        assert_eq!(
            notice_key(&christmas, BOTH),
            Some("seasonal.toast.bothUntil")
        );
        assert_eq!(notice_key(&christmas, SOUNDS), Some("seasonal.toast.until"));
        assert_eq!(
            notice_key(&christmas, EFFECTS),
            Some("seasonal.toast.effectsUntil")
        );
        assert_eq!(notice_key(&christmas, NEITHER), None);
        let lucia = due(date(2027, 12, 13), &[]).expect("Lucia is due");
        assert_eq!(notice_key(&lucia, BOTH), Some("seasonal.toast.bothToday"));
        assert_eq!(notice_key(&lucia, SOUNDS), Some("seasonal.toast.today"));
        assert_eq!(
            notice_key(&lucia, EFFECTS),
            Some("seasonal.toast.effectsToday")
        );
        assert_eq!(notice_key(&lucia, NEITHER), None);
        let winter = due(date(2027, 12, 2), &[]).expect("winter is due");
        assert_eq!(winter.theme, Theme::Winter);
        // The effects half wins even when the sounds half is also on (winter has no sound set).
        assert_eq!(notice_key(&winter, BOTH), Some("seasonal.toast.winter"));
        assert_eq!(notice_key(&winter, EFFECTS), Some("seasonal.toast.winter"));
        assert_eq!(notice_key(&winter, SOUNDS), None);
        assert_eq!(notice_key(&winter, NEITHER), None);
    }

    /// A theme without a sound set never has the sounds half, so the toast never names sounds and Turn off never
    /// writes the sounds switch for it.
    #[test]
    fn a_theme_without_sounds_never_has_the_sounds_half() {
        let winter = due(date(2027, 12, 2), &[]).expect("winter is due");
        assert!(!winter.theme.has_sounds());
        assert_eq!(effective(&winter, BOTH), EFFECTS);
        assert_eq!(effective(&winter, SOUNDS), NEITHER);
        assert_eq!(notice_key(&winter, SOUNDS), None);
        assert_eq!(turned_off_key(&winter, SOUNDS), None);
        let christmas = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        assert_eq!(effective(&christmas, BOTH), BOTH);
    }

    #[test]
    fn turned_off_key_names_what_went_off() {
        let christmas = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        assert_eq!(
            turned_off_key(&christmas, BOTH),
            Some("seasonal.toast.bothTurnedOff")
        );
        assert_eq!(
            turned_off_key(&christmas, SOUNDS),
            Some("seasonal.toast.turnedOff")
        );
        assert_eq!(
            turned_off_key(&christmas, EFFECTS),
            Some("seasonal.toast.effectsTurnedOff")
        );
        assert_eq!(turned_off_key(&christmas, NEITHER), None);
        let winter = due(date(2027, 12, 2), &[]).expect("winter is due");
        assert_eq!(
            turned_off_key(&winter, BOTH),
            Some("seasonal.toast.winterTurnedOff")
        );
        assert_eq!(
            turned_off_key(&winter, EFFECTS),
            Some("seasonal.toast.winterTurnedOff")
        );
        assert_eq!(turned_off_key(&winter, SOUNDS), None);
        assert_eq!(turned_off_key(&winter, NEITHER), None);
    }

    #[test]
    fn notice_key_picks_today_or_until() {
        let lucia = due(date(2027, 12, 13), &[]).expect("Lucia is due");
        assert!(lucia.single_day());
        assert_eq!(notice_key(&lucia, SOUNDS), Some("seasonal.toast.today"));
        let christmas = due(date(2027, 12, 24), &[]).expect("Christmas is due");
        assert!(!christmas.single_day());
        assert_eq!(notice_key(&christmas, SOUNDS), Some("seasonal.toast.until"));
        let nothing = Parts {
            sounds: false,
            effects: false,
        };
        assert_eq!(notice_key(&christmas, nothing), None);
        assert_eq!(notice_key(&lucia, nothing), None);
    }

    /// Review minors: an entry whose date is not its window's start ("christmas:2027-12-25") is dropped.
    #[test]
    fn record_drops_an_entry_that_is_not_a_window_start() {
        let a = due(date(2027, 12, 31), &[]).expect("New Year is due");
        let rec = record(&["christmas:2027-12-25".to_owned()], &a, date(2027, 12, 31));
        assert_eq!(rec, vec![a.id()]);
        let rec = record(&["christmas:2027-12-25".to_owned()], &a, date(2027, 12, 25));
        assert_eq!(rec, vec![a.id()]);
    }
}
