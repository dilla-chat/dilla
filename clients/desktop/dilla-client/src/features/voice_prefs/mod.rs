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

/// Whether a call holds this device's microphone, so Let's check cannot start: the call is joining or joined (a rejoin
/// that waits for its earlier leaf to go holds nothing yet).
pub fn in_call(state: &crate::state::AppState) -> bool {
    use crate::calls::CallPhase;
    matches!(state.voice.call.phase, CallPhase::Joining | CallPhase::In)
}

#[cfg(test)]
mod in_call_tests {
    use super::in_call;
    use crate::calls::CallPhase;
    use crate::state::AppState;

    /// states.png, the "In a call" cell: while this device joins or is in a call, the call holds the microphone and the
    /// test is off; out of one, or waiting to rejoin, it is free.
    #[test]
    fn a_call_holds_the_microphone_while_joining_or_in() {
        let mut s = AppState::default();
        assert!(!in_call(&s), "no call");
        for (phase, holds) in [
            (CallPhase::Joining, true),
            (CallPhase::In, true),
            (CallPhase::WaitingForRemove, false),
            (CallPhase::Idle, false),
        ] {
            s.voice.call.phase = phase;
            assert_eq!(in_call(&s), holds, "{phase:?}");
        }
    }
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

    /// The devices the host lists now, published for the Voice section, and judged as [`migrate_devices`] judges them.
    ///
    /// [`migrate_devices`]: Self::migrate_devices
    pub fn set_devices(&self, devices: AudioDevices) -> Vec<AudioNotice> {
        let raised = self.migrate_devices(&devices);
        self.inner.publish(move |s| s.voice_prefs.devices = devices);
        raised
    }

    /// The saved choices against the devices the host lists now, without publishing the list (the start-up check). A
    /// saved microphone or speaker chosen under another sound host than the one now listing (an id of the old raw-ALSA
    /// list, once the sound server lists) is reset to System default, persisted, with one notice (returned, so the
    /// caller showing its own notices adds it). The rule is [`stale`]: a stopgap list, an empty list, a raw-ALSA list
    /// and a device of the same host that is merely unplugged reset nothing.
    pub fn migrate_devices(&self, devices: &AudioDevices) -> Vec<AudioNotice> {
        if devices.fallback {
            return Vec::new();
        }
        let values = self.values();
        let input = values
            .input
            .as_deref()
            .is_some_and(|saved| stale(saved, &devices.inputs));
        let output = values
            .output
            .as_deref()
            .is_some_and(|saved| stale(saved, &devices.outputs));
        self.reset(input, output)
    }

    fn reset(&self, input: bool, output: bool) -> Vec<AudioNotice> {
        let mut raised = Vec::new();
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

/// The notices a choice of device answers (a reset one, a lost or switched device).
pub(crate) fn answered_by(setting: &Setting) -> &'static [AudioNotice] {
    match setting {
        Setting::Input(_) => &[AudioNotice::InputReset, AudioNotice::MicSwitched],
        Setting::Output(_) => &[
            AudioNotice::OutputReset,
            AudioNotice::SpeakerLost,
            AudioNotice::SpeakerSwitched,
        ],
        _ => &[],
    }
}

/// Whether `saved` was chosen under a sound host that `listed` does not use, and `listed` can tell: none of its ids
/// shares `saved`'s host, and it is neither empty (a headless machine, or a server that is restarting, lists nothing)
/// nor raw ALSA's. One way only: on Linux the raw-ALSA list is what the host falls back to while the sound server is
/// not up (at login, or restarting without socket activation, when the list is not always flagged a stopgap), so it
/// says nothing about a saved `pulseaudio:` choice; a saved `alsa:` id against the sound server's list is the
/// migration from the old raw-ALSA picker.
fn stale(saved: &str, listed: &[AudioDevice]) -> bool {
    let tag = values::host_tag(saved);
    let alsa = |d: &AudioDevice| values::host_tag(&d.id) == Some("alsa");
    !listed.is_empty()
        && !listed.iter().all(alsa)
        && !listed.iter().any(|d| values::host_tag(&d.id) == tag)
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
