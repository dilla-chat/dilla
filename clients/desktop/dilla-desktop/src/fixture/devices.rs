//! The devices facet of a fixture: the viewer's device list (Settings -> Devices, Task 16).
//!
//! The web shooter's viewer signed up on one device and signs in on a fresh one (see `diagnostics.rs`), so the account
//! lists two live devices: this one (the shooter's, first in the list) and the sign-up device. Their ids are derived
//! from the viewer's, as the fixture's other ids are. This one is the shooter's browser, "Chrome on <os>" with no
//! platform tag, as the web names it from the user agent.
//!
//! The docs' native fixtures ([`DESKTOP_ONLY`]) draw what the native app shows instead: no shooter's browser, so this
//! device names itself ("Dilla on <os>") and a profile card carries no `WEB` tag, and the sign-up device has a name.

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
    state.profile.devices = vec![entry(this, true, None), entry(signup, false, other)];
    state.profile.devices_loaded = true;
    if native {
        return;
    }
    // The reference's own device is the shooter's Chromium (shoot.mjs), which names itself from its user agent.
    state.profile.fixture_browser = Some("Chrome".to_owned());
}
