//! The voice settings as the device keeps them (`<data_dir>/prefs.json`, the `voice.*` keys of OWNERSHIP.md), validated the
//! way client-core validates the web's `voice.*` settings: a value the key does not admit reads as its default, and a
//! setter refuses one.
//!
//! The web writes these as account settings; the desktop keeps them in the instance's prefs file (the device is the
//! unit: its microphone, its speaker, its key). The names are the web's, except the push-to-talk key, which is
//! `voice.pttChord` (a key whose words include `key` is refused by [`crate::prefs`]).

use crate::prefs::{Prefs, PrefsError};

use super::volume::{Volumes, is_percent, is_user_id, is_volume};

pub const INPUT: &str = "voice.input";
pub const OUTPUT: &str = "voice.output";
pub const MODE: &str = "voice.mode";
pub const PTT_CHORD: &str = "voice.pttChord";
pub const NOISE: &str = "voice.noise";
/// The last noise mode that was not `off`: what the call panel's toggle switches back to.
pub const NOISE_LAST: &str = "voice.noiseLast";
pub const INPUT_VOLUME: &str = "voice.inputVolume";
pub const OUTPUT_VOLUME: &str = "voice.outputVolume";
/// The volume of the app's own sounds (cues, ring, holiday sounds, the About tune), 0..100 %; per device.
pub const APP_SOUNDS_VOLUME: &str = "voice.appSoundsVolume";
pub const SENSITIVITY_AUTO: &str = "voice.sensitivityAuto";
pub const SENSITIVITY: &str = "voice.sensitivity";
pub const PTT_RELEASE: &str = "voice.pttRelease";
pub const ECHO: &str = "voice.echo";
pub const AGC: &str = "voice.agc";
/// `voice.volume.<user>` of the web, as one object (user id to 0..200 in steps of 10).
pub const VOLUMES: &str = "voice.volumes";
/// `voice.streamVolume.<user>` of the web, as one object.
pub const STREAM_VOLUMES: &str = "voice.streamVolumes";
/// The mute chord of Settings -> Keyboard (desktop polish 1, D5), as GPUI writes a keystroke; absent: the default. Kept
/// per device (`Prefs::app`, Jonas 2026-11-30): the keymap and its handlers are the app's, one for every instance.
pub const MUTE_CHORD: &str = "keys.mute";
/// The deafen chord, the same way.
pub const DEAFEN_CHORD: &str = "keys.deafen";

/// The three actions whose keys the person may change (D5): every other shortcut stays fixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceAction {
    Mute,
    Deafen,
    PushToTalk,
}

impl VoiceAction {
    pub const ALL: [Self; 3] = [Self::Mute, Self::Deafen, Self::PushToTalk];
}

/// The keys of the three voice actions, as GPUI keystroke strings (`ctrl-shift-m`): mute and deafen are the device's
/// (`<root>/desktop.json`) and fall back to their defaults; push to talk is the instance's (`voice.pttChord`, its
/// listener is per window) and has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceKeys {
    pub mute: String,
    pub deafen: String,
    pub ptt: Option<String>,
}

impl Default for VoiceKeys {
    fn default() -> Self {
        Self {
            mute: Self::DEFAULT_MUTE.to_owned(),
            deafen: Self::DEFAULT_DEAFEN.to_owned(),
            ptt: None,
        }
    }
}

impl VoiceKeys {
    pub const DEFAULT_MUTE: &'static str = "ctrl-shift-m";
    pub const DEFAULT_DEAFEN: &'static str = "ctrl-shift-d";

    /// The keys the device's prefs (mute, deafen) and the instance's (push to talk; `None`: none) hold; a stored chord
    /// that names no key, or types text, reads as the default.
    pub fn read(device: Option<&Prefs>, instance: Option<&Prefs>) -> Self {
        let chord = |key: &str, default: &str| {
            device
                .and_then(|d| super::ptt::stored_chord(d.get::<String>(key).as_deref()))
                .unwrap_or_else(|| default.to_owned())
        };
        Self {
            mute: chord(MUTE_CHORD, Self::DEFAULT_MUTE),
            deafen: chord(DEAFEN_CHORD, Self::DEFAULT_DEAFEN),
            ptt: instance.and_then(|i| VoiceValues::read(i).ptt_chord),
        }
    }

