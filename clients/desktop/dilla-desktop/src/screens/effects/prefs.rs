//! The seasonal effects switch: on by default, kept in the device's `desktop.json` ([`EffectsPrefs`],
//! `effects.seasonalOffThrough`) and mirrored in the session ([`Local`]). Switching off lasts until the end of the current
//! run of themed days, or of the next one, by seasonal sounds' rule (`crate::seasonal::switch`); there is no second rule.
//!
//! Like `voice_settings/seasonal.rs`: every change is written to [`Local`] first, then to the device file, unless the date
//! is the env audition (`DateOverride::from_env`), whose state never reaches the file. A refused write puts [`Local`] back.

use dilla_client::prefs::{EffectsPrefs, Prefs, PrefsError};
use gpui::{App, Global};
use jiff::civil::Date;

use crate::screens::voice::keys as voice_keys;
use crate::seasonal::calendar::has_theme;
use crate::seasonal::{DateOverride, switch, today};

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

/// The device file, unless the date is the env audition (its state stays in the session).
fn file(cx: &App) -> Option<Prefs> {
    if cx.try_global::<DateOverride>().is_some_and(|o| o.from_env) {
        return None;
    }
    voice_keys::device(cx)
}

fn file_off_through(prefs: &Prefs) -> Option<Date> {
    EffectsPrefs::off_through(prefs).and_then(|day| day.parse().ok())
}

/// The session's mirror, made from the device file the first time.
fn local(cx: &mut App) -> &mut Local {
    if !cx.has_global::<Local>() {
        let off_through = voice_keys::device(cx).as_ref().and_then(file_off_through);
        cx.set_global(Local { off_through });
    }
    cx.global_mut::<Local>()
}

/// The switch's last off day: the session's, else the device file's (a value that is not a date reads as none).
pub fn off_through(cx: &App) -> Option<Date> {
    match cx.try_global::<Local>() {
        Some(local) => local.off_through,
        None => voice_keys::device(cx).as_ref().and_then(file_off_through),
    }
}

/// Whether seasonal effects are switched on today (the switch alone: not the season, not Reduce motion).
pub fn is_on(cx: &App) -> bool {
    switch::is_on(today(cx), off_through(cx))
}

/// Whether seasonal effects are switched on on `day`.
pub fn is_on_at(day: Date, cx: &App) -> bool {
    switch::is_on(day, off_through(cx))
}

/// Writes the switch: the session first, then the device file; a refused write puts the session's value back.
fn write_off_through(through: Option<Date>, cx: &mut App) -> Result<(), PrefsError> {
    let before = std::mem::replace(&mut local(cx).off_through, through);
    let written = if refused(cx) {
        Err(PrefsError::Io("refused".into()))
    } else {
        match file(cx) {
            Some(prefs) => {
                EffectsPrefs::set_off_through(&prefs, through.map(|d| d.to_string()).as_deref())
            }
            None => Ok(()),
        }
    };
    if written.is_err() {
        local(cx).off_through = before;
    }
    written
}

/// Switches seasonal effects off for this holiday or the next one, and the windows draw again; returns the last day it
/// covers.
pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError> {
    let through = switch::off_through_for(today(cx), has_theme);
    write_off_through(Some(through), cx)?;
    cx.refresh_windows();
    Ok(through)
}

/// Switches seasonal effects on again, and the windows draw again.
pub fn turn_on(cx: &mut App) -> Result<(), PrefsError> {
    write_off_through(None, cx)?;
    cx.refresh_windows();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
