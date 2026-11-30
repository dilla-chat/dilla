//! The voice area's key bindings (Task 17; packages/web/src/screens/voice/shortcuts.ts; desktop polish 1 Task 13): Ctrl+Shift+M
//! mutes and Ctrl+Shift+D deafens by default, in a call or out of one (out of one the next join starts that way). The
//! person may change both, and push to talk's key, in Settings -> Keyboard (D5); the keys live in the instance's prefs
//! ([`VoiceKeys`]). A Ctrl chord is bound with its Cmd twin too, as the web's `ctrlKey || metaKey` (and the other way
//! round). Push to talk is the window root's key listener (`super::ptt_keys`); the arrows and Escape are the stage's own
//! (`super::stage`).
//!
//! [`bind`] binds the keys only; [`register_actions`] registers the app-wide handlers and the capture's keystroke
//! interceptor, once per app (`crate::install`), so binding again (`crate::keys::rebind_all`) never adds a second handler.
//!
//! A set-key button ([`listen`]) takes every key while it listens, bound chords included: an interceptor sees the key
//! before the keymap does, so pressing Ctrl+K to be refused does not open search. Nothing here logs a key or a chord.

use std::rc::Rc;

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};
use gpui::{
    Action, App, FocusHandle, Global, KeyBinding, KeystrokeEvent, Window, WindowId, actions,
};

pub use dilla_client::features::voice_prefs::{VoiceAction, VoiceKeys};

use crate::screens::user_settings::keys::SHORTCUTS;

actions!(dilla_voice, [ToggleMute, ToggleDeafen]);

/// Why a chord cannot be a voice action's key (D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A letter, a digit, Space, Enter, Tab or Escape, alone or with Shift (`Chord::types_text`), or no key at all.
    TypesText,
    /// Another dilla shortcut has it: the `strings.rs` key of that shortcut's name ("Already used for {action}").
    UsedBy(&'static str),
}

/// The `strings.rs` key of a voice action's name, as Settings -> Keyboard lists it.
pub fn action_name(action: VoiceAction) -> &'static str {
    match action {
        VoiceAction::Mute => "signalSettings.keyboard.mute",
        VoiceAction::Deafen => "signalSettings.keyboard.deafen",
        VoiceAction::PushToTalk => "signalSettings.keyboard.ptt",
    }
}

/// Whether `chord` may be `for_action`'s key with the voice keys `keys`: it must not type text, and no other shortcut
/// (a fixed one of Settings -> Keyboard, or another voice action's key) may use it or its Ctrl/Cmd twin.
pub fn check_chord(chord: &str, keys: &VoiceKeys, for_action: VoiceAction) -> Result<(), Refusal> {
    let chord = Chord::parse(chord).ok_or(Refusal::TypesText)?;
    if chord.types_text() {
        return Err(Refusal::TypesText);
    }
    let taken = |other: &str| Chord::parse(other).is_some_and(|o| chord.same_keys(&o));
    if let Some(fixed) = SHORTCUTS
        .iter()
        .find(|s| s.voice.is_none() && taken(s.keystroke))
    {
        return Err(Refusal::UsedBy(fixed.action));
    }
    VoiceAction::ALL
        .into_iter()
        .filter(|a| *a != for_action)
        .find(|a| keys.get(*a).is_some_and(taken))
        .map_or(Ok(()), |a| Err(Refusal::UsedBy(action_name(a))))
}

/// The voice keys bound now, app-wide: the defaults until a client's prefs say otherwise ([`sync`]).
#[derive(Default)]
struct Bound(VoiceKeys);
impl Global for Bound {}

/// The mute and deafen keys bound now.
pub fn bound(cx: &App) -> VoiceKeys {
    cx.try_global::<Bound>()
        .map(|b| b.0.clone())
        .unwrap_or_default()
}

/// The chords a voice action binds: the chord and its Ctrl/Cmd twin.
fn chords(keystroke: &str) -> Vec<String> {
    let Some(chord) = Chord::parse(keystroke) else {
        return Vec::new();
    };
    std::iter::once(chord.keystroke())
        .chain(chord.twin().map(|t| t.keystroke()))
        .collect()
}

/// Binds the mute and deafen keys bound now ([`bound`]): keys only, the handlers are [`register_actions`]'.
pub fn bind(cx: &mut App) {
    let keys = bound(cx);
    let mut bindings = Vec::new();
    for (keystroke, action) in [
        (&keys.mute, Box::new(ToggleMute) as Box<dyn Action>),
        (&keys.deafen, Box::new(ToggleDeafen)),
    ] {
        for chord in chords(keystroke) {
            if let Ok(b) = KeyBinding::load(&chord, action.boxed_clone(), None, false, None, cx) {
                bindings.push(b);
            }
        }
    }
    cx.bind_keys(bindings);
}