    /// The prefs key of `action`: mute and deafen in the device's file, push to talk in the instance's.
    pub fn pref_key(action: VoiceAction) -> &'static str {
        match action {
            VoiceAction::Mute => MUTE_CHORD,
            VoiceAction::Deafen => DEAFEN_CHORD,
            VoiceAction::PushToTalk => PTT_CHORD,
        }
    }

    /// Once per instance: a mute or deafen key an earlier build kept in the instance's prefs moves to the device's when
    /// the device has none (it is taken out of the instance's either way, so it is looked at once). Whether the device's
    /// keys changed.
    pub fn adopt(device: &Prefs, instance: &Prefs) -> Result<bool, VoiceError> {
        let mut changed = false;
        for key in [MUTE_CHORD, DEAFEN_CHORD] {
            let Some(stored) = instance.get::<String>(key) else {
                continue;
            };
            if device.get::<String>(key).is_none()
                && let Some(chord) = super::ptt::stored_chord(Some(&stored))
            {
                device.set(key, &chord)?;
                changed = true;
            }
            instance.remove(key)?;
        }
        Ok(changed)
    }

    /// The key `prefs` (the device's for mute and deafen, the instance's for push to talk) holds for `action` when it no
    /// longer binds because it types text, as GPUI writes it: a build before "Refuse all printable" (Jonas 2026-11-30)
    /// took `-` or `§`, or the file was edited by hand. The action then uses its default (mute, deafen) or no key (push
    /// to talk), and Settings -> Keyboard says why until the key is changed or reset. `None`: the stored key binds, names
    /// no key, or there is none.
    pub fn dropped(prefs: &Prefs, action: VoiceAction) -> Option<String> {
        let stored = prefs.get::<String>(Self::pref_key(action))?;
        let chord = super::ptt::Chord::parse(&stored)?;
        chord.types_text().then(|| chord.keystroke())
    }

    /// The key of `action`.
    pub fn get(&self, action: VoiceAction) -> Option<&str> {
        match action {
            VoiceAction::Mute => Some(&self.mute),
            VoiceAction::Deafen => Some(&self.deafen),
            VoiceAction::PushToTalk => self.ptt.as_deref(),
        }
    }

    /// The key `action` has when the person never changed it.
    pub fn default_of(action: VoiceAction) -> Option<&'static str> {
        match action {
            VoiceAction::Mute => Some(Self::DEFAULT_MUTE),
            VoiceAction::Deafen => Some(Self::DEFAULT_DEAFEN),
            VoiceAction::PushToTalk => None,
        }
    }

    /// These keys with `action` on `chord` (`None`: its default), or `Invalid` when the chord names no key or types text.
    /// Nothing is written. Whether another shortcut uses the chord is the desktop's check (it knows the shortcuts).
    pub fn with(&self, action: VoiceAction, chord: Option<&str>) -> Result<Self, VoiceError> {
        let chord = match chord {
            None => None,
            Some(c) => Some(super::ptt::stored_chord(Some(c)).ok_or(VoiceError::Invalid)?),
        };
        let mut next = self.clone();
        match action {
            VoiceAction::Mute => next.mute = chord.unwrap_or_else(|| Self::DEFAULT_MUTE.into()),
            VoiceAction::Deafen => {
                next.deafen = chord.unwrap_or_else(|| Self::DEFAULT_DEAFEN.into());
            }
            VoiceAction::PushToTalk => next.ptt = chord,
        }
        Ok(next)
    }

    /// Checks the chord and writes `action`'s one key to `prefs` (the device's for mute and deafen, the instance's for push
    /// to talk; removed for the default).
    pub fn apply(
        prefs: &Prefs,
        action: VoiceAction,
        chord: Option<&str>,
    ) -> Result<(), VoiceError> {
        let next = Self::default().with(action, chord)?;
        let key = Self::pref_key(action);
        match next.get(action) {
            Some(c) if Some(c) != Self::default_of(action) => prefs.set(key, &c)?,
            _ => prefs.remove(key)?,
        }
        Ok(())
    }
}

/// `voice.mode`: voice activity (the default) or push to talk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputMode {
    #[default]
    Vad,
    Ptt,
}

impl InputMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vad => "vad",
            Self::Ptt => "ptt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "vad" => Some(Self::Vad),
            "ptt" => Some(Self::Ptt),
            _ => None,
        }
    }
}

/// `voice.noise`: what the person chose for noise suppression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoisePreference {
    /// DeepFilterNet3 where this device can run it, else the lightweight suppressor (visibly).
    Automatic,
    /// libwebrtc's own suppressor (the default).
    #[default]
    Lightweight,
    Off,
}

