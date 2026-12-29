//! Non-secret preferences, as JSON objects on disk: one per instance (`<data_dir>/prefs.json`: layout, voice settings,
//! notification defaults) and one for the whole app (`<root>/desktop.json`: what the instance manager and the
//! window keep). Keys are dotted names owned by one area each (`layout.*` is the shell's; clients/desktop/OWNERSHIP.md).
//!
//! A write keeps every key it did not set, also keys this build does not know (a newer build's, another area's written
//! through another handle): it reads the file again, changes its one key and replaces the file whole (written to a
//! temporary file, then renamed). A missing or broken file reads as empty. One that is there and cannot be read, as when
//! another program has it open, is read as soon as it can be, and is not written before.
//!
//! The files are not encrypted, so nothing that a person writes goes there: unsent text is in the encrypted store
//! ([`crate::features::drafts`]).
//!
//! Never a secret: tokens, keys and passwords live in the OS keychain and the encrypted store. A key that names one
//! (a word `token`, `key` or `secret`, see [`names_a_secret`]) panics in debug builds.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Why a preference was not written.
#[derive(Debug, thiserror::Error)]
pub enum PrefsError {
    #[error("the preference could not be encoded: {0}")]
    Encode(String),
    #[error("the preferences file could not be written: {0}")]
    Io(String),
}

impl From<std::io::Error> for PrefsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl PrefsError {
    /// The code for a log line, never the text (a path or an OS message).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Encode(_) => "encode",
            Self::Io(_) => "io",
        }
    }
}

/// One preferences file. Cheap to clone; clones share the cache. Its Debug names the file and counts the keys: a value
/// can name whom the person talks to, so none is printed (R21).
#[derive(Clone)]
pub struct Prefs {
    path: PathBuf,
    /// What the file holds; `None` until it could be read.
    cache: Arc<Mutex<Option<Map<String, Value>>>>,
}

impl std::fmt::Debug for Prefs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys = (self.cache.lock()).map_or(0, |c| c.as_ref().map_or(0, Map::len));
        f.debug_struct("Prefs")
            .field("path", &self.path)
            .field("keys", &keys)
            .finish()
    }
}

/// Serialises read-modify-write of every preferences file in this process.
static WRITE: Mutex<()> = Mutex::new(());

impl Prefs {
    /// The instance's preferences, `<data_dir>/prefs.json`.
    pub fn instance(data_dir: &Path) -> Prefs {
        Self::open(data_dir.join("prefs.json"))
    }

    /// The app-wide preferences, `<root>/desktop.json`.
    pub fn app(root: &Path) -> Prefs {
        Self::open(root.join("desktop.json"))
    }

    /// The preferences in `path`, read once now, or as soon as they can be.
    pub fn open(path: PathBuf) -> Prefs {
        let cache = Arc::new(Mutex::new(patiently(|| load(&path)).ok()));
        Prefs { path, cache }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The value under `key`, or `None` when it is absent or not a `T`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let value = self.cached(|map| map.get(key).cloned())?;
        serde_json::from_value(value?).ok()
    }

    /// `f` of what the file holds; `None` while it cannot be read.
    fn cached<T>(&self, f: impl FnOnce(&Map<String, Value>) -> T) -> Option<T> {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.is_none() {
            *cache = load(&self.path).ok();
        }
        cache.as_ref().map(f)
    }

    /// Reads the file again.
    pub(crate) fn reload(&self) -> Result<(), PrefsError> {
        let map = load(&self.path)?;
        self.keep(map);
        Ok(())
    }

    fn keep(&self, map: Map<String, Value>) {
        *self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(map);
    }

    /// Every key that holds a text value, with it (account sync seeds the synced ones when it is turned on).
    pub fn text_values(&self) -> Vec<(String, String)> {
        let text = |(k, v): (&String, &Value)| Some((k.clone(), v.as_str()?.to_owned()));
        self.cached(|map| map.iter().filter_map(text).collect())
            .unwrap_or_default()
    }

