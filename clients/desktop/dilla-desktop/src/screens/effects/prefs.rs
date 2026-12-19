//! The seasonal effects switch: on by default, kept in the device's `desktop.json` ([`EffectsPrefs`],
//! `effects.seasonalOffThrough`) and mirrored in the session ([`Local`]). Switching off lasts until the end of the current
//! run of themed days, or of the next one, by seasonal sounds' rule (`crate::seasonal::switch`); there is no second rule.
//!
//! The mirror, the device file, the env audition and the rollback are `crate::seasonal::off_through`'s, shared with
//! seasonal sounds' switch: every change is written to [`Local`] first, then to the device file, unless the date is the
//! env audition (`DateOverride::from_env`), whose state never reaches the file. A refused write puts [`Local`] back.

use dilla_client::prefs::{EffectsPrefs, PrefsError};
use gpui::{App, Global};
use jiff::ToSpan;
use jiff::civil::Date;

use crate::format::day_month;
use crate::seasonal::calendar::has_theme;
use crate::seasonal::off_through::Switch;
use crate::seasonal::{switch, today};
use crate::strings::{t, tf};

/// The session's mirror of the device file's switch. Made from the file at the first change, then written first on every
/// change; all there is without a device file or during the env audition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Local {
    off_through: Option<Date>,
}

impl Global for Local {}

/// Tests (feature `test-hooks`): every effects switch write is refused, as a device file that cannot be written is.
#[cfg(feature = "test-hooks")]
pub struct RefuseWrites(pub bool);

#[cfg(feature = "test-hooks")]
impl Global for RefuseWrites {}

fn refused(cx: &App) -> bool {
    #[cfg(feature = "test-hooks")]
    if cx.try_global::<RefuseWrites>().is_some_and(|r| r.0) {
        return true;
    }
    let _ = cx;
    false
}

fn mirror(cx: &App) -> Option<Option<Date>> {
    cx.try_global::<Local>().map(|l| l.off_through)
}

/// The session's mirror, made from the device file the first time.
fn mirror_mut(cx: &mut App) -> &mut Option<Date> {
    if !cx.has_global::<Local>() {
        let off_through = SWITCH.read_device(cx);
        cx.set_global(Local { off_through });
    }
    &mut cx.global_mut::<Local>().off_through
}

const SWITCH: Switch = Switch {
    read: EffectsPrefs::off_through,
    write: EffectsPrefs::set_off_through,
    mirror,
    mirror_mut,
    refused,
};

/// The switch's last off day: the session's, else the device file's (a value that is not a date reads as none).
pub fn off_through(cx: &App) -> Option<Date> {
    SWITCH.off_through(cx)
}

/// Whether seasonal effects are switched on today (the switch alone: not the season, not Reduce motion).
pub fn is_on(cx: &App) -> bool {
    switch::is_on(today(cx), off_through(cx))
}

/// Whether seasonal effects are switched on on `day`. A saved day too far ahead is judged from today, as in [`is_on`]
/// (`switch::is_on_at`).
pub fn is_on_at(day: Date, cx: &App) -> bool {
    switch::is_on_at(today(cx), day, off_through(cx))
}

/// The switch row's hint: the season while it is on, or, while it is off, until when (the day after the last off day).
/// Mirrors `voice_settings::seasonal::row_hint`.
pub fn row_hint(cx: &App) -> String {
    let today = today(cx);
    let off = off_through(cx);
    if switch::is_on(today, off) {
        return t("effects.row.hint").to_owned();
    }
    let back = off
        .and_then(|d| d.checked_add(1.day()).ok())
        .map(day_month)
        .unwrap_or_default();
    let key = if has_theme(today) {
        "effects.row.hintOffNow"
    } else {
        "effects.row.hintOffNext"
    };
    tf(key, &[("date", &back)])
}

/// Switches seasonal effects off for this holiday or the next one, and the windows draw again; returns the last day it
/// covers.
pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError> {
    let through = switch::off_through_for(today(cx), has_theme);
    SWITCH.write(Some(through), cx)?;
    cx.refresh_windows();
    Ok(through)
}

/// Switches seasonal effects on again, and the windows draw again.
pub fn turn_on(cx: &mut App) -> Result<(), PrefsError> {
    SWITCH.write(None, cx)?;
    cx.refresh_windows();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::voice::keys as voice_keys;
    use crate::seasonal::DateOverride;
    use dilla_client::prefs::Prefs;
    use jiff::civil::date;

    fn on_day(day: Date, cx: &mut App) {
        cx.set_global(DateOverride {
            date: Some(day),
            from_env: false,
        });
    }

    #[gpui::test]
    fn off_on_24_december_lasts_through_6_january(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            on_day(date(2027, 12, 24), cx);
            assert!(is_on(cx), "on by default");
            assert_eq!(turn_off(cx).ok(), Some(date(2028, 1, 6)));
            assert!(!is_on(cx));
            assert!(!is_on_at(date(2028, 1, 6), cx));
            assert!(is_on_at(date(2028, 1, 7), cx));
            on_day(date(2028, 1, 6), cx);
            assert!(!is_on(cx));
            on_day(date(2028, 1, 7), cx);
            assert!(is_on(cx));
        });
    }

    #[gpui::test]
    fn off_in_november_lasts_through_6_january(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            on_day(date(2027, 11, 10), cx);
            assert_eq!(turn_off(cx).ok(), Some(date(2028, 1, 6)));
            assert!(!is_on_at(date(2027, 12, 24), cx));
        });
    }

    #[gpui::test]
    fn off_on_30_march_2029_lasts_through_2_april(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            on_day(date(2029, 3, 30), cx);
            assert_eq!(turn_off(cx).ok(), Some(date(2029, 4, 2)));
        });
    }

    /// B2 fix round 1: a saved day more than 400 days after today is stale and reads as on for every day, even one it
    /// would be within 400 days of.
    #[gpui::test]
    fn a_far_value_reads_on_for_a_later_day_too(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-effects-far-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        cx.update(|cx| {
            on_day(date(2027, 12, 24), cx);
            let device = Prefs::app(&dir);
            EffectsPrefs::set_off_through(&device, Some("2029-02-10")).unwrap();
            voice_keys::use_device(device, cx);
            assert_eq!(off_through(cx), Some(date(2029, 2, 10)));
            assert!(is_on(cx));
            assert!(is_on_at(date(2028, 12, 1), cx));
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn on_again_clears_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            on_day(date(2027, 12, 24), cx);
            turn_off(cx).unwrap();
            assert!(!is_on(cx));
            turn_on(cx).unwrap();
            assert_eq!(off_through(cx), None);
            assert!(is_on(cx));
        });
    }

    #[gpui::test]
    fn effects_and_sounds_switch_apart(cx: &mut gpui::TestAppContext) {
        use crate::screens::voice_settings::seasonal as sounds;
        cx.update(|cx| {
            on_day(date(2027, 12, 24), cx);
            turn_off(cx).unwrap();
            assert_eq!(sounds::off_through(cx), None);
            assert!(sounds::is_on(cx));
            turn_on(cx).unwrap();
            sounds::turn_off(cx).unwrap();
            assert_eq!(off_through(cx), None);
            assert!(is_on(cx));
        });
    }
}
