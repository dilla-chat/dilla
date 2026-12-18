//! The devices facet of a fixture: the viewer's device list (Settings -> Devices, Task 16).
//!
//! The web shooter's viewer signed up on one device and signs in on a fresh one (see `diagnostics.rs`), so the account
//! lists two live devices: this one (the shooter's, first in the list) and the sign-up device. Their ids are derived
//! from the viewer's, as the fixture's other ids are. This one is the shooter's browser, "Chrome on <os>" with no
//! platform tag, as the web names it from the user agent.
//!
//! The docs' native fixtures ([`DESKTOP_ONLY`]) draw what the native app shows instead: no shooter's browser, so this
//! device names itself ("Dilla on <os>") and a profile card carries no `WEB` tag, and the sign-up device has a name.

use crate::screens::user_settings::devices::suggested_name_on;
use dilla_client::state::AppState;
use dilla_client::state::DeviceId;
use dilla_client::state::profile::DeviceEntry;
use dilla_client::state::voice_prefs::{AudioDevice, AudioDevices};
use dilla_client::testing::spec::{WorldSpec, derive_id};

/// The docs' native fixtures, drawn as the native app is with no web reference behind them (and the profile card with a
/// picture, a native reference too).
pub const DESKTOP_ONLY: [&str; 4] = [
    "user-settings/devices-named",
    "user-settings/devices-sign-out-named",
    "members/profile-card-native",
    "members/profile-card-picture",
];

/// The fixture whose Voice section lists the machine's microphones and speakers, as a sound server names them.
const AUDIO_DEVICES: &str = "voice-settings/input-open";

/// The microphones and speakers a Voice section lists in the fixture that has any (the others list none: a shot has no
/// sound card). The ids are a sound server's; the names are its descriptions.
pub(super) fn apply_audio(name: &str, state: &mut AppState) {
    if name != AUDIO_DEVICES {
        return;
    }
    let device = |id: &str, name: &str| AudioDevice {
        id: id.to_owned(),
        name: name.to_owned(),
    };
    state.voice_prefs.devices = AudioDevices {
        inputs: vec![
            device("pulseaudio:a", "USB Headset Pro"),
            device("pulseaudio:b", "Webcam Digital Stereo (IEC958)"),
        ],
        outputs: vec![device("pulseaudio:s", "Built-in Audio Analog Stereo")],
        fallback: false,
    };
}

/// Maps the facet into `state`.
pub(super) fn apply(name: &str, _world: &WorldSpec, viewer: &str, state: &mut AppState) {
    let this = DeviceId(derive_id("device", &format!("{viewer}/this")));
    let signup = DeviceId(derive_id("device", &format!("{viewer}/signup")));
    let native = DESKTOP_ONLY.contains(&name);
    let entry = |id: DeviceId, own: bool, label: Option<&str>| DeviceEntry {
        id,
        tier: 1,
        signer_tier: 1,
        last_seen: 0,
        revoked_at: None,
        label: label.map(str::to_owned),
        listed: true,
        own,
    };
    let other = native.then_some("Ada's laptop");
    // The goldens are made on Linux and compared on every OS, so the own device's name is pinned to Linux here rather
    // than read from the host (`suggested_name`); the app itself still names itself from the host.
    let browser = if native { None } else { Some("Chrome") };
    let own_name = suggested_name_on(browser, "linux");
    state.profile.devices = vec![
        entry(this, true, Some(&own_name)),
        entry(signup, false, other),
    ];
    state.profile.devices_loaded = true;
    if native {
        return;
    }
    // The reference's own device is the shooter's Chromium (shoot.mjs), which names itself from its user agent.
    state.profile.fixture_browser = Some("Chrome".to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixture_s_device_label_does_not_depend_on_the_host_os() {
        // The goldens are made on Linux and compared on every OS: the fixture's own device carries a label pinned to Linux.
        for name in [
            "user-settings/devices-sign-out",
            "user-settings/devices-sign-out-b",
            "user-settings/devices-sign-out-named",
        ] {
            let mut state = dilla_client::state::AppState::default();
            let world = dilla_client::testing::spec::WorldSpec::default();
            crate::fixture::devices::apply(name, &world, "ada", &mut state);
            let own = state.profile.devices.iter().find(|d| d.own).unwrap();
            let label = own.label.clone().expect("pinned label");
            assert!(label.ends_with(" on Linux"), "{name}: {label}");
            let browser = label.split(" on ").next().unwrap();
            assert_eq!(label, suggested_name_on(Some(browser), "linux"));
        }
    }
}