    /// Writes `v` under `key`, keeping every other key in the file.
    pub fn set<T: Serialize>(&self, key: &str, v: &T) -> Result<(), PrefsError> {
        debug_assert!(
            !names_a_secret(key),
            "preference {key:?} names a secret: secrets go to the keychain, never to prefs"
        );
        debug_assert!(
            !crate::features::drafts::is_own(key),
            "preference {key:?} is what a person wrote: that goes to the encrypted store"
        );
        let value = serde_json::to_value(v).map_err(|e| PrefsError::Encode(e.to_string()))?;
        self.update(|map| {
            map.insert(key.to_owned(), value);
        })
    }

    /// Removes `key`, keeping every other key in the file.
    pub fn remove(&self, key: &str) -> Result<(), PrefsError> {
        self.update(|map| {
            map.remove(key);
        })
    }

    /// Removes every text that `of` names by its key and itself, as the file has them now, also what a write that never
    /// ended left beside the file. `Ok` when the disk has it so, and a power cut cannot bring the old file back.
    pub(crate) fn forget(&self, of: impl Fn(&str, &str) -> bool) -> Result<(), PrefsError> {
        let of = |key: &str, value: &Value| value.as_str().is_some_and(|text| of(key, text));
        if load(&self.path)?.iter().any(|(key, value)| of(key, value)) {
            self.update(|map| map.retain(|key, value| !of(key, value)))?;
            let file = std::fs::OpenOptions::new().write(true).open(&self.path)?;
            file.sync_all()?;
            #[cfg(unix)]
            if let Some(dir) = self.path.parent() {
                std::fs::File::open(dir)?.sync_all()?;
            }
            return Ok(());
        }
        match std::fs::remove_file(self.unfinished()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Where a write puts the file before it takes its name.
    fn unfinished(&self) -> PathBuf {
        self.path.with_extension("json.tmp")
    }

    /// One read, change and write of the file. What cannot be read is never replaced: that would drop all it holds.
    pub(crate) fn update(&self, f: impl FnOnce(&mut Map<String, Value>)) -> Result<(), PrefsError> {
        let _write = WRITE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut map = patiently(|| load(&self.path))?;
        f(&mut map);
        let bytes = serde_json::to_vec_pretty(&Value::Object(map.clone()))
            .map_err(|e| PrefsError::Encode(e.to_string()))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.unfinished();
        std::fs::write(&tmp, bytes)?;
        patiently(|| std::fs::rename(&tmp, &self.path))?;
        self.keep(map);
        Ok(())
    }
}

/// Tries `f` up to five times in 80 ms: a virus scanner or a backup can have the file open for a moment.
fn patiently<T>(f: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..4 {
        if let Ok(done) = f() {
            return Ok(done);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    f()
}

/// What the file holds; empty when there is none or it is broken, an error when it is there and cannot be read now.
fn load(path: &Path) -> std::io::Result<Map<String, Value>> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        read => read?,
    };
    Ok(match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    })
}

/// Whether a preference key names a secret: one of its words (split at `.`, `_`, `-` and lower-to-upper case changes)
/// is `token`, `key` or `secret`. `gifs.apiKey`, `session_token` and `push.secret` do; `layout.sidebarWidth` and
/// `keyboard.hints` do not.
pub fn names_a_secret(key: &str) -> bool {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if matches!(c, '.' | '_' | '-') {
            words.push(std::mem::take(&mut word));
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower {
            words.push(std::mem::take(&mut word));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    words.push(word);
    words
        .iter()
        .any(|w| matches!(w.as_str(), "token" | "key" | "secret"))
}

/// The shell's own preferences, the `layout.*` keys (Task 8): the two pane widths the person dragged to (CSS px; absent =
/// the default) and the categories collapsed per server. A channel's mute is the notify area's account setting (Task
/// 22), not a layout key. A wrong-typed or non-positive width reads as absent, as `readPaneWidths` does on the web.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutPrefs {
    pub sidebar: Option<f32>,
    pub aside: Option<f32>,
}

impl LayoutPrefs {
    pub const SIDEBAR: &'static str = "layout.sidebarWidth";
    pub const ASIDE: &'static str = "layout.asideWidth";
    pub const COLLAPSED: &'static str = "layout.collapsedCategories";

    /// The widths `prefs` keeps.
    pub fn read(prefs: &Prefs) -> Self {
        let width = |key| {
            prefs
                .get::<f64>(key)
                .filter(|w| w.is_finite() && *w > 0.0)
                .map(|w| w as f32)
        };
        Self {
            sidebar: width(Self::SIDEBAR),
            aside: width(Self::ASIDE),
        }
    }

    /// Keeps `width` under `key` (`None` forgets it, back to the default).
    fn write_width(prefs: &Prefs, key: &str, width: Option<f32>) -> Result<(), PrefsError> {
        match width {
            Some(w) => prefs.set(key, &f64::from(w.round())),
            None => prefs.remove(key),
        }
    }

    pub fn write_sidebar(prefs: &Prefs, width: Option<f32>) -> Result<(), PrefsError> {
        Self::write_width(prefs, Self::SIDEBAR, width)
    }

    pub fn write_aside(prefs: &Prefs, width: Option<f32>) -> Result<(), PrefsError> {
        Self::write_width(prefs, Self::ASIDE, width)
    }

    /// The hex ids (of categories, of channels) kept in the list under `key`.
    pub fn ids(prefs: &Prefs, key: &str) -> Vec<String> {
        prefs.get::<Vec<String>>(key).unwrap_or_default()
    }

    /// Adds `id` to the list under `key`, or takes it out when it is there (`on` says which); the list stays sorted.
    pub fn set_id(prefs: &Prefs, key: &str, id: &str, on: bool) -> Result<(), PrefsError> {
        let mut ids = Self::ids(prefs, key);
        ids.retain(|i| i != id);
        if on {
            ids.push(id.to_owned());
        }
        ids.sort();
        if ids.is_empty() {
            prefs.remove(key)
        } else {
            prefs.set(key, &ids)
        }
    }
}

/// System-wide shortcuts (desktop polish 1, #161, D3, D7), the device's (`<root>/desktop.json`, as the mute and deafen keys
/// are): the switch "Shortcuts work in other apps", off unless the person turned it on, and the set of shortcuts last bound
/// through the GlobalShortcuts portal, so a start with the same set binds without the system's dialog. The set names the
/// shortcut ids and their XDG triggers only (`mute=CTRL+SHIFT+m;deafen=CTRL+SHIFT+d`).
pub struct GlobalKeysPrefs;

impl GlobalKeysPrefs {
    pub const ON: &'static str = "keys.global";
    pub const BOUND: &'static str = "keys.globalBound";

    /// Whether the switch is on (absent or not a bool: off, D3).
    pub fn on(prefs: &Prefs) -> bool {
        prefs.get::<bool>(Self::ON).unwrap_or(false)
    }

    /// Turns the switch on or off (off is the default, so it is removed).
    pub fn set_on(prefs: &Prefs, on: bool) -> Result<(), PrefsError> {
        if on {
            prefs.set(Self::ON, &true)
        } else {
            prefs.remove(Self::ON)
        }
    }

    /// The set last bound through the portal.
    pub fn bound(prefs: &Prefs) -> Option<String> {
        prefs.get::<String>(Self::BOUND)
    }

    /// Keeps the set just bound through the portal.
    pub fn set_bound(prefs: &Prefs, set: &str) -> Result<(), PrefsError> {
        prefs.set(Self::BOUND, &set)
    }
}

/// The corner of the screen the voice overlay sits in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlayCorner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl OverlayCorner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "top-left" => Some(Self::TopLeft),
            "top-right" => Some(Self::TopRight),
            "bottom-left" => Some(Self::BottomLeft),
            "bottom-right" => Some(Self::BottomRight),
            _ => None,
        }
    }
}