impl NoisePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Lightweight => "lightweight",
            Self::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "automatic" => Some(Self::Automatic),
            "lightweight" | "on" => Some(Self::Lightweight),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Every voice setting of this device.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceValues {
    /// The chosen microphone's id; `None` is the system default.
    pub input: Option<String>,
    /// The chosen speaker's id; `None` is the system default.
    pub output: Option<String>,
    /// 0..200 %.
    pub input_volume: u32,
    pub output_volume: u32,
    /// 0..100 %.
    pub app_sounds_volume: u32,
    pub sensitivity_auto: bool,
    /// The manual threshold, -100..0 dB.
    pub sensitivity_db: i32,
    pub mode: InputMode,
    /// The push-to-talk chord as GPUI writes a keystroke (`f13`, `ctrl-space`; [`super::ptt::stored_chord`]); `None`: no key
    /// set (there is no default key).
    pub ptt_chord: Option<String>,
    /// Push to talk keeps sending this long after the key is let go: 0..1000 ms in steps of 20.
    pub ptt_release_ms: u32,
    pub noise: NoisePreference,
    /// The last mode that was not `Off` (never `Off`): the call panel's noise toggle switches back to it.
    pub noise_last: NoisePreference,
    pub echo: bool,
    pub agc: bool,
    /// Per person, by user id.
    pub volumes: Volumes,
    pub stream_volumes: Volumes,
}

impl Default for VoiceValues {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            input_volume: 100,
            output_volume: 100,
            app_sounds_volume: 100,
            sensitivity_auto: true,
            sensitivity_db: -50,
            mode: InputMode::Vad,
            ptt_chord: None,
            ptt_release_ms: 200,
            noise: NoisePreference::Lightweight,
            noise_last: NoisePreference::Lightweight,
            echo: true,
            agc: true,
            volumes: Volumes::new(),
            stream_volumes: Volumes::new(),
        }
    }
}

/// One change to one setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Input(Option<String>),
    Output(Option<String>),
    InputVolume(u32),
    OutputVolume(u32),
    /// 0..100 %.
    AppSoundsVolume(u32),
    SensitivityAuto(bool),
    Sensitivity(i32),
    Mode(InputMode),
    PttChord(Option<String>),
    PttRelease(u32),
    Noise(NoisePreference),
    Echo(bool),
    Agc(bool),
    /// One person's voice volume (100 forgets the entry).
    UserVolume {
        user: String,
        percent: u32,
    },
    /// One person's shared-screen volume (100 forgets the entry; 0 is the stream mute).
    StreamVolume {
        user: String,
        percent: u32,
    },
}

/// Why a setting was not written.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VoiceError {
    /// The key does not admit the value.
    #[error("the voice setting does not admit this value")]
    Invalid,
    #[error("the voice settings could not be saved: {0}")]
    Prefs(String),
}

impl VoiceError {
    /// The code for a log line, never the text.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Prefs(_) => "prefs",
        }
    }
}

impl From<PrefsError> for VoiceError {
    fn from(e: PrefsError) -> Self {
        Self::Prefs(e.to_string())
    }
}

/// How many people's volumes are kept: more than this in the file are ignored, and a new entry past it is refused.
pub const MAX_VOLUMES: usize = 512;

/// A device id as the host gave it (cpal's, any printable text up to 256 bytes): the id of a device that is gone is
/// kept, so the choice comes back when it is plugged in again.
pub fn is_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

/// The sound host a device id names: the part before its first `:` (`alsa` in `alsa:hw:CARD=…`).
pub fn host_tag(id: &str) -> Option<&str> {
    id.split_once(':').map(|(tag, _)| tag)
}

