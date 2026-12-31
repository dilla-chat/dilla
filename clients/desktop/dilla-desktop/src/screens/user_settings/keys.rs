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
//! The redesign (plan 2026-12-17 Task 11) lists the voice rows first, then the fixed ones, and names the search rows by what
//! they do ("Open search", "Open search (alternate key)") and adds "Open settings": their `label` is the name the section
//! draws, while `action` stays the key the refusal text and the binding tests know the shortcut by.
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
    /// The `strings.rs` key of the action's name (what a refused chord says it is "Already used for").
    pub action: &'static str,
    /// The `strings.rs` key of the name the section draws for the row.
    pub label: &'static str,
    /// The `strings.rs` key of the chord as the web prints it: `⌘` and `⌥` become Ctrl and Alt off macOS.
    pub chord: &'static str,
    /// The same chord as a GPUI keystroke (the Ctrl form). For a `⌘` chord the owning area binds Cmd too, so it works as
    /// printed on macOS; a chord printed with Ctrl (Ctrl+End, Ctrl+/) is Ctrl there as well, as on the web.
    pub keystroke: &'static str,
    /// The voice action whose key the person may change; `None`: a fixed shortcut.
    pub voice: Option<VoiceAction>,
    /// Newer than the choice of the voice keys: someone who has its chord for one of them keeps it, and the shortcut
    /// stands back ([`crate::screens::shell::keys::stands_back`] is its binding's).
    pub stands_back: bool,
}

/// A fixed shortcut: its name is its label.
const fn fixed(action: &'static str, chord: &'static str, keystroke: &'static str) -> Shortcut {
    Shortcut {
        action,
        label: action,
        chord,
        keystroke,
        voice: None,
        stands_back: false,
    }
}

/// The shortcuts, in the order Settings -> Keyboard lists them: the voice keys, then the fixed ones.
pub const SHORTCUTS: [Shortcut; 12] = [
    Shortcut {
        action: "signalSettings.keyboard.mute",
        label: "signalSettings.keyboard.mute",
        chord: "signalSettings.keyboard.muteKeys",
        keystroke: "ctrl-shift-m",
        voice: Some(VoiceAction::Mute),
        stands_back: false,
    },
    Shortcut {
        action: "signalSettings.keyboard.deafen",
        label: "signalSettings.keyboard.deafen",
        chord: "signalSettings.keyboard.deafenKeys",
        keystroke: "ctrl-shift-d",
        voice: Some(VoiceAction::Deafen),
        stands_back: false,
    },
    Shortcut {
        action: "signalSettings.keyboard.search",
        label: "settingsRedesign.keyboard.openSearch",
        chord: "signalSettings.keyboard.searchKeys",
        keystroke: "ctrl-k",
        voice: None,
        stands_back: false,
    },
    Shortcut {
        action: "signalSettings.keyboard.searchSlash",
        label: "settingsRedesign.keyboard.openSearchAlt",
        chord: "signalSettings.keyboard.searchSlashKeys",
        keystroke: "ctrl-/",
        voice: None,
        stands_back: false,
    },
    // One chord per system too (`search::keys::channel_bindings`).
    fixed(
        "keyboard.searchChannelAction",
        "keyboard.searchChannel",
        "ctrl-f",
    ),
    // The shell binds Cmd+, on macOS and Ctrl+, elsewhere (`shell::keys::settings_bindings`); the table prints the platform's.
    fixed(
        "settingsRedesign.keyboard.openSettings",
        "settingsRedesign.keyboard.openSettingsKeys",
        "ctrl-,",
    ),
    fixed(
        "signalSettings.keyboard.close",
        "signalSettings.keyboard.closeKeys",
        "escape",
    ),
    fixed(
        "signalSettings.keyboard.jump",
        "signalSettings.keyboard.jumpKeys",
        "ctrl-end",
    ),
    fixed(
        "keyboard.dmCallAction",
        "signalSettings.keyboard.dmCallKeys",
        "ctrl-shift-enter",
    ),
    Shortcut {
        stands_back: true,
        ..fixed(
            "signalSettings.keyboard.members",
            "signalSettings.keyboard.membersKeys",
            crate::screens::shell::keys::MEMBERS_CHORD,
        )
    },
    Shortcut {
        stands_back: true,
        ..fixed(
            "signalSettings.keyboard.threads",
            "signalSettings.keyboard.threadsKeys",
            crate::screens::shell::keys::THREADS_CHORD,
        )
    },
    fixed(
        "keyboard.jumpUnreadAction",
        "keyboard.jumpUnread",
        "shift-pageup",
    ),
];

/// Registers this area's bindings: none (see the module's note).
pub fn bind(_cx: &mut App) {}
