//! Area **voice settings** (Task 19): devices, sensitivity, noise mode, push-to-talk key, per-user volume.
//!
//! Ports: packages/web/src/call/{devices,keys,ptt,speaking,volume,voice-prefs}.ts and
//! packages/media/src/audio/sensitivity.ts. The pure rules live in the submodules ([`ptt`], [`speaking`], [`volume`],
//! [`values`]; the sensitivity gate is `dilla_media::gate`, the one the call and the microphone test run); this file is the handle the UI and the call use: it reads and writes the device's `voice.*`
//! preferences and publishes them, the devices the host lists, the microphone test and the audio notices into
//! [`AppState::voice_prefs`](crate::state::AppState).
//!
//! The device audio itself (listing, the microphone test, the sounds) is dilla-media's and runs in the desktop crate;
//! it reports here through [`VoicePrefs::set_devices`], [`VoicePrefs::set_test`] and [`VoicePrefs::note`].

use std::sync::Arc;

use crate::client::{Client, Inner};
use crate::state::voice_prefs::{AudioDevice, AudioDevices, AudioNotice, MicTestState};

pub mod ptt;
pub mod speaking;
pub mod values;
pub mod volume;

pub use values::{
    InputMode, NoisePreference, Setting, VoiceAction, VoiceError, VoiceKeys, VoiceValues,
};

/// Whether a call holds this device's microphone, so Let's check cannot start. Task 17's `AppState::voice` has no call
/// phase yet, so this answers false until it adds one (the one place to change then).
pub fn in_call(_state: &crate::state::AppState) -> bool {
    false
}

/// The voice settings area's handle for voice prefs: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct VoicePrefs {
    inner: Arc<Inner>,
}

impl VoicePrefs {
    /// The stored values now (read from the preferences file's cache).
    pub fn values(&self) -> VoiceValues {
        VoiceValues::read(self.inner.prefs())
    }

    /// Reads the stored values and publishes them: the Voice section calls it when it opens.
    pub fn load(&self) -> VoiceValues {
        let values = self.values();
        self.publish_values(values.clone());
        values
    }

    /// Writes one setting (checked) and publishes the values after it. The push-to-talk key is recorded for the account
    /// (it syncs); every other voice setting stays on this device.
    pub fn set(&self, setting: Setting) -> Result<VoiceValues, VoiceError> {
        if !matches!(setting, Setting::PttChord(_)) {
            let values = write(&self.inner, &setting)?;
            // A choice answers the notice about the device it replaces: it does not come back when the section reopens.
            for notice in answered_by(&setting) {
                self.dismiss(*notice);
            }
            return Ok(values);
        }
        let mut values = None;
        crate::features::sync::write_recorded(&self.inner, values::PTT_CHORD, || {
            values = Some(write(&self.inner, &setting)?);
            Ok::<(), VoiceError>(())
        })?;
        Ok(values.unwrap_or_else(|| self.values()))
    }

    fn publish_values(&self, values: VoiceValues) {
        self.inner.publish(move |s| s.voice_prefs.values = values);
    }

    /// The devices the host lists now. A saved microphone or speaker chosen under another sound host than the one now
    /// listing (an id of the old raw-ALSA list, once the sound server lists) is reset to System default, persisted, with
    /// one notice (returned, so the caller showing its own notices adds it). A stopgap list, an empty list and a device of the same host that is merely unplugged reset nothing.
    pub fn set_devices(&self, devices: AudioDevices) -> Vec<AudioNotice> {
        let reset = (!devices.fallback).then(|| self.judged(&devices, foreign));
        self.inner.publish(move |s| s.voice_prefs.devices = devices);
        self.reset(reset)
    }

    /// The start-up check: only the migration. A saved raw-ALSA id resets when the sound server lists (a non-empty,
    /// non-stopgap list holding `pulseaudio:` ids). Nothing else is judged: at login the server may not be up yet, and an
    /// ALSA list then says nothing about a saved `pulseaudio:` choice. The Voice section's monitor judges the rest.
    pub fn migrate_devices(&self, devices: &AudioDevices) -> Vec<AudioNotice> {
        let reset = (!devices.fallback).then(|| self.judged(devices, old_alsa));
        self.reset(reset)
    }

