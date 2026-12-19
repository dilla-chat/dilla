//! Seasonal sounds' glue in the Voice section (seasonal sounds spec S6, S7, S8): the switch and the announced list,
//! kept in the device's `desktop.json` ([`SeasonalPrefs`]) and mirrored in the session ([`Local`]), the set the cues
//! play today, and the switch row's hint. The calendar and the rules are `crate::seasonal`'s.
//!
//! Every change is written to [`Local`] first, then to the device file, unless the date is the env audition
//! (`DateOverride::from_env`), whose state never reaches the file. A refused switch write puts [`Local`]'s switch back.

use dilla_client::prefs::{PrefsError, SeasonalPrefs};
use std::rc::Rc;

use dilla_desktop_ui::components::toast::{
    ToastAction, ToastKind, ToastPress, show_error_toast_in, show_toast_in,
    show_toast_with_action_in,
};
use gpui::{App, Global, Window, WindowId};
use jiff::ToSpan;
use jiff::civil::Date;

use crate::format::day_month;
use crate::screens::effects;
use crate::screens::voice::keys as voice_keys;
use crate::seasonal::announce::{self, Announcement, Parts, notice_key};
use crate::seasonal::calendar::{Theme, has_theme};
use crate::seasonal::off_through::{Switch, file};
use crate::seasonal::{active_date, switch, today};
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

/// Tests (feature `test-hooks`): a window with no client counts as one that shows a running instance, with this "Call
/// sounds" and this call (an instance needs a server, which these tests do not have).
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug)]
pub struct TestInstance {
    pub call_sounds_on: bool,
    pub in_call: bool,
}

#[cfg(feature = "test-hooks")]
impl Global for TestInstance {}

fn refused(cx: &App) -> bool {
    #[cfg(feature = "test-hooks")]
    if cx.try_global::<RefuseWrites>().is_some_and(|r| r.0) {
        return true;
    }
    let _ = cx;
    false
}

/// The session's mirror, made from the device file the first time.
fn local(cx: &mut App) -> &mut Local {
    if !cx.has_global::<Local>() {
        let device = voice_keys::device(cx);
        let made = Local {
            off_through: device.as_ref().and_then(|p| SWITCH.read_file(p)),
            announced: device
                .as_ref()
                .map(SeasonalPrefs::announced)
                .unwrap_or_default(),
        };
        cx.set_global(made);
    }
    cx.global_mut::<Local>()
}

fn mirror(cx: &App) -> Option<Option<Date>> {
    cx.try_global::<Local>().map(|l| l.off_through)
}

fn mirror_mut(cx: &mut App) -> &mut Option<Date> {
    &mut local(cx).off_through
}

/// The switch's key and mirror; the plumbing is `crate::seasonal::off_through`'s, shared with seasonal effects.
const SWITCH: Switch = Switch {
    read: SeasonalPrefs::off_through,
    write: SeasonalPrefs::set_off_through,
    mirror,
    mirror_mut,
    refused,
};

/// The switch's last off day: the session's, else the device file's (a value that is not a date reads as none).
pub fn off_through(cx: &App) -> Option<Date> {
    SWITCH.off_through(cx)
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

/// Switches seasonal sounds off for this holiday or the next one; returns the last day it covers.
pub fn turn_off(cx: &mut App) -> Result<Date, PrefsError> {
    let through = switch::off_through_for(today(cx), has_theme);
    SWITCH.write(Some(through), cx)?;
    Ok(through)
}

/// Switches seasonal sounds on again.
pub fn turn_on(cx: &mut App) -> Result<(), PrefsError> {
    SWITCH.write(None, cx)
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

/// The person is at Dilla in `window` now (S9): the holiday's toast, when one is due and its sounds play for them. The
/// window is recorded as the toast shows, in [`Local`] first, so a device file that refuses the write still toasts once
/// a session; that write is not retried. The toast plays no sound and takes no focus (S10).
pub fn on_active(window: WindowId, call_sounds_on: bool, cx: &mut App) {
    let Some(today) = active_date(cx) else {
        return;
    };
    let Some(due) = announce::due(today, &announced(cx)) else {
        return;
    };
    let parts = Parts {
        sounds: switch::is_on(today, off_through(cx)) && call_sounds_on && due.theme.has_sounds(),
        effects: crate::screens::effects::effects_on_at(today, cx),
    };
    let Some(key) = notice_key(&due, parts) else {
        return;
    };
    let theme = t(due.theme.name_key());
    let text = tf(key, &[("theme", theme), ("date", &day_month(due.end))]);
    let announcement = due.clone();
    let on_press: ToastPress = Rc::new(move |window: &mut Window, cx: &mut App| {
        turn_off_from_toast(window.window_handle().window_id(), &announcement, parts, cx);
        window.refresh();
    });
    show_toast_with_action_in(
        Some(window),
        text,
        ToastKind::Info,
        ToastAction {
            id: "seasonal-toast-turn-off".into(),
            label: t("seasonal.toast.turnOff").into(),
            on_press,
        },
        cx,
    );
    let list = announce::record(&announced(cx), &due, today);
    local(cx).announced = list.clone();
    if !refused(cx)
        && let Some(prefs) = file(cx)
    {
        let _ = SeasonalPrefs::set_announced(&prefs, &list);
    }
}

/// The toast's Turn off: each half that was on goes off (sounds first, then effects), then one toast says until when,
/// or which half could not be changed and where to try again. A half that worked stays off when the other fails.
fn turn_off_from_toast(window: WindowId, a: &Announcement, parts: Parts, cx: &mut App) {
    let parts = announce::effective(a, parts);
    let sounds = parts.sounds.then(|| turn_off(cx));
    let effects = parts.effects.then(|| effects::prefs::turn_off(cx));
    if matches!(sounds, Some(Err(_))) {
        show_error_toast_in(Some(window), t("seasonal.toast.turnOffFailed"), cx);
        return;
    }
    if matches!(effects, Some(Err(_))) {
        show_error_toast_in(Some(window), t("effects.saveFailed"), cx);
        return;
    }
    let through = [sounds, effects]
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .max();
    let (Some(key), Some(through)) = (announce::turned_off_key(a, parts), through) else {
        return;
    };
    let back = through
        .checked_add(1.day())
        .map(day_month)
        .unwrap_or_default();
    let text = tf(key, &[("theme", t(a.theme.name_key())), ("date", &back)]);
    show_toast_in(Some(window), text, cx);
}
