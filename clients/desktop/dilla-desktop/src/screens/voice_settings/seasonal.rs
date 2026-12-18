//! Seasonal sounds' glue in the Voice section (seasonal sounds spec S6, S7, S8): the switch and the announced list,
//! kept in the device's `desktop.json` ([`SeasonalPrefs`]) and mirrored in the session ([`Local`]), the set the cues
//! play today, and the switch row's hint. The calendar and the rules are `crate::seasonal`'s.
//!
//! Every change is written to [`Local`] first, then to the device file, unless the date is the env audition
//! (`DateOverride::from_env`), whose state never reaches the file. A refused switch write puts [`Local`]'s switch back.

use dilla_client::prefs::{Prefs, PrefsError, SeasonalPrefs};
use gpui::{App, Global};
use jiff::ToSpan;
use jiff::civil::Date;

use crate::format::day_month;
use crate::screens::voice::keys as voice_keys;
use crate::seasonal::calendar::{Theme, has_theme};
use crate::seasonal::{DateOverride, active_date, switch, today};
use crate::strings::{t, tf};

/// The session's mirror of the device file's two seasonal values (S7). Made from the file at the first change, then
/// written first on every change; all there is without a device file or during the env audition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Local {
    pub(crate) off_through: Option<Date>,
    pub(crate) announced: Vec<String>,
}

impl Global for Local {}

/// Tests (feature `test-hooks`): every seasonal switch write here is refused, as a device file that cannot be written
/// is. Apart from the Voice section's own `refuse_writes`, which refuses the row's change before it gets here.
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
    SeasonalPrefs::off_through(prefs).and_then(|day| day.parse().ok())
}

/// The session's mirror, made from the device file the first time.
fn local(cx: &mut App) -> &mut Local {
    if !cx.has_global::<Local>() {
        let device = voice_keys::device(cx);
        let made = Local {
            off_through: device.as_ref().and_then(file_off_through),
            announced: device
                .as_ref()
                .map(SeasonalPrefs::announced)
                .unwrap_or_default(),
        };
        cx.set_global(made);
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

/// The windows already announced: the device file's and the session's.
pub fn announced(cx: &App) -> Vec<String> {
    let mut all = voice_keys::device(cx)
        .as_ref()
        .map(SeasonalPrefs::announced)
        .unwrap_or_default();
    if let Some(local) = cx.try_global::<Local>() {
        for id in &local.announced {
            if !all.contains(id) {
                all.push(id.clone());
            }
        }
    }
    all
}

/// Whether seasonal sounds are on today.
pub fn is_on(cx: &App) -> bool {
    switch::is_on(today(cx), off_through(cx))
}

/// Writes the switch: the session first, then the device file; a refused write puts the session's value back.
fn write_off_through(through: Option<Date>, cx: &mut App) -> Result<(), PrefsError> {
    let before = std::mem::replace(&mut local(cx).off_through, through);
    let written = if refused(cx) {
        Err(PrefsError::Io("refused".into()))
    } else {
        match file(cx) {
            Some(prefs) => {
                SeasonalPrefs::set_off_through(&prefs, through.map(|d| d.to_string()).as_deref())
            }
            None => Ok(()),
        }
    };
    if written.is_err() {
        local(cx).off_through = before;
    }
    written
}

/// Switches seasonal sounds off for this holiday or the next one; returns the last day it covers.
pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError> {
    let through = switch::off_through_for(today(cx), has_theme);
    write_off_through(Some(through), cx)?;
    Ok(through)
}

/// Switches seasonal sounds on again.
pub fn turn_on(cx: &mut App) -> Result<(), PrefsError> {
    write_off_through(None, cx)
}

/// The switch row's hint: what the switch does, or, while it is off, until when (the day after the last off day).
pub fn row_hint(cx: &App) -> String {
    let today = today(cx);
    let off = off_through(cx);
    if switch::is_on(today, off) {
        return t("seasonal.row.hint").to_owned();
    }
    let back = off
        .and_then(|d| d.checked_add(1.day()).ok())
        .map(day_month)
        .unwrap_or_default();
    let key = if has_theme(today) {
        "seasonal.row.hintOffNow"
    } else {
        "seasonal.row.hintOffNext"
    };
    tf(key, &[("date", &back)])
}

/// The set the cues play now: the active date's theme while the switch is on, else `None` (the default set). Read at
/// each play, so an app open over midnight changes set with no timer.
pub fn current_set(cx: &App) -> Option<Theme> {
    switch::set_for(active_date(cx)?, off_through(cx))
}