impl VoiceValues {
    /// The values `prefs` holds; every one it does not hold, or holds in a form its key does not admit, is the default.
    pub fn read(prefs: &Prefs) -> Self {
        let d = Self::default();
        let device = |key: &str| prefs.get::<String>(key).filter(|v| is_device_id(v));
        let percent = |key: &str, default: u32| {
            prefs
                .get::<u32>(key)
                .filter(|v| is_percent(*v))
                .unwrap_or(default)
        };
        let volumes = |key: &str| -> Volumes {
            prefs
                .get::<Volumes>(key)
                .unwrap_or_default()
                .into_iter()
                .filter(|(user, v)| is_user_id(user) && is_volume(*v))
                .take(MAX_VOLUMES)
                .collect()
        };
        Self {
            input: device(INPUT),
            output: device(OUTPUT),
            input_volume: percent(INPUT_VOLUME, d.input_volume),
            output_volume: percent(OUTPUT_VOLUME, d.output_volume),
            app_sounds_volume: prefs
                .get::<u32>(APP_SOUNDS_VOLUME)
                .filter(|v| *v <= 100)
                .unwrap_or(d.app_sounds_volume),
            sensitivity_auto: prefs
                .get::<bool>(SENSITIVITY_AUTO)
                .unwrap_or(d.sensitivity_auto),
            sensitivity_db: prefs
                .get::<i32>(SENSITIVITY)
                .filter(|v| (-100..=0).contains(v))
                .unwrap_or(d.sensitivity_db),
            mode: prefs
                .get::<String>(MODE)
                .and_then(|m| InputMode::parse(&m))
                .unwrap_or(d.mode),
            ptt_chord: prefs
                .get::<String>(PTT_CHORD)
                .and_then(|c| super::ptt::stored_chord(Some(&c))),
            ptt_release_ms: prefs
                .get::<u32>(PTT_RELEASE)
                .filter(|v| *v <= 1000 && v % 20 == 0)
                .unwrap_or(d.ptt_release_ms),
            noise: prefs
                .get::<String>(NOISE)
                .and_then(|n| NoisePreference::parse(&n))
                .unwrap_or(d.noise),
            noise_last: prefs
                .get::<String>(NOISE_LAST)
                .and_then(|n| NoisePreference::parse(&n))
                .filter(|n| *n != NoisePreference::Off)
                .unwrap_or(d.noise_last),
            echo: prefs.get::<bool>(ECHO).unwrap_or(d.echo),
            agc: prefs.get::<bool>(AGC).unwrap_or(d.agc),
            volumes: volumes(VOLUMES),
            stream_volumes: volumes(STREAM_VOLUMES),
        }
    }

    /// What the call panel's noise button sets: `Off` when noise is on, else the last mode that was not `Off`.
    pub fn noise_toggled(&self) -> NoisePreference {
        if self.noise == NoisePreference::Off {
            self.noise_last
        } else {
            NoisePreference::Off
        }
    }

    /// These values with `setting` applied, or why it is refused. Nothing is written.
    pub fn with(&self, setting: &Setting) -> Result<Self, VoiceError> {
        let mut next = self.clone();
        match setting {
            Setting::Input(id) | Setting::Output(id) => {
                if id.as_deref().is_some_and(|id| !is_device_id(id)) {
                    return Err(VoiceError::Invalid);
                }
                if matches!(setting, Setting::Input(_)) {
                    next.input = id.clone();
                } else {
                    next.output = id.clone();
                }
            }
            Setting::InputVolume(v) | Setting::OutputVolume(v) => {
                if !is_percent(*v) {
                    return Err(VoiceError::Invalid);
                }
                if matches!(setting, Setting::InputVolume(_)) {
                    next.input_volume = *v;
                } else {
                    next.output_volume = *v;
                }
            }
            Setting::AppSoundsVolume(v) => {
                if *v > 100 {
                    return Err(VoiceError::Invalid);
                }
                next.app_sounds_volume = *v;
            }
            Setting::SensitivityAuto(on) => next.sensitivity_auto = *on,
            Setting::Sensitivity(db) => {
                if !(-100..=0).contains(db) {
                    return Err(VoiceError::Invalid);
                }
                next.sensitivity_db = *db;
            }
            Setting::Mode(mode) => next.mode = *mode,
            Setting::PttChord(chord) => {
                next.ptt_chord = match chord {
                    None => None,
                    Some(c) => Some(super::ptt::stored_chord(Some(c)).ok_or(VoiceError::Invalid)?),
                };
            }
            Setting::PttRelease(ms) => {
                if *ms > 1000 || ms % 20 != 0 {
                    return Err(VoiceError::Invalid);
                }
                next.ptt_release_ms = *ms;
            }
            Setting::Noise(n) => {
                // The last mode follows every change (R4): a mode records itself, `Off` records the mode it ends.
                if *n != NoisePreference::Off {
                    next.noise_last = *n;
                } else if self.noise != NoisePreference::Off {
                    next.noise_last = self.noise;
                }
                next.noise = *n;
            }
            Setting::Echo(on) => next.echo = *on,
            Setting::Agc(on) => next.agc = *on,
            Setting::UserVolume { user, percent } | Setting::StreamVolume { user, percent } => {
                if !is_user_id(user) || !is_volume(*percent) {
                    return Err(VoiceError::Invalid);
                }
                let map = if matches!(setting, Setting::UserVolume { .. }) {
                    &mut next.volumes
                } else {
                    &mut next.stream_volumes
                };
                if *percent == 100 {
                    map.remove(user);
                } else if map.len() >= MAX_VOLUMES && !map.contains_key(user) {
                    return Err(VoiceError::Invalid);
                } else {
                    map.insert(user.clone(), *percent);
                }
            }
        }
        Ok(next)
    }