/// The voice overlay (who is speaking, over other apps), the device's (`<root>/desktop.json`): the switch, off unless the
/// person turned it on, and the corner it sits in.
pub struct OverlayPrefs;

impl OverlayPrefs {
    pub const ON: &'static str = "overlay.speaking";
    pub const CORNER: &'static str = "overlay.corner";

    /// Whether the switch is on (absent or not a bool: off).
    pub fn on(prefs: &Prefs) -> bool {
        prefs.get::<bool>(Self::ON).unwrap_or(false)
    }

    /// Turns the switch on or off (off is the default, so it is removed).
    pub fn set_on(prefs: &Prefs, on: bool) -> Result<(), PrefsError> {
        if on {
            prefs.set(Self::ON, &true)
        } else {
            prefs.remove(Self::ON)
        }
    }

    /// The corner (absent or invalid: top left).
    pub fn corner(prefs: &Prefs) -> OverlayCorner {
        prefs
            .get::<String>(Self::CORNER)
            .and_then(|s| OverlayCorner::parse(&s))
            .unwrap_or_default()
    }

    pub fn set_corner(prefs: &Prefs, corner: OverlayCorner) -> Result<(), PrefsError> {
        prefs.set(Self::CORNER, &corner.as_str())
    }
}

/// Seasonal sounds' two values in the device's `desktop.json` (seasonal sounds spec S7): the last day a switch-off
/// covers, and the holiday windows already announced. The app, not an instance, plays the sounds and shows the toast.
pub struct SeasonalPrefs;

