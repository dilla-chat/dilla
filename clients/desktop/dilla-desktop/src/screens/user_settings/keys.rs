//! The user settings area's key bindings (Task 16): `crate::keys::bind_all` calls [`bind`] once per app.
//!
//! Settings -> Keyboard lists the app's shortcuts. [`SHORTCUTS`] is the one list: the Keyboard section draws exactly these
//! rows ([`super::keyboard`]), in this order; `tests/user_settings.rs`'s `keyboard_table_follows_the_registered_bindings`
//! holds each row to the keymap's registrations, and each chord to a keystroke GPUI parses. The rows are
//! `packages/web/src/screens/settings/Keyboard.tsx`'s seven (the prototype's five, then the second search chord and the
//! open DM's call).
//!
//! Each shortcut is acted on by the area that owns the action (search 23, the voice controls and the call 8 and 17, the
//! conversation's jump 9, Esc by the dialogs of Task 6); that area registers the binding in its own `keys.rs`. This area owns
//! the list and registers no key of its own: [`bind`] is empty on purpose.
//!
//! Mute and deafen may be rebound (desktop polish 1, D5): their rows carry their [`VoiceAction`], their `chord` and
//! `keystroke` are the defaults, and the section prints the key bound now (`crate::screens::voice::keys::bound`). Push to
//! talk, the third rebindable action, has no default key and no binding (the window root's listener reads it), so it is
//! not in this list: the section draws its row after Deafen.

use gpui::App;

pub use crate::screens::voice::keys::VoiceAction;

/// One row of Settings -> Keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// The `strings.rs` key of the action's name.
    pub action: &'static str,
    /// The `strings.rs` key of the chord as the web prints it: `⌘` and `⌥` become Ctrl and Alt off macOS.
    pub chord: &'static str,
    /// The same chord as a GPUI keystroke (the Ctrl form). For a `⌘` chord the owning area binds Cmd too, so it works as
    /// printed on macOS; a chord printed with Ctrl (Ctrl+End, Ctrl+/) is Ctrl there as well, as on the web.
    pub keystroke: &'static str,
    /// The voice action whose key the person may change; `None`: a fixed shortcut.
    pub voice: Option<VoiceAction>,
}

/// The shortcuts, in the order Settings -> Keyboard lists them.
pub const SHORTCUTS: [Shortcut; 8] = [
    Shortcut {
        action: "signalSettings.keyboard.search",
        chord: "signalSettings.keyboard.searchKeys",
        keystroke: "ctrl-k",
        voice: None,
    },
    Shortcut {
        action: "signalSettings.keyboard.mute",
        chord: "signalSettings.keyboard.muteKeys",
        keystroke: "ctrl-shift-m",
        voice: Some(VoiceAction::Mute),
    },
    Shortcut {
        action: "signalSettings.keyboard.deafen",
        chord: "signalSettings.keyboard.deafenKeys",
        keystroke: "ctrl-shift-d",
        voice: Some(VoiceAction::Deafen),
    },
    Shortcut {
        action: "signalSettings.keyboard.close",
        chord: "signalSettings.keyboard.closeKeys",
        keystroke: "escape",
        voice: None,
    },
    Shortcut {
        action: "signalSettings.keyboard.jump",
        chord: "signalSettings.keyboard.jumpKeys",
        keystroke: "ctrl-end",
        voice: None,
    },
    Shortcut {
        action: "signalSettings.keyboard.searchSlash",
        chord: "signalSettings.keyboard.searchSlashKeys",
        keystroke: "ctrl-/",
        voice: None,
    },
    Shortcut {
        action: "keyboard.dmCallAction",
        chord: "signalSettings.keyboard.dmCallKeys",
        keystroke: "ctrl-shift-enter",
        voice: None,
    },
    Shortcut {
        action: "keyboard.jumpUnreadAction",
        chord: "keyboard.jumpUnread",
        keystroke: "shift-pageup",
        voice: None,
    },
];

/// Registers this area's bindings: none (see the module's note).
pub fn bind(_cx: &mut App) {}