    fn judged(
        &self,
        devices: &AudioDevices,
        rule: fn(&str, &[AudioDevice]) -> bool,
    ) -> (bool, bool) {
        let values = self.values();
        (
            values
                .input
                .as_deref()
                .is_some_and(|saved| rule(saved, &devices.inputs)),
            values
                .output
                .as_deref()
                .is_some_and(|saved| rule(saved, &devices.outputs)),
        )
    }

    fn reset(&self, reset: Option<(bool, bool)>) -> Vec<AudioNotice> {
        let mut raised = Vec::new();
        let Some((input, output)) = reset else {
            return raised;
        };
        for (wanted, setting, notice) in [
            (input, Setting::Input(None), AudioNotice::InputReset),
            (output, Setting::Output(None), AudioNotice::OutputReset),
        ] {
            if !wanted {
                continue;
            }
            match write(&self.inner, &setting) {
                Ok(_) => raised.push(notice),
                // No id or name in the line; the next list change tries again.
                Err(_) => {
                    log::warn!("dilla: a saved sound device could not be reset to System default")
                }
            }
        }
        for notice in &raised {
            self.note(*notice);
        }
        raised
    }

    /// The microphone test's state.
    pub fn set_test(&self, test: MicTestState) {
        self.inner.publish(move |s| s.voice_prefs.test = test);
    }

    /// Something the audio devices did that the Voice section shows. A notice already showing is not added twice.
    pub fn note(&self, notice: AudioNotice) {
        self.inner.publish(move |s| {
            if !s.voice_prefs.notices.contains(&notice) {
                s.voice_prefs.notices.push(notice);
            }
        });
    }

    /// The person has read a notice.
    pub fn dismiss(&self, notice: AudioNotice) {
        self.inner
            .publish(move |s| s.voice_prefs.notices.retain(|n| *n != notice));
    }
}

/// The notices a choice of device answers (a reset one, a lost speaker).
pub(crate) fn answered_by(setting: &Setting) -> &'static [AudioNotice] {
    match setting {
        Setting::Input(_) => &[AudioNotice::InputReset],
        Setting::Output(_) => &[AudioNotice::OutputReset, AudioNotice::SpeakerLost],
        _ => &[],
    }
}

/// The migration's rule: `saved` is a raw-ALSA id and the sound server lists (`pulseaudio:` ids).
fn old_alsa(saved: &str, listed: &[AudioDevice]) -> bool {
    values::host_tag(saved) == Some("alsa")
        && listed
            .iter()
            .any(|d| values::host_tag(&d.id) == Some("pulseaudio"))
}

/// Whether `saved` was chosen under a sound host that `listed` does not use: `listed` is not empty (a headless machine,
/// or a server that is restarting, lists nothing and judges nothing) and none of its ids shares `saved`'s host.
fn foreign(saved: &str, listed: &[AudioDevice]) -> bool {
    let tag = values::host_tag(saved);
    !listed.is_empty() && !listed.iter().any(|d| values::host_tag(&d.id) == tag)
}

/// Writes one setting (checked) and publishes the values after it: [`VoicePrefs::set`]'s path, and the path a synced
/// push-to-talk key takes ([`crate::features::sync`]), which records nothing.
pub(crate) fn write(inner: &Arc<Inner>, setting: &Setting) -> Result<VoiceValues, VoiceError> {
    let values = VoiceValues::apply(inner.prefs(), setting)?;
    let published = values.clone();
    inner.publish(move |s| s.voice_prefs.values = published);
    Ok(values)
}

impl Client {
    /// The [`VoicePrefs`] handle.
    pub fn voice_prefs(&self) -> VoicePrefs {
        VoicePrefs {
            inner: self.inner().clone(),
        }
    }
}
