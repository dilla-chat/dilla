//! The plumbing both one-holiday switches share (seasonal sounds' `sounds.seasonalOffThrough`, seasonal effects'
//! `effects.seasonalOffThrough`): each switch's last off day lives in the device's `desktop.json` and is mirrored in the
//! session. Unlike its siblings this module is not pure: it reads the app's globals and writes the device file.
//!
//! Every change is written to the session's mirror first, then to the device file, unless the date is the env audition
//! (`DateOverride::from_env`), whose state never reaches the file. A refused or failed write puts the mirror back. Each
//! switch keeps its own key (its `read` and `write`) and its own mirror and refusal hook; the rule is here once.

use dilla_client::prefs::{Prefs, PrefsError};
use gpui::App;
use jiff::civil::Date;

use crate::screens::voice::keys as voice_keys;
use crate::seasonal::DateOverride;

/// One switch's key and session mirror.
pub(crate) struct Switch {
    /// The key's value in a prefs file, as written.
    pub(crate) read: fn(&Prefs) -> Option<String>,
    /// Writes the key; `None` removes it.
    pub(crate) write: fn(&Prefs, Option<&str>) -> Result<(), PrefsError>,
    /// The session mirror's value, once the mirror is made.
    pub(crate) mirror: fn(&App) -> Option<Option<Date>>,
    /// The session mirror's value, made from the device file the first time.
    pub(crate) mirror_mut: fn(&mut App) -> &mut Option<Date>,
    /// Tests: whether this switch's writes are refused, as a device file that cannot be written is.
    pub(crate) refused: fn(&App) -> bool,
}

/// The device file, unless the date is the env audition (its state stays in the session).
pub(crate) fn file(cx: &App) -> Option<Prefs> {
    if cx.try_global::<DateOverride>().is_some_and(|o| o.from_env) {
        return None;
    }
    voice_keys::device(cx)
}

impl Switch {
    /// The key's value in `prefs` (a value that is not a date reads as none).
    pub(crate) fn read_file(&self, prefs: &Prefs) -> Option<Date> {
        (self.read)(prefs).and_then(|day| day.parse().ok())
    }

    /// The value in the device file, if the app has one.
    pub(crate) fn read_device(&self, cx: &App) -> Option<Date> {
        voice_keys::device(cx)
            .as_ref()
            .and_then(|p| self.read_file(p))
    }

    /// The switch's last off day: the session's, else the device file's.
    pub(crate) fn off_through(&self, cx: &App) -> Option<Date> {
        match (self.mirror)(cx) {
            Some(local) => local,
            None => self.read_device(cx),
        }
    }

    /// Writes the switch: the session first, then the device file; a refused or failed write puts the session's value
    /// back.
    pub(crate) fn write(&self, through: Option<Date>, cx: &mut App) -> Result<(), PrefsError> {
        let before = std::mem::replace((self.mirror_mut)(cx), through);
        let written = if (self.refused)(cx) {
            Err(PrefsError::Io("refused".into()))
        } else {
            match file(cx) {
                Some(prefs) => (self.write)(&prefs, through.map(|d| d.to_string()).as_deref()),
                None => Ok(()),
            }
        };
        if written.is_err() {
            *(self.mirror_mut)(cx) = before;
        }
        written
    }
}