impl SeasonalPrefs {
    /// `"YYYY-MM-DD"`, absent while seasonal sounds are on.
    pub const OFF_THROUGH: &'static str = "sounds.seasonalOffThrough";
    /// `["<slug>:<window start>", …]`, for example `["christmas:2027-12-24"]`.
    pub const ANNOUNCED: &'static str = "sounds.seasonalAnnounced";

    /// The saved switch-off's last day, as written (the reader parses it).
    pub fn off_through(prefs: &Prefs) -> Option<String> {
        prefs.get::<String>(Self::OFF_THROUGH)
    }

    /// Saves the switch-off's last day; `None` (switched on) removes the key.
    pub fn set_off_through(prefs: &Prefs, through: Option<&str>) -> Result<(), PrefsError> {
        match through {
            Some(day) => prefs.set(Self::OFF_THROUGH, &day),
            None => prefs.remove(Self::OFF_THROUGH),
        }
    }

    /// The announced windows (absent or not a list of strings: none).
    pub fn announced(prefs: &Prefs) -> Vec<String> {
        prefs
            .get::<Vec<String>>(Self::ANNOUNCED)
            .unwrap_or_default()
    }

    pub fn set_announced(prefs: &Prefs, ids: &[String]) -> Result<(), PrefsError> {
        prefs.set(Self::ANNOUNCED, &ids)
    }
}

/// Seasonal effects' switch in the device's `desktop.json`: the last day a switch-off covers (seasonal sounds' rule).
/// Separate from [`SeasonalPrefs`]: effects and sounds switch apart.
pub struct EffectsPrefs;

impl EffectsPrefs {
    /// `"YYYY-MM-DD"`, absent while seasonal effects are on.
    pub const OFF_THROUGH: &'static str = "effects.seasonalOffThrough";

    /// The saved switch-off's last day, as written (the reader parses it).
    pub fn off_through(prefs: &Prefs) -> Option<String> {
        prefs.get::<String>(Self::OFF_THROUGH)
    }

    /// Saves the switch-off's last day; `None` (switched on) removes the key.
    pub fn set_off_through(prefs: &Prefs, through: Option<&str>) -> Result<(), PrefsError> {
        match through {
            Some(day) => prefs.set(Self::OFF_THROUGH, &day),
            None => prefs.remove(Self::OFF_THROUGH),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dilla-prefs-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A file that is there and cannot be read is not taken for an empty one: nothing says that a key is gone from it.
    #[test]
    fn a_file_that_cannot_be_read_has_forgotten_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::instance(dir.path());
        assert!(prefs.forget(|_, _| true).is_ok(), "there is none");
        std::fs::create_dir(prefs.path()).unwrap();
        assert!(prefs.forget(|_, _| true).is_err());
    }

    /// The file could not be read when it was opened, and can be now: what it holds is there, and a write keeps it.
    #[test]
    fn a_file_that_could_not_be_read_is_read_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        std::fs::create_dir(&path).unwrap();
        let prefs = Prefs::instance(dir.path());
        assert_eq!(prefs.get::<u32>("a"), None);
        assert!(prefs.set("b", &2u32).is_err());
        assert!(path.is_dir(), "nothing took its place");
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, r#"{"a": 1, "c": "text"}"#).unwrap();
        assert_eq!(prefs.get::<u32>("a"), Some(1));
        prefs.set("b", &2u32).unwrap();
        let again = Prefs::instance(dir.path());
        assert_eq!((again.get("a"), again.get("b")), (Some(1), Some(2)));
        assert_eq!(again.text_values(), [("c".to_owned(), "text".to_owned())]);
    }

