//! The settings facet of a fixture (settings redesign Task 22b, `docs/design/settings-redesign/shots/states.png`): a
//! settings screen caught mid-way, GPUI-only ([`SettingsStateSpec`]).
//!
//! - `loading: ["devices"]`: the device list has not been read yet, and its read never answers, so You › Devices & sync
//!   draws its loading card (the sheet's "Loading" cell).
//! - `refuseVoiceWrites`: the Voice & audio section refuses every write (its `refuse_writes` seam), so the change a step
//!   makes snaps back with "Couldn't save that." and Try again (the sheet's "A change that did not save" cell).
//!
//! The in-call bar needs nothing here: a world whose call holds the viewer draws it (`world.calls`).

use dilla_client::state::AppState;
use dilla_client::testing::spec::{ScreenFixture, SettingsRead, SettingsStateSpec};

/// Whether `settings` holds `read` open.
fn holds(settings: Option<&SettingsStateSpec>, read: SettingsRead) -> bool {
    settings.is_some_and(|s| s.loading.contains(&read))
}

/// Maps the facet into `state`: a read held open leaves what it reads unknown. The app always knows its own device, so
/// while the list loads this device's id stays (its row and Sign out are drawn above the loading card).
pub(super) fn apply(fixture: &ScreenFixture, state: &mut AppState) {
    if holds(fixture.settings.as_ref(), SettingsRead::Devices) {
        if let Some(own) = state.profile.devices.iter().find(|d| d.own) {
            state.account.device_id = Some(own.id);
        }
        state.profile.devices.clear();
        state.profile.devices_loaded = false;
    }
}

/// Puts window `window`'s settings in the state `settings` names, before the settings open: the reads it holds wait
/// for an answer that never comes, and the Voice section refuses its writes.
#[cfg(feature = "test-hooks")]
pub fn hold(settings: &SettingsStateSpec, window: gpui::WindowId, cx: &mut gpui::App) {
    if holds(Some(settings), SettingsRead::Devices) {
        let profile = crate::screens::user_settings::section::TestProfile::default();
        profile.hold.set(true);
        crate::screens::user_settings::section::set_test_profile(
            window,
            std::rc::Rc::new(profile),
            cx,
        );
    }
    if settings.refuse_voice_writes {
        crate::screens::voice_settings::section::refuse_writes_in(window, cx);
    }
}