    /// Checks `setting`, writes its one key to `prefs` (keeping every other) and returns the values after it.
    pub fn apply(prefs: &Prefs, setting: &Setting) -> Result<Self, VoiceError> {
        let next = Self::read(prefs).with(setting)?;
        let optional = |key: &str, v: &Option<String>| match v {
            Some(v) => prefs.set(key, v),
            None => prefs.remove(key),
        };
        match setting {
            Setting::Input(_) => optional(INPUT, &next.input)?,
            Setting::Output(_) => optional(OUTPUT, &next.output)?,
            Setting::InputVolume(_) => prefs.set(INPUT_VOLUME, &next.input_volume)?,
            Setting::OutputVolume(_) => prefs.set(OUTPUT_VOLUME, &next.output_volume)?,
            Setting::AppSoundsVolume(_) => prefs.set(APP_SOUNDS_VOLUME, &next.app_sounds_volume)?,
            Setting::SensitivityAuto(_) => prefs.set(SENSITIVITY_AUTO, &next.sensitivity_auto)?,
            Setting::Sensitivity(_) => prefs.set(SENSITIVITY, &next.sensitivity_db)?,
            Setting::Mode(_) => prefs.set(MODE, &next.mode.as_str())?,
            Setting::PttChord(_) => optional(PTT_CHORD, &next.ptt_chord)?,
            Setting::PttRelease(_) => prefs.set(PTT_RELEASE, &next.ptt_release_ms)?,
            Setting::Noise(_) => {
                prefs.set(NOISE, &next.noise.as_str())?;
                prefs.set(NOISE_LAST, &next.noise_last.as_str())?;
            }
            Setting::Echo(_) => prefs.set(ECHO, &next.echo)?,
            Setting::Agc(_) => prefs.set(AGC, &next.agc)?,
            Setting::UserVolume { .. } => prefs.set(VOLUMES, &next.volumes)?,
            Setting::StreamVolume { .. } => prefs.set(STREAM_VOLUMES, &next.stream_volumes)?,
        }
        Ok(Self::read(prefs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (std::path::PathBuf, Prefs) {
        let dir = std::env::temp_dir().join(format!(
            "dilla-voice-prefs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let prefs = Prefs::instance(&dir);
        (dir, prefs)
    }

    const ALICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn absent_keys_read_as_the_web_defaults() {
        let (dir, prefs) = temp();
        let v = VoiceValues::read(&prefs);
        assert_eq!(v, VoiceValues::default());
        assert_eq!((v.input_volume, v.output_volume), (100, 100));
        assert!(v.sensitivity_auto && v.echo && v.agc);
        assert_eq!((v.sensitivity_db, v.ptt_release_ms), (-50, 200));
        assert_eq!(v.mode, InputMode::Vad);
        assert_eq!(v.noise, NoisePreference::Lightweight);
        assert_eq!(v.ptt_chord, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn app_sounds_volume_defaults_to_100_and_is_not_synced() {
        let (dir, prefs) = temp();
        assert_eq!(VoiceValues::read(&prefs).app_sounds_volume, 100);
        assert!(!crate::features::sync::is_synced(APP_SOUNDS_VOLUME));
        let v = VoiceValues::apply(&prefs, &Setting::AppSoundsVolume(40)).unwrap();
        assert_eq!(v.app_sounds_volume, 40);
        assert_eq!(
            VoiceValues::apply(&prefs, &Setting::AppSoundsVolume(101)),
            Err(VoiceError::Invalid)
        );
        prefs.set(APP_SOUNDS_VOLUME, &150u32).unwrap();
        assert_eq!(VoiceValues::read(&prefs).app_sounds_volume, 100);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_value_the_key_does_not_admit_reads_as_its_default() {
        let (dir, prefs) = temp();
        prefs.set(INPUT_VOLUME, &201u32).unwrap();
        prefs.set(SENSITIVITY, &5i32).unwrap();
        prefs.set(PTT_RELEASE, &150u32).unwrap();
        prefs.set(PTT_CHORD, &"KeyA").unwrap();
        prefs.set(MODE, &"loud").unwrap();
        prefs
            .set(
                VOLUMES,
                &Volumes::from([(ALICE.into(), 210), ("x".into(), 50)]),
            )
            .unwrap();
        let v = VoiceValues::read(&prefs);
        assert_eq!(v, VoiceValues::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_setting_persists_and_comes_back() {
        // sensitivity.spec.ts: the threshold and the levels persist (the web's across a reload, here across a restart).
        let (dir, prefs) = temp();
        for s in [
            Setting::SensitivityAuto(false),
            Setting::Sensitivity(-100),
            Setting::InputVolume(150),
            Setting::OutputVolume(0),
            Setting::Mode(InputMode::Ptt),
            Setting::PttChord(Some("Insert".into())),
            Setting::PttRelease(400),
            Setting::Noise(NoisePreference::Automatic),
            Setting::Echo(false),
            Setting::Agc(false),
            Setting::Input(Some("alsa:front".into())),
            Setting::Output(Some("alsa:hdmi".into())),
            Setting::UserVolume {
                user: ALICE.into(),
                percent: 50,
            },
        ] {
            VoiceValues::apply(&prefs, &s).unwrap();
        }
        let reopened = Prefs::instance(&dir);
        let v = VoiceValues::read(&reopened);
        assert!(!v.sensitivity_auto && !v.echo && !v.agc);
        assert_eq!(
            (v.sensitivity_db, v.input_volume, v.output_volume),
            (-100, 150, 0)
        );
        assert_eq!(v.mode, InputMode::Ptt);
        assert_eq!(v.ptt_chord.as_deref(), Some("insert"));
        assert_eq!(v.ptt_release_ms, 400);
        assert_eq!(v.noise, NoisePreference::Automatic);
        assert_eq!(v.input.as_deref(), Some("alsa:front"));
        assert_eq!(v.output.as_deref(), Some("alsa:hdmi"));
        assert_eq!(v.volumes.get(ALICE), Some(&50));
        // Choosing the system default forgets the device; 100 % forgets the person.
        let v = VoiceValues::apply(&reopened, &Setting::Input(None)).unwrap();
        assert_eq!(v.input, None);
        let v = VoiceValues::apply(
            &reopened,
            &Setting::UserVolume {
                user: ALICE.into(),
                percent: 100,
            },
        )
        .unwrap();
        assert!(v.volumes.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_setter_refuses_what_the_key_does_not_admit_and_writes_nothing() {
        let (dir, prefs) = temp();
        for s in [
            Setting::InputVolume(201),
            Setting::Sensitivity(1),
            Setting::Sensitivity(-101),
            Setting::PttRelease(30),
            Setting::PttRelease(1020),
            Setting::PttChord(Some("KeyA".into())),
            Setting::Input(Some(String::new())),
            Setting::Output(Some("bad\nid".into())),
            Setting::UserVolume {
                user: ALICE.into(),
                percent: 210,
            },
            Setting::UserVolume {
                user: "nope".into(),
                percent: 50,
            },
        ] {
            assert_eq!(
                VoiceValues::apply(&prefs, &s),
                Err(VoiceError::Invalid),
                "{s:?}"
            );
        }
        assert_eq!(VoiceValues::read(&prefs), VoiceValues::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writing_one_key_keeps_every_other_key_of_the_file() {
        let (dir, prefs) = temp();
        prefs.set("layout.sidebarWidth", &280u32).unwrap();
        VoiceValues::apply(&prefs, &Setting::Echo(false)).unwrap();
        assert_eq!(prefs.get::<u32>("layout.sidebarWidth"), Some(280));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_voice_key_names_a_secret() {
        for key in [
            INPUT,
            OUTPUT,
            MODE,
            PTT_CHORD,
            NOISE,
            NOISE_LAST,
            INPUT_VOLUME,
            OUTPUT_VOLUME,
            APP_SOUNDS_VOLUME,
            SENSITIVITY_AUTO,
            SENSITIVITY,
            PTT_RELEASE,
            ECHO,
            AGC,
            VOLUMES,
            STREAM_VOLUMES,
        ] {
            assert!(!crate::prefs::names_a_secret(key), "{key}");
            assert!(key.starts_with("voice."));
        }
    }

    #[test]
    fn the_per_person_volumes_are_bounded() {
        let (dir, prefs) = temp();
        let many: Volumes = (0..MAX_VOLUMES + 100)
            .map(|i| (format!("{i:032x}"), 50))
            .collect();
        prefs.set(VOLUMES, &many).unwrap();
        let v = VoiceValues::read(&prefs);
        assert_eq!(v.volumes.len(), MAX_VOLUMES);
        // A new person past the bound is refused; one already kept can still change.
        let new = format!("{:032x}", MAX_VOLUMES + 500);
        assert_eq!(
            v.with(&Setting::UserVolume {
                user: new,
                percent: 60
            }),
            Err(VoiceError::Invalid)
        );
        let kept = v.volumes.keys().next().unwrap().clone();
        assert!(
            v.with(&Setting::UserVolume {
                user: kept,
                percent: 60
            })
            .is_ok()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// D5 and Jonas 2026-11-30: mute and deafen keep their keys in the device's `keys.mute` and `keys.deafen` (the default
    /// is never written), push to talk in the instance's `voice.pttChord`; a stored chord that types text or names no key
    /// reads as the default.
    #[test]
    fn the_voice_keys_persist_and_reset() {
        let (dir, instance) = temp();
        let device = Prefs::app(&dir);
        let read = || VoiceKeys::read(Some(&device), Some(&instance));
        assert_eq!(read(), VoiceKeys::default());
        assert_eq!(VoiceKeys::read(None, None), VoiceKeys::default());
        assert_eq!(VoiceKeys::default().mute, "ctrl-shift-m");
        assert_eq!(VoiceKeys::default().deafen, "ctrl-shift-d");
        VoiceKeys::apply(&device, VoiceAction::Mute, Some("ctrl-alt-f9")).unwrap();
        VoiceKeys::apply(&device, VoiceAction::Deafen, Some("shift-ctrl-F10")).unwrap();
        VoiceKeys::apply(&instance, VoiceAction::PushToTalk, Some("ctrl-space")).unwrap();
        let k = VoiceKeys::read(Some(&Prefs::app(&dir)), Some(&Prefs::instance(&dir)));
        assert_eq!(
            (k.mute.as_str(), k.deafen.as_str(), k.ptt.as_deref()),
            ("ctrl-alt-f9", "ctrl-shift-f10", Some("ctrl-space"))
        );
        // Mute and deafen are the device's file's, push to talk the instance's.
        assert_eq!(instance.get::<String>(MUTE_CHORD), None);
        assert_eq!(device.get::<String>(PTT_CHORD), None);
        // A key that types text is refused and nothing is written.
        assert_eq!(
            VoiceKeys::apply(&device, VoiceAction::Mute, Some("m")),
            Err(VoiceError::Invalid)
        );
        assert_eq!(read().mute, "ctrl-alt-f9");
        // Reset: the default comes back and its key leaves the file.
        VoiceKeys::apply(&device, VoiceAction::Mute, None).unwrap();
        assert_eq!(read().mute, VoiceKeys::DEFAULT_MUTE);
        assert_eq!(device.get::<String>(MUTE_CHORD), None);
        VoiceKeys::apply(&instance, VoiceAction::PushToTalk, None).unwrap();
        assert_eq!(read().ptt, None);
        // A hand-edited file: a text key reads as the default.
        device.set(DEAFEN_CHORD, &"d").unwrap();
        assert_eq!(read().deafen, VoiceKeys::DEFAULT_DEAFEN);
        for key in [MUTE_CHORD, DEAFEN_CHORD] {
            assert!(!crate::prefs::names_a_secret(key), "{key}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An instance's keys from the build before keys were per device move to the device once, when it has none; a second
    /// instance's never replace them.
    #[test]
    fn an_instance_key_is_adopted_once() {
        let (dir, a) = temp();
        let (dir_b, b) = temp();
        let device = Prefs::app(&dir);
        a.set(MUTE_CHORD, &"ctrl-alt-f9").unwrap();
        b.set(MUTE_CHORD, &"ctrl-alt-f8").unwrap();
        b.set(DEAFEN_CHORD, &"shift-f10").unwrap();
        assert_eq!(VoiceKeys::adopt(&device, &a), Ok(true));
        assert_eq!(VoiceKeys::adopt(&device, &a), Ok(false), "once");
        assert_eq!(a.get::<String>(MUTE_CHORD), None);
        // B's mute does not replace A's; its deafen fills the device's empty one.
        assert_eq!(VoiceKeys::adopt(&device, &b), Ok(true));
        let k = VoiceKeys::read(Some(&device), None);
        assert_eq!(
            (k.mute.as_str(), k.deafen.as_str()),
            ("ctrl-alt-f9", "shift-f10")
        );
        assert_eq!(VoiceKeys::adopt(&device, &b), Ok(false));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    /// Jonas 2026-11-30, "Refuse all printable": a key an earlier build of this batch took (`-`, `§`) no longer binds.
    /// Mute and deafen fall back to their defaults and push to talk has no key, so nothing toggles or opens the
    /// microphone while the person types; `dropped` names the stored key, so Settings -> Keyboard can say why, until it
    /// is changed or reset.
    #[test]
    fn a_stored_printable_key_is_dropped_with_its_reason() {
        let (dir, instance) = temp();
        let device = Prefs::app(&dir);
        device.set(MUTE_CHORD, &"-").unwrap();
        device.set(DEAFEN_CHORD, &"§").unwrap();
        instance.set(PTT_CHORD, &"`").unwrap();
        let k = VoiceKeys::read(Some(&device), Some(&instance));
        assert_eq!(k, VoiceKeys::default());
        assert_eq!(VoiceValues::read(&instance).ptt_chord, None);
        assert_eq!(
            VoiceKeys::dropped(&device, VoiceAction::Mute).as_deref(),
            Some("-")
        );
        assert_eq!(
            VoiceKeys::dropped(&device, VoiceAction::Deafen).as_deref(),
            Some("§")
        );
        assert_eq!(
            VoiceKeys::dropped(&instance, VoiceAction::PushToTalk).as_deref(),
            Some("`")
        );
        // A key that binds, or none, is not dropped; Reset clears the reason with the key.
        VoiceKeys::apply(&device, VoiceAction::Mute, Some("ctrl--")).unwrap();
        assert_eq!(VoiceKeys::dropped(&device, VoiceAction::Mute), None);
        VoiceKeys::apply(&device, VoiceAction::Deafen, None).unwrap();
        assert_eq!(VoiceKeys::dropped(&device, VoiceAction::Deafen), None);
        VoiceValues::apply(&instance, &Setting::PttChord(None)).unwrap();
        assert_eq!(VoiceKeys::dropped(&instance, VoiceAction::PushToTalk), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_legacy_noise_value_on_reads_as_lightweight() {
        assert_eq!(
            NoisePreference::parse("on"),
            Some(NoisePreference::Lightweight)
        );
        assert_eq!(NoisePreference::parse("loud"), None);
    }

    #[test]
    fn the_toggle_goes_off_and_back_to_the_last_mode() {
        let v = VoiceValues {
            noise: NoisePreference::Automatic,
            ..VoiceValues::default()
        };
        let off = v.with(&Setting::Noise(NoisePreference::Off)).unwrap();
        assert_eq!(off.noise_last, NoisePreference::Automatic);
        assert_eq!(off.noise_toggled(), NoisePreference::Automatic);
        let light = VoiceValues::default();
        assert_eq!(light.noise_toggled(), NoisePreference::Off);
    }

    #[test]
    fn the_toggle_defaults_to_lightweight() {
        let v = VoiceValues {
            noise: NoisePreference::Off,
            ..VoiceValues::default()
        };
        assert_eq!(v.noise_toggled(), NoisePreference::Lightweight);
    }

    #[test]
    fn the_last_mode_survives_a_reopen() {
        let (dir, prefs) = temp();
        VoiceValues::apply(&prefs, &Setting::Noise(NoisePreference::Automatic)).unwrap();
        VoiceValues::apply(&prefs, &Setting::Noise(NoisePreference::Off)).unwrap();
        let reopened = Prefs::instance(&dir);
        let v = VoiceValues::read(&reopened);
        assert_eq!(v.noise, NoisePreference::Off);
        assert_eq!(v.noise_last, NoisePreference::Automatic);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stored_off_last_mode_reads_as_lightweight() {
        let (dir, prefs) = temp();
        prefs.set(NOISE_LAST, &"off").unwrap();
        assert_eq!(
            VoiceValues::read(&prefs).noise_last,
            NoisePreference::Lightweight
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