/// Whether `binding` is one [`bind`] made.
pub fn is_voice_binding(binding: &KeyBinding) -> bool {
    let action = binding.action();
    action.partial_eq(&ToggleMute) || action.partial_eq(&ToggleDeafen)
}

#[cfg(test)]
thread_local! {
    /// How many times the mute handler ran (`rebinding_twice_keeps_one_handler`).
    static MUTE_HANDLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Registers the app-wide handlers of mute and deafen and the set-key capture's interceptor: once per app.
pub fn register_actions(cx: &mut App) {
    cx.on_action(|_: &ToggleMute, cx| {
        #[cfg(test)]
        MUTE_HANDLED.with(|n| n.set(n.get() + 1));
        super::toggle_mute(cx);
    });
    cx.on_action(|_: &ToggleDeafen, cx| super::toggle_deafen(cx));
    cx.intercept_keystrokes(intercept).detach();
}

/// Binds `keys` from now on, when they differ from the keys bound now (a client's prefs, read as its window opens, or a
/// change in Settings -> Keyboard). Push to talk is not a binding: the window's root listener reads its key.
pub fn sync(keys: VoiceKeys, cx: &mut App) {
    if bound(cx) == keys {
        return;
    }
    cx.set_global(Bound(keys));
    crate::keys::rebind_all(cx);
}

/// Push to talk's chord, from a stored `voice.pttChord` (an older build's `Insert` reads as `insert`).
pub fn ptt_key(chord: &str) -> Option<Chord> {
    dilla_client::features::voice_prefs::ptt::stored_chord(Some(chord))
        .and_then(|c| Chord::parse(&c))
}

/// What a listening set-key button does with the next key: GPUI's key name and the modifiers held.
pub type OnCaptureKey = Rc<dyn Fn(&str, HeldModifiers, &mut Window, &mut App)>;

/// The set-key button that listens now: its window, its focus and what it does with a key.
struct Listening {
    window: WindowId,
    focus: FocusHandle,
    on_key: OnCaptureKey,
}

#[derive(Default)]
struct Capture(Option<Listening>);
impl Global for Capture {}

/// A set-key button starts listening: every key pressed in `window` while `focus` holds the focus goes to `on_key`, and to
/// nothing else (no binding, no other listener), except Tab, which leaves the button and so ends the capture.
pub fn listen(window: &Window, focus: &FocusHandle, on_key: OnCaptureKey, cx: &mut App) {
    cx.set_global(Capture(Some(Listening {
        window: window.window_handle().window_id(),
        focus: focus.clone(),
        on_key,
    })));
}

/// The set-key button stops listening.
pub fn stop_listening(cx: &mut App) {
    if cx.try_global::<Capture>().is_some_and(|c| c.0.is_some()) {
        cx.set_global(Capture(None));
    }
}

/// The modifiers of a keystroke, with AltGr as the platform reports it.
pub fn held(modifiers: &gpui::Modifiers) -> HeldModifiers {
    HeldModifiers {
        ctrl: modifiers.control,
        alt: modifiers.alt,
        meta: modifiers.platform,
        shift: modifiers.shift,
        altgr: super::altgr_held(),
    }
}

fn intercept(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let Some(listening) = cx.try_global::<Capture>().and_then(|c| c.0.as_ref()) else {
        return;
    };
    if listening.window != window.window_handle().window_id() {
        return;
    }
    if !listening.focus.is_focused(window) {
        // The button lost the focus some other way (a click elsewhere): the capture is over.
        stop_listening(cx);
        return;
    }
    if event.keystroke.key == "tab" {
        return;
    }
    let on_key = listening.on_key.clone();
    cx.stop_propagation();
    on_key(
        &event.keystroke.key,
        held(&event.keystroke.modifiers),
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D6: a chord another dilla shortcut uses is refused, with that shortcut's name; a chord that types text too.
    #[test]
    fn a_chord_used_elsewhere_is_refused() {
        let keys = VoiceKeys::default();
        let used = |chord: &str, action: VoiceAction| check_chord(chord, &keys, action);
        assert_eq!(
            used("ctrl-k", VoiceAction::Mute),
            Err(Refusal::UsedBy("signalSettings.keyboard.search"))
        );
        // The Cmd twin of a fixed chord is that shortcut's as well.
        assert_eq!(
            used("cmd-k", VoiceAction::PushToTalk),
            Err(Refusal::UsedBy("signalSettings.keyboard.search"))
        );
        assert_eq!(
            used("ctrl-end", VoiceAction::Deafen),
            Err(Refusal::UsedBy("signalSettings.keyboard.jump"))
        );
        assert_eq!(
            used("ctrl-/", VoiceAction::Deafen),
            Err(Refusal::UsedBy("signalSettings.keyboard.searchSlash"))
        );
        // Mute's chord is refused for deafen and push to talk, and push to talk's for mute.
        assert_eq!(
            used("ctrl-shift-m", VoiceAction::Deafen),
            Err(Refusal::UsedBy("signalSettings.keyboard.mute"))
        );
        assert_eq!(
            used("cmd-shift-m", VoiceAction::PushToTalk),
            Err(Refusal::UsedBy("signalSettings.keyboard.mute"))
        );
        let with_ptt = VoiceKeys {
            ptt: Some("f5".into()),
            ..VoiceKeys::default()
        };
        assert_eq!(
            check_chord("f5", &with_ptt, VoiceAction::Mute),
            Err(Refusal::UsedBy("signalSettings.keyboard.ptt"))
        );
        // An action's own chord is no conflict, and a free chord passes.
        assert_eq!(used("ctrl-shift-m", VoiceAction::Mute), Ok(()));
        assert_eq!(used("ctrl-alt-f9", VoiceAction::Mute), Ok(()));
        assert_eq!(used("f5", VoiceAction::PushToTalk), Ok(()));
        for text in ["m", "1", "space", "escape", "shift-a", "nonsense-key"] {
            assert_eq!(
                used(text, VoiceAction::PushToTalk),
                Err(Refusal::TypesText),
                "{text}"
            );
        }
    }

    /// An older build's `voice.pttChord` (`Insert`, `F13`) still binds push to talk, as the same key.
    #[test]
    fn a_stored_old_chord_still_works() {
        let none = HeldModifiers::default();
        assert!(ptt_key("Insert").is_some_and(|c| c.matches("insert", none)));
        assert!(ptt_key("F13").is_some_and(|c| c.matches("f13", none)));
        assert!(ptt_key("ScrollLock").is_some_and(|c| c.matches("scroll_lock", none)));
        let ctrl = HeldModifiers { ctrl: true, ..none };
        assert!(ptt_key("ctrl-space").is_some_and(|c| c.matches("space", ctrl)));
        assert!(!ptt_key("ctrl-space").is_some_and(|c| c.matches("space", none)));
        assert_eq!(ptt_key("KeyA"), None);
        assert_eq!(ptt_key("a"), None);
    }

    fn actions_on(keystroke: &'static str, cx: &mut gpui::TestAppContext) -> Vec<&'static str> {
        let input = [gpui::Keystroke::parse(keystroke).unwrap()];
        cx.update(|cx| {
            cx.all_bindings_for_input(&input)
                .iter()
                .map(|b| b.action().name())
                .collect()
        })
    }

    /// Binding again (after a rebind) never adds a second handler: one press of mute runs it once.
    #[gpui::test]
    fn rebinding_twice_keeps_one_handler(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        cx.update(|cx| {
            crate::keys::rebind_all(cx);
            crate::keys::rebind_all(cx);
        });
        MUTE_HANDLED.with(|n| n.set(0));
        cx.update(|cx| cx.dispatch_action(&ToggleMute));
        cx.run_until_parked();
        assert_eq!(MUTE_HANDLED.with(std::cell::Cell::get), 1);
        // And each chord is bound once.
        assert_eq!(actions_on("ctrl-shift-m", cx), ["dilla_voice::ToggleMute"]);
        // Every other binding is still there: search, and the text field's own keys.
        assert!(actions_on("ctrl-k", cx).contains(&"dilla_search::OpenSearch"));
        let before = cx.update(|cx| cx.key_bindings().borrow().bindings().len());
        cx.update(crate::keys::rebind_all);
        let after = cx.update(|cx| cx.key_bindings().borrow().bindings().len());
        assert_eq!(before, after);
    }

    /// A rebound mute key is bound with its Cmd twin (as the default is, on macOS too), and the old key is let go.
    #[gpui::test]
    fn the_cmd_twin_follows_a_rebind(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        assert_eq!(actions_on("cmd-shift-m", cx), ["dilla_voice::ToggleMute"]);
        cx.update(|cx| {
            sync(
                VoiceKeys {
                    mute: "ctrl-alt-f9".into(),
                    ..VoiceKeys::default()
                },
                cx,
            );
        });
        assert_eq!(actions_on("ctrl-alt-f9", cx), ["dilla_voice::ToggleMute"]);
        assert_eq!(actions_on("alt-cmd-f9", cx), ["dilla_voice::ToggleMute"]);
        assert!(actions_on("ctrl-shift-m", cx).is_empty());
        assert!(actions_on("cmd-shift-m", cx).is_empty());
        assert_eq!(
            actions_on("ctrl-shift-d", cx),
            ["dilla_voice::ToggleDeafen"]
        );
        // Back to the defaults for the other tests of this process (the binding is app-wide, the global per app).
        cx.update(|cx| sync(VoiceKeys::default(), cx));
        assert_eq!(actions_on("ctrl-shift-m", cx), ["dilla_voice::ToggleMute"]);
    }
}
