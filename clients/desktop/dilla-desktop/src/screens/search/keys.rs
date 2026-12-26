//! The search area's key bindings (Task 23): `crate::keys::bind_all` calls [`bind`] once per app.
//!
//! Ctrl+K and Cmd+K open the palette, and so does Ctrl+/ (the web's alternate shortcut, Settings → Keyboard
//! `keyboard.searchAll` and `keyboard.searchAlt`). Ctrl+F (Cmd+F on macOS, and only Cmd+F there: Ctrl+F moves the caret in
//! a macOS text field) opens it for a search of the open channel. An open palette ignores a second request. The web also refuses the key
//! under another overlay (a dialog, the settings frame); the shell knows its overlays, so that guard is the shell's to add
//! (Task 28). The arrows, Enter and Escape inside the palette are handled where the palette is drawn (`super`), because
//! they act on the textbox that keeps the focus.

use gpui::{App, KeyBinding, actions};

actions!(dilla_search, [OpenSearch, OpenChannelSearch]);

/// Registers this area's bindings: keys only, so binding again (`crate::keys::rebind_all`) adds no second handler.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenSearch, None),
        KeyBinding::new("cmd-k", OpenSearch, None),
        KeyBinding::new("ctrl-/", OpenSearch, None),
    ]);
    cx.bind_keys(channel_bindings(cfg!(target_os = "macos")));
}

/// Cmd+F on macOS, Ctrl+F elsewhere. A focused text field binds the same chord to its own search, which a field that has
/// none passes on to this one.
pub fn channel_bindings(mac: bool) -> Vec<KeyBinding> {
    let chord = if mac { "cmd-f" } else { "ctrl-f" };
    vec![KeyBinding::new(chord, OpenChannelSearch, None)]
}

/// Registers the app-wide handlers of [`OpenSearch`] and [`OpenChannelSearch`], once per app (`crate::keys::register_all`).
pub fn register_actions(cx: &mut App) {
    cx.on_action(|_: &OpenSearch, cx| super::request_open(cx));
    cx.on_action(|_: &OpenChannelSearch, cx| super::request_open_channel(cx));
}
