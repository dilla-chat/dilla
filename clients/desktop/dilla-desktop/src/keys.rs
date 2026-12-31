//! Every key binding of the app, registered once per app by [`bind_all`]: the shared focus keys
//! ([`crate::screens::bind_keys`]), then each area's own (`crate::screens::<area>::keys::bind`, each in its task's files).
//! The list is Task 1's; in Wave 1 only the controller edits it, at merge (clients/desktop/OWNERSHIP.md).
//!
//! An area's `bind` binds keys only. The app-wide action handlers are registered once per app by [`register_all`], so
//! [`rebind_all`] (the voice keys changed, desktop polish 1 Task 13) can bind again without a second handler.

use gpui::App;

use crate::screens;

pub fn bind_all(cx: &mut App) {
    screens::bind_keys(cx);
    dilla_desktop_ui::components::dialog::bind_keys(cx);
    screens::shell::keys::bind(cx);
    screens::messages::keys::bind(cx);
    screens::reactions::keys::bind(cx);
    screens::threads::keys::bind(cx);
    screens::attachments::keys::bind(cx);
    screens::dms::keys::bind(cx);
    screens::members::keys::bind(cx);
    screens::server_settings::keys::bind(cx);
    screens::user_settings::keys::bind(cx);
    screens::read_aloud::bind(cx);
    screens::voice::keys::bind(cx);
    screens::voice::chat::bind(cx);
    screens::ring::keys::bind(cx);
    screens::voice_settings::keys::bind(cx);
    screens::commands::keys::bind(cx);
    screens::bot_admin::keys::bind(cx);
    screens::notify::keys::bind(cx);
    screens::search::keys::bind(cx);
    screens::diagnostics::keys::bind(cx);
    screens::onboarding::keys::bind(cx);
    screens::factor::keys::bind(cx);
    screens::instances::keys::bind(cx);
}

/// The app-wide action handlers of the areas' bindings (and the set-key capture's interceptor), once per app.
pub fn register_all(cx: &mut App) {
    screens::voice::keys::register_actions(cx);
    screens::search::keys::register_actions(cx);
}

/// Binds the keys again after the voice keys changed: the keymap is cleared and every binding it held is added back but
/// the voice area's, which [`screens::voice::keys::bind`] then adds as they are now. Taking the other bindings over
/// (rather than calling [`bind_all`] again) keeps the ones dilla does not make: gpui-component's text field keys and
/// the OS menus' keys. The handlers stay as [`register_all`] registered them.
pub fn rebind_all(cx: &mut App) {
    let kept: Vec<gpui::KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| !screens::voice::keys::is_voice_binding(b))
        .cloned()
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(kept);
    screens::voice::keys::bind(cx);
}
