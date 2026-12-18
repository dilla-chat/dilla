//! Seasonal sounds' glue in the Voice section (seasonal sounds spec S6, S7): the session's switch and announced list,
//! and the set the cues play today. The calendar and the rules are `crate::seasonal`'s.

use gpui::{App, Global};
use jiff::civil::Date;

use crate::seasonal::calendar::Theme;
use crate::seasonal::{active_date, switch};

/// The session's mirror of the device file's two seasonal values (S7): written first on every change, and all there is
/// without a device file or during the env audition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Local {
    pub(crate) off_through: Option<Date>,
    pub(crate) announced: Vec<String>,
}

impl Global for Local {}

/// The switch's `off_through` as saved on the device. Task 5 reads `desktop.json`; until then nothing is saved.
fn saved_off_through(_cx: &App) -> Option<Date> {
    None
}

/// The switch's `off_through`: the session's value, else the saved one.
fn off_through(cx: &App) -> Option<Date> {
    match cx.try_global::<Local>() {
        Some(local) => local.off_through,
        None => saved_off_through(cx),
    }
}

/// The set the cues play now: the active date's theme while the switch is on, else `None` (the default set). Read at
/// each play, so an app open over midnight changes set with no timer.
pub fn current_set(cx: &App) -> Option<Theme> {
    switch::set_for(active_date(cx)?, off_through(cx))
}