    /// R21: no value reaches the preferences' Debug output.
    #[test]
    fn a_value_stays_out_of_debug() {
        let dir = scratch("debug");
        let prefs = Prefs::instance(&dir);
        prefs
            .set(&format!("voice.volumes.{}", "ab".repeat(16)), &"zebra")
            .unwrap();
        let shown = format!("{prefs:?}");
        assert!(!shown.contains("zebra"), "{} bytes", shown.len());
        assert!(shown.contains("keys: 1"), "the keys are counted");
    }

    #[test]
    fn prefs_round_trip_keeps_unknown_keys() {
        let dir = scratch("round-trip");
        let path = dir.join("prefs.json");
        // A newer build's key and an unknown nested value are in the file before this build writes.
        std::fs::write(
            &path,
            r#"{"future.flag": {"nested": [1, 2]}, "layout.sidebarWidth": 240}"#,
        )
        .unwrap();
        let prefs = Prefs::instance(&dir);
        assert_eq!(prefs.get::<u32>("layout.sidebarWidth"), Some(240));
        prefs.set("layout.sidebarWidth", &300u32).unwrap();
        prefs.set("notify.general", &"mentions").unwrap();
        // Another handle on the same file, written after the first one read it: neither loses the other's key.
        let other = Prefs::instance(&dir);
        other.set("voice.noiseMode", &"enhanced").unwrap();
        prefs.set("layout.asideWidth", &340u32).unwrap();

        let again = Prefs::instance(&dir);
        assert_eq!(again.get::<u32>("layout.sidebarWidth"), Some(300));
        assert_eq!(again.get::<u32>("layout.asideWidth"), Some(340));
        assert_eq!(
            again.get::<String>("notify.general").as_deref(),
            Some("mentions")
        );
        assert_eq!(
            again.get::<String>("voice.noiseMode").as_deref(),
            Some("enhanced")
        );
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["future.flag"], serde_json::json!({"nested": [1, 2]}));
        // A wrong type reads as absent; a removed key is gone, the rest stays.
        assert_eq!(again.get::<bool>("layout.sidebarWidth"), None);
        again.remove("notify.general").unwrap();
        assert_eq!(Prefs::instance(&dir).get::<String>("notify.general"), None);
        assert_eq!(
            Prefs::instance(&dir).get::<u32>("layout.sidebarWidth"),
            Some(300)
        );
        // The app-wide file is a separate one.
        let app = Prefs::app(&dir);
        assert_eq!(app.path(), dir.join("desktop.json"));
        assert_eq!(app.get::<u32>("layout.sidebarWidth"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_file_reads_as_empty() {
        let dir = scratch("broken");
        assert_eq!(Prefs::instance(&dir).get::<u32>("a"), None);
        std::fs::write(dir.join("prefs.json"), b"[not an object").unwrap();
        let prefs = Prefs::instance(&dir);
        assert_eq!(prefs.get::<u32>("a"), None);
        prefs.set("a", &1u32).unwrap();
        assert_eq!(Prefs::instance(&dir).get::<u32>("a"), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secret_names_are_words_not_substrings() {
        for key in [
            "auth.token",
            "session_token",
            "sessionToken",
            "gifs.apiKey",
            "gifs.api-key",
            "push.secret",
            "Key",
            "voice.pttKey",
        ] {
            assert!(names_a_secret(key), "{key}");
        }
        for key in [
            "layout.sidebarWidth",
            "keyboard.hints",
            "voice.pttChord",
            "keys.mute",
            "keys.deafen",
            GlobalKeysPrefs::ON,
            GlobalKeysPrefs::BOUND,
            OverlayPrefs::ON,
            OverlayPrefs::CORNER,
            "monkey",
            "tokens.seen",
        ] {
            assert!(!names_a_secret(key), "{key}");
        }
    }

    /// #161, D3: the system-wide switch is the device's and off by default; turning it off removes the key; the bound set
    /// is kept apart from it.
    #[test]
    fn the_system_wide_switch_is_off_by_default() {
        let dir = scratch("global-keys");
        let device = Prefs::app(&dir);
        assert!(!GlobalKeysPrefs::on(&device));
        device.set(GlobalKeysPrefs::ON, &"yes").unwrap();
        assert!(!GlobalKeysPrefs::on(&device), "not a bool: off");
        GlobalKeysPrefs::set_on(&device, true).unwrap();
        assert!(GlobalKeysPrefs::on(&Prefs::app(&dir)));
        GlobalKeysPrefs::set_bound(&device, "mute=CTRL+SHIFT+m").unwrap();
        GlobalKeysPrefs::set_on(&device, false).unwrap();
        assert_eq!(device.get::<bool>(GlobalKeysPrefs::ON), None);
        assert_eq!(
            GlobalKeysPrefs::bound(&Prefs::app(&dir)).as_deref(),
            Some("mute=CTRL+SHIFT+m")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seasonal sounds (S7): both keys round-trip in the device's file, `None` removes the switch's, neither names a
    /// secret, and the overlay's keys survive a write.
    #[test]
    fn seasonal_prefs_round_trip_and_keep_other_keys() {
        let dir = scratch("seasonal");
        let prefs = Prefs::app(&dir);
        OverlayPrefs::set_on(&prefs, true).unwrap();
        OverlayPrefs::set_corner(&prefs, OverlayCorner::BottomRight).unwrap();
        assert_eq!(SeasonalPrefs::off_through(&prefs), None);
        assert!(SeasonalPrefs::announced(&prefs).is_empty());
        SeasonalPrefs::set_off_through(&prefs, Some("2027-12-26")).unwrap();
        let ids = vec![
            "christmas:2027-12-24".to_owned(),
            "new-year:2027-12-31".to_owned(),
        ];
        SeasonalPrefs::set_announced(&prefs, &ids).unwrap();
        let again = Prefs::app(&dir);
        assert_eq!(
            SeasonalPrefs::off_through(&again).as_deref(),
            Some("2027-12-26")
        );
        assert_eq!(SeasonalPrefs::announced(&again), ids);
        assert_eq!(
            again.get::<String>("sounds.seasonalOffThrough").as_deref(),
            Some("2027-12-26")
        );
        SeasonalPrefs::set_off_through(&again, None).unwrap();
        assert_eq!(SeasonalPrefs::off_through(&Prefs::app(&dir)), None);
        assert_eq!(
            Prefs::app(&dir).get::<Value>(SeasonalPrefs::OFF_THROUGH),
            None
        );
        assert!(OverlayPrefs::on(&Prefs::app(&dir)));
        assert_eq!(
            OverlayPrefs::corner(&Prefs::app(&dir)),
            OverlayCorner::BottomRight
        );
        assert_eq!(SeasonalPrefs::announced(&Prefs::app(&dir)), ids);
        for key in [SeasonalPrefs::OFF_THROUGH, SeasonalPrefs::ANNOUNCED] {
            assert!(!names_a_secret(key), "{key}");
        }
        again.set(SeasonalPrefs::ANNOUNCED, &"not a list").unwrap();
        assert!(
            SeasonalPrefs::announced(&again).is_empty(),
            "not a list: none"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seasonal effects: the switch's key round-trips in the device's file, `None` removes it, it names no secret, and
    /// seasonal sounds' keys survive a write.
    #[test]
    fn effects_prefs_round_trip_and_keep_other_keys() {
        let dir = scratch("effects");
        let prefs = Prefs::app(&dir);
        SeasonalPrefs::set_off_through(&prefs, Some("2027-12-26")).unwrap();
        let ids = vec!["christmas:2027-12-24".to_owned()];
        SeasonalPrefs::set_announced(&prefs, &ids).unwrap();
        assert_eq!(EffectsPrefs::off_through(&prefs), None);
        EffectsPrefs::set_off_through(&prefs, Some("2028-01-06")).unwrap();
        let again = Prefs::app(&dir);
        assert_eq!(
            EffectsPrefs::off_through(&again).as_deref(),
            Some("2028-01-06")
        );
        assert_eq!(
            again.get::<String>("effects.seasonalOffThrough").as_deref(),
            Some("2028-01-06")
        );
        EffectsPrefs::set_off_through(&again, None).unwrap();
        assert_eq!(EffectsPrefs::off_through(&Prefs::app(&dir)), None);
        assert_eq!(
            Prefs::app(&dir).get::<Value>(EffectsPrefs::OFF_THROUGH),
            None
        );
        assert_eq!(
            SeasonalPrefs::off_through(&Prefs::app(&dir)).as_deref(),
            Some("2027-12-26")
        );
        assert_eq!(SeasonalPrefs::announced(&Prefs::app(&dir)), ids);
        assert!(!names_a_secret(EffectsPrefs::OFF_THROUGH));
        assert!(!names_a_secret("effects.seasonalOffThrough"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_is_off_by_default_and_off_removes_the_key() {
        let dir = scratch("overlay-on");
        let prefs = Prefs::app(&dir);
        assert!(!OverlayPrefs::on(&prefs));
        OverlayPrefs::set_on(&prefs, true).unwrap();
        assert!(OverlayPrefs::on(&Prefs::app(&dir)));
        OverlayPrefs::set_on(&prefs, false).unwrap();
        assert_eq!(prefs.get::<bool>("overlay.speaking"), None);
        assert!(!OverlayPrefs::on(&prefs));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_corner_round_trips_and_bad_values_read_top_left() {
        let dir = scratch("overlay-corner");
        let prefs = Prefs::app(&dir);
        assert_eq!(OverlayPrefs::corner(&prefs), OverlayCorner::TopLeft);
        for corner in [
            OverlayCorner::TopLeft,
            OverlayCorner::TopRight,
            OverlayCorner::BottomLeft,
            OverlayCorner::BottomRight,
        ] {
            OverlayPrefs::set_corner(&prefs, corner).unwrap();
            assert_eq!(OverlayPrefs::corner(&Prefs::app(&dir)), corner);
        }
        prefs.set("overlay.corner", &"middle").unwrap();
        assert_eq!(OverlayPrefs::corner(&prefs), OverlayCorner::TopLeft);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_prefs_keep_widths_and_id_lists() {
        let dir = scratch("layout");
        let prefs = Prefs::instance(&dir);
        assert_eq!(LayoutPrefs::read(&prefs), LayoutPrefs::default());
        LayoutPrefs::write_sidebar(&prefs, Some(324.4)).unwrap();
        LayoutPrefs::write_aside(&prefs, Some(300.0)).unwrap();
        let again = Prefs::instance(&dir);
        assert_eq!(
            LayoutPrefs::read(&again),
            LayoutPrefs {
                sidebar: Some(324.0),
                aside: Some(300.0)
            }
        );
        // A reset forgets the width; a junk width reads as absent.
        LayoutPrefs::write_sidebar(&again, None).unwrap();
        again.set(LayoutPrefs::ASIDE, &-4.0f64).unwrap();
        assert_eq!(LayoutPrefs::read(&again), LayoutPrefs::default());
        // Id lists toggle and stay sorted and unique.
        LayoutPrefs::set_id(&again, LayoutPrefs::COLLAPSED, "bb", true).unwrap();
        LayoutPrefs::set_id(&again, LayoutPrefs::COLLAPSED, "aa", true).unwrap();
        LayoutPrefs::set_id(&again, LayoutPrefs::COLLAPSED, "aa", true).unwrap();
        assert_eq!(
            LayoutPrefs::ids(&again, LayoutPrefs::COLLAPSED),
            ["aa", "bb"]
        );
        LayoutPrefs::set_id(&again, LayoutPrefs::COLLAPSED, "aa", false).unwrap();
        LayoutPrefs::set_id(&again, LayoutPrefs::COLLAPSED, "bb", false).unwrap();
        assert!(LayoutPrefs::ids(&again, LayoutPrefs::COLLAPSED).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "names a secret")]
    fn prefs_never_hold_secrets() {
        let dir = scratch("secret");
        Prefs::instance(&dir)
            .set("auth.token", &"abc")
            .expect("never reached: the write panics first");
    }
}
