//! The voice area's key bindings (Task 17; packages/web/src/screens/voice/shortcuts.ts; desktop polish 1 Task 13): Ctrl+Shift+M
//! mutes and Ctrl+Shift+D deafens by default, in a call or out of one (out of one the next join starts that way), acting
//! on whichever call this device is in. The person may change both, and push to talk's key, in Settings -> Keyboard (D5).
//! Mute and deafen are the device's (`<root>/desktop.json`, Jonas 2026-11-30), as the keymap and its handlers are the
//! app's: a change in any instance's Settings -> Keyboard changes them everywhere. Push to talk is the instance's
//! (`voice.pttChord`): it is the window root's key listener (`super::ptt_keys`), one per window. A Ctrl chord is bound
//! with its Cmd twin too, as the web's `ctrlKey || metaKey` (and the other way round). The arrows and Escape are the
//! stage's own (`super::stage`).
//!
//! [`bind`] binds the keys only; [`register_actions`] registers the app-wide handlers and the capture's keystroke
//! interceptor, once per app (`crate::install`), so binding again (`crate::keys::rebind_all`) never adds a second handler.
//! The keymap is rebuilt only when the device's keys change: at start ([`use_device`]), when an instance's older keys are
//! adopted ([`adopt_from`], once per instance), and on a change in Settings -> Keyboard ([`set_key`]); never on a state
//! publish.
//!
//! A set-key button ([`listen`]) takes every key while it listens, bound chords included: an interceptor sees the key
//! before the keymap does, so pressing Ctrl+K to be refused does not open search. Nothing here logs a key or a chord.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use dilla_client::features::voice_prefs::VoiceError;
use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};
use dilla_client::prefs::Prefs;
use gpui::{
    Action, App, FocusHandle, Global, KeyBinding, KeystrokeEvent, WeakFocusHandle, Window,
    WindowId, actions,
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

/// The name of what a binding of the keymap does, for "Already used for {action}": text editing for a text field's keys,
/// else another shortcut.
fn binding_name(binding: &KeyBinding) -> &'static str {
    let in_text = binding.predicate().is_some_and(|p| {
        let p = p.to_string();
        p.contains(super::TEXT_FIELD_CONTEXT) || p.contains("TextView")
    });
    if in_text || binding.action().name().starts_with("input::") {
        TEXT_EDITING
    } else {
        "signalSettings.keyboard.otherShortcut"
    }
}

/// The modifiers of a bound keystroke (no AltGr: a binding never names it).
fn bound_modifiers(m: &gpui::Modifiers) -> HeldModifiers {
    HeldModifiers {
        ctrl: m.control,
        alt: m.alt,
        meta: m.platform,
        shift: m.shift,
        altgr: false,
    }
}

/// Whether `chord` may be chosen now as `for_action`'s key with the voice keys `keys` (D6): it must not type text, and
/// nothing else may use it or its Ctrl/Cmd twin: a fixed row of Settings -> Keyboard (named by its row), another voice
/// action's key, or any other binding of the app's keymap in any context, a text field's editing keys included (the first
/// key of a sequence counts: pressing it would wait for the rest).
pub fn check_chord(
    chord: &str,
    keys: &VoiceKeys,
    for_action: VoiceAction,
    cx: &App,
) -> Result<(), Refusal> {
    judge(chord, keys, for_action, false, cx)
}

/// [`check_chord`] for a key that the person `has` already, stored here or set on another device: a shortcut that
/// stands back ([`Shortcut::stands_back`](crate::screens::user_settings::keys::Shortcut::stands_back)) does not take it
/// from them.
fn judge(
    chord: &str,
    keys: &VoiceKeys,
    for_action: VoiceAction,
    has: bool,
    cx: &App,
) -> Result<(), Refusal> {
    let chord = Chord::parse(chord).ok_or(Refusal::TypesText)?;
    if chord.types_text() {
        return Err(Refusal::TypesText);
    }
    let taken = |other: &str| Chord::parse(other).is_some_and(|o| chord.same_keys(&o));
    if let Some(fixed) = SHORTCUTS
        .iter()
        .find(|s| s.voice.is_none() && !(has && s.stands_back) && taken(s.keystroke))
    {
        return Err(Refusal::UsedBy(fixed.action));
    }
    if let Some(a) = VoiceAction::ALL
        .into_iter()
        .filter(|a| *a != for_action)
        .find(|a| keys.get(*a).is_some_and(taken))
    {
        return Err(Refusal::UsedBy(action_name(a)));
    }
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let names: Vec<&'static str> = keymap
        .bindings()
        .filter(|b| {
            !is_voice_binding(b)
                && !(has && crate::screens::shell::keys::stands_back(b))
                && b.keystrokes().first().is_some_and(|k| {
                    let k = k.inner();
                    chord.same_keys(&Chord::of(&k.key, bound_modifiers(&k.modifiers)))
                })
        })
        .map(binding_name)
        .collect();
    // A chord a text field edits with is named so, whatever else also binds it.
    match names.iter().find(|n| **n == TEXT_EDITING).or(names.first()) {
        Some(name) => Err(Refusal::UsedBy(name)),
        None => Ok(()),
    }
}

/// Whether the person chose `chord`, or its Ctrl/Cmd twin, for one of window `w`'s voice keys. A binding of the shell is
/// deeper than mute's and deafen's, and an action comes before push to talk's listener: it asks here and stands back.
pub fn chord_is_taken(w: WindowId, chord: &str, cx: &App) -> bool {
    let ptt = super::ptt_chord(w, cx).map(|c| c.keystroke());
    let keys = VoiceKeys { ptt, ..bound(cx) };
    taken_by(chord, &keys).is_some()
}

/// The voice action that has `chord`, or its Ctrl/Cmd twin, in `keys`.
pub fn taken_by(chord: &str, keys: &VoiceKeys) -> Option<VoiceAction> {
    let chord = Chord::parse(chord)?;
    let has = |a: &VoiceAction| {
        let key = keys.get(*a).and_then(Chord::parse);
        key.is_some_and(|key| chord.same_keys(&key))
    };
    VoiceAction::ALL.into_iter().find(has)
}

const TEXT_EDITING: &str = "signalSettings.keyboard.textEditing";

/// The mute and deafen keys bound now, app-wide: the device's ([`use_device`]), the defaults until they are read.
#[derive(Default)]
struct Bound(VoiceKeys);
impl Global for Bound {}

/// The device's prefs (`<root>/desktop.json`), where the mute and deafen keys are kept; none in a fixture's or a test's
/// app, whose keys then live only in [`Bound`].
struct Device(Prefs);
impl Global for Device {}

/// The instances whose older keys were looked at ([`adopt_from`]), by their prefs file.
#[derive(Default)]
struct Adopted(HashSet<PathBuf>);
impl Global for Adopted {}

/// The mute and deafen keys bound now (`ptt` is always `None`: push to talk is the instance's).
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
    for (keystroke, action, voice) in [
        (
            &keys.mute,
            Box::new(ToggleMute) as Box<dyn Action>,
            VoiceAction::Mute,
        ),
        (&keys.deafen, Box::new(ToggleDeafen), VoiceAction::Deafen),
    ] {
        // The system-wide portal owns the action: its edge toggles, whatever has the focus (#161, fix round 1c).
        if crate::native::global_keys::suspended(voice, cx) {
            continue;
        }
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
    pub(crate) static MUTE_HANDLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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

/// Binds the mute and deafen keys of `keys` from now on, when they differ from the keys bound now. Push to talk is not a
/// binding: the window's root listener reads its key.
pub fn sync(keys: VoiceKeys, cx: &mut App) {
    let keys = VoiceKeys { ptt: None, ..keys };
    if bound(cx) == keys {
        return;
    }
    cx.set_global(Bound(keys));
    crate::keys::rebind_all(cx);
    // System-wide shortcuts follow a rebind (#161).
    crate::native::global_keys::refresh(cx);
}

/// The device's prefs are `device` from now on: its mute and deafen keys are bound (as a window of the app opens).
pub fn use_device(device: Prefs, cx: &mut App) {
    if cx
        .try_global::<Device>()
        .is_some_and(|d| d.0.path() == device.path())
    {
        return;
    }
    let keys = VoiceKeys::read(Some(&device), None);
    cx.set_global(Device(device.clone()));
    sync(keys, cx);
    // The device's system-wide switch, as the person left it (#161, off by default).
    crate::native::global_keys::use_device(&device, cx);
}

/// The device's prefs, when the app has them.
pub fn device(cx: &App) -> Option<Prefs> {
    cx.try_global::<Device>().map(|d| d.0.clone())
}

/// Once per instance (its first state publish in a window): a mute or deafen key an earlier build kept in `instance`'s
/// prefs moves to the device's when the device has none, and is bound. Later calls for the instance read nothing.
pub fn adopt_from(instance: &Prefs, cx: &mut App) {
    let adopted = &mut cx.default_global::<Adopted>().0;
    if adopted.contains(instance.path()) {
        return;
    }
    adopted.insert(instance.path().to_path_buf());
    let Some(device) = device(cx) else {
        return;
    };
    match VoiceKeys::adopt(&device, instance) {
        Ok(true) => sync(VoiceKeys::read(Some(&device), None), cx),
        Ok(false) => {}
        Err(e) => log::warn!(
            "keyboard: an instance's voice keys were not moved ({})",
            e.code()
        ),
    }
}

/// Sets mute's or deafen's key (`None`: its default) on this device: written to the device's prefs (when the app has
/// them) and bound in every window. Push to talk is the instance's (`Setting::PttChord`); it is refused here.
pub fn set_key(action: VoiceAction, chord: Option<&str>, cx: &mut App) -> Result<(), VoiceError> {
    if action == VoiceAction::PushToTalk {
        return Err(VoiceError::Invalid);
    }
    let next = bound(cx).with(action, chord)?;
    if let Some(device) = device(cx) {
        VoiceKeys::apply(&device, action, chord)?;
    }
    sync(next, cx);
    Ok(())
}

/// A mute or deafen key another device of the account set (account sync, ruling R20; `None`: its default), bound here
/// as [`set_key`] binds one, written to the device's prefs and never recorded again. It passes the same D6 check as a key
/// set here ([`judge`], against the keys bound now and this instance's push-to-talk key `ptt`): a refused chord is
/// not bound, and the device keeps its key.
pub fn apply_synced(
    action: VoiceAction,
    chord: Option<&str>,
    ptt: Option<String>,
    cx: &mut App,
) -> Result<(), Refusal> {
    if action == VoiceAction::PushToTalk {
        return Ok(());
    }
    let now = VoiceKeys { ptt, ..bound(cx) };
    let next = now.with(action, chord).map_err(|_| Refusal::TypesText)?;
    let key = next.get(action).unwrap_or_default().to_owned();
    judge(&key, &now, action, true, cx)?;
    if bound(cx).get(action) == Some(key.as_str()) {
        return Ok(());
    }
    if let Some(device) = device(cx)
        && let Err(e) = VoiceKeys::apply(&device, action, chord)
    {
        log::warn!("keyboard: a synced voice key was not saved ({})", e.code());
    }
    sync(next, cx);
    Ok(())
}

/// Per client ([`Client::serial`](dilla_client::Client::serial)) and action, what [`follow_synced`] did with its synced
/// key slot.
#[derive(Clone, Copy, Default)]
struct SlotSeen {
    /// The slot's `synced_at` bound last.
    bound: u64,
    /// A key was set here and the client has not published its record yet: that record's mark.
    awaiting: Option<u64>,
}

#[derive(Default)]
struct SyncedSeen(std::collections::HashMap<(u64, VoiceAction), SlotSeen>);
impl Global for SyncedSeen {}

/// Binds the synced mute and deafen keys of a client's state ([`apply_synced`]): each slot only when its value came
/// after the one bound from it and after the newest key set here (`set_here_at`), so a slot another action's change
/// republishes never binds again and an older synced key never overrides a key set here. While a key set here waits
/// for its record to be published ([`set_locally`]), its slot is left alone.
///
/// Answers the actions whose synced key D6 refused here (ruling R23: the caller says so in a toast, [`refused_toast`]).
pub fn follow_synced(
    client: u64,
    keys: &dilla_client::state::voice_prefs::SyncedKeys,
    ptt: Option<String>,
    cx: &mut App,
) -> Vec<VoiceAction> {
    let mut refused = Vec::new();
    for (action, slot) in [
        (VoiceAction::Mute, &keys.mute),
        (VoiceAction::Deafen, &keys.deafen),
    ] {
        let seen = cx
            .default_global::<SyncedSeen>()
            .0
            .entry((client, action))
            .or_default();
        if let Some(mark) = seen.awaiting {
            if slot.set_here_seq < mark {
                continue;
            }
            seen.awaiting = None;
        }
        if slot.synced_at <= seen.bound.max(slot.set_here_at) {
            continue;
        }
        seen.bound = slot.synced_at;
        if let Some(chord) = &slot.value
            && apply_synced(action, chord.as_deref(), ptt.clone(), cx).is_err()
        {
            // D6: the device keeps its own key; no chord is logged.
            log::warn!("keyboard: a synced voice key was not bound: it is in use here");
            refused.push(action);
        }
    }
    refused
}

/// Ruling R23: the `strings.rs` key of the toast that says which synced keys were refused here (a mute and deafen swap
/// another device made is refused both ways: one toast names both); none when nothing was. The copy names the action,
/// never the chord.
pub fn refused_toast(refused: &[VoiceAction]) -> Option<&'static str> {
    let mute = refused.contains(&VoiceAction::Mute);
    let deafen = refused.contains(&VoiceAction::Deafen);
    match (mute, deafen) {
        (true, true) => Some("sync.keysRefused"),
        (true, false) => Some("sync.muteKeyRefused"),
        (false, true) => Some("sync.deafenKeyRefused"),
        (false, false) => None,
    }
}

/// `action`'s key was set here (Settings -> Keyboard) and recorded through `client` under `mark`
/// ([`Sync::record_key`](dilla_client::features::sync::Sync::record_key)'s answer): no synced value of that slot is
/// bound until the client's state carries this record (`set_here_seq` at least `mark`), and none older than it after
/// (review round 3: a synced value published just before the record must not replace the key set here; round 4: an
/// earlier set's publish does not end the wait for a later one).
pub fn set_locally(client: u64, action: VoiceAction, mark: u64, cx: &mut App) {
    cx.default_global::<SyncedSeen>()
        .0
        .entry((client, action))
        .or_default()
        .awaiting = Some(mark);
}

/// The push-to-talk check verdicts per chord, against the mute and deafen keys and the keymap's version they were
/// judged with (two instances with different chords each keep theirs, and a refusal is logged once per chord).
#[derive(Default)]
struct PttChecked {
    against: Option<(String, String, gpui::KeymapVersion)>,
    verdicts: std::collections::HashMap<String, bool>,
}
impl Global for PttChecked {}

/// Whether push to talk may listen on `chord` here (D6, as for a key set here): a push-to-talk key another device
/// synced must not double-bind this device's mute or deafen key, a fixed shortcut or a text field's keys. Judged again
/// only when the chord, the bound keys or the keymap changed.
pub fn ptt_allowed(chord: &str, cx: &mut App) -> bool {
    let bound_now = bound(cx);
    let version = cx.key_bindings().borrow().version();
    let against = (bound_now.mute.clone(), bound_now.deafen.clone(), version);
    let checked = cx.default_global::<PttChecked>();
    if checked.against.as_ref() != Some(&against) {
        checked.against = Some(against);
        checked.verdicts.clear();
    }
    if let Some(ok) = checked.verdicts.get(chord) {
        return *ok;
    }
    let ok = judge(chord, &bound_now, VoiceAction::PushToTalk, true, cx).is_ok();
    if !ok {
        log::warn!("keyboard: the push-to-talk key is in use here and does not listen");
    }
    cx.default_global::<PttChecked>()
        .verdicts
        .insert(chord.to_owned(), ok);
    ok
}

/// Push to talk's chord, from a stored `voice.pttChord` (an older build's `Insert` reads as `insert`).
pub fn ptt_key(chord: &str) -> Option<Chord> {
    dilla_client::features::voice_prefs::ptt::stored_chord(Some(chord))
        .and_then(|c| Chord::parse(&c))
}

/// What a listening set-key button does with the next key (GPUI's key name and the modifiers held); `false`: its
/// section is gone, and the capture ends.
pub type OnCaptureKey = Rc<dyn Fn(&str, HeldModifiers, &mut Window, &mut App) -> bool>;

/// What a capture's section does when another capture takes over (it shows it is no longer listening).
pub type OnCaptureCancel = Rc<dyn Fn(&mut App)>;

/// The set-key button that listens now: its window, its focus and what it does with a key.
struct Listening {
    token: u64,
    window: WindowId,
    focus: WeakFocusHandle,
    on_key: OnCaptureKey,
    on_cancel: OnCaptureCancel,
}

#[derive(Default)]
struct Capture {
    now: Option<Listening>,
    next_token: u64,
}
impl Global for Capture {}

/// A set-key button starts listening: every key pressed in `window` while `focus` holds the focus goes to `on_key`, and to
/// nothing else (no binding, no other listener), except Tab, which leaves the button and so ends the capture. A capture
/// that was listening (in this window or another) is cancelled: its `on_cancel` runs. Returns the capture's token, for
/// [`stop_listening`].
pub fn listen(
    window: &Window,
    focus: &FocusHandle,
    on_key: OnCaptureKey,
    on_cancel: OnCaptureCancel,
    cx: &mut App,
) -> u64 {
    let capture = cx.default_global::<Capture>();
    capture.next_token += 1;
    let token = capture.next_token;
    let before = capture.now.replace(Listening {
        token,
        window: window.window_handle().window_id(),
        focus: focus.downgrade(),
        on_key,
        on_cancel,
    });
    if let Some(before) = before {
        (before.on_cancel)(cx);
    }
    token
}

/// The capture `token` stops listening (a later capture is left alone).
pub fn stop_listening(token: u64, cx: &mut App) {
    if let Some(capture) = cx.try_global::<Capture>()
        && capture.now.as_ref().is_some_and(|l| l.token == token)
    {
        cx.global_mut::<Capture>().now = None;
    }
}

/// Whether a capture listens now (tests).
pub fn listening(cx: &App) -> bool {
    cx.try_global::<Capture>().is_some_and(|c| c.now.is_some())
}

/// The modifiers of a keystroke, with AltGr as the platform reports it.
pub fn held(modifiers: &gpui::Modifiers) -> HeldModifiers {
    HeldModifiers {
        altgr: super::altgr_held(),
        ..bound_modifiers(modifiers)
    }
}

fn intercept(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let Some(listening) = cx.try_global::<Capture>().and_then(|c| c.now.as_ref()) else {
        return;
    };
    if listening.window != window.window_handle().window_id() {
        return;
    }
    let token = listening.token;
    if !listening
        .focus
        .upgrade()
        .is_some_and(|f| f.is_focused(window))
    {
        // The button is gone or lost the focus some other way (a click elsewhere): the capture is over.
        let on_cancel = listening.on_cancel.clone();
        stop_listening(token, cx);
        on_cancel(cx);
        return;
    }
    if event.keystroke.key == "tab" {
        return;
    }
    let on_key = listening.on_key.clone();
    cx.stop_propagation();
    if !on_key(
        &event.keystroke.key,
        held(&event.keystroke.modifiers),
        window,
        cx,
    ) {
        stop_listening(token, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(
        chord: &str,
        keys: &VoiceKeys,
        action: VoiceAction,
        cx: &mut gpui::TestAppContext,
    ) -> Result<(), Refusal> {
        cx.update(|cx| check_chord(chord, keys, action, cx))
    }

    /// D6: a chord another dilla shortcut uses is refused, with that shortcut's name; a text field's editing keys too
    /// (Ctrl+C copies, Ctrl+A selects all); a chord that types text too.
    #[gpui::test]
    fn a_chord_used_elsewhere_is_refused(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let keys = VoiceKeys::default();
        let mut used = |chord: &str, action: VoiceAction| check(chord, &keys, action, cx);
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
        // Mute's chord is refused for deafen and push to talk.
        assert_eq!(
            used("ctrl-shift-m", VoiceAction::Deafen),
            Err(Refusal::UsedBy("signalSettings.keyboard.mute"))
        );
        assert_eq!(
            used("cmd-shift-m", VoiceAction::PushToTalk),
            Err(Refusal::UsedBy("signalSettings.keyboard.mute"))
        );
        // A text field's keys, bound in its context, and their Cmd twins.
        for editing in ["ctrl-c", "ctrl-a", "ctrl-v", "cmd-c"] {
            assert_eq!(
                used(editing, VoiceAction::Mute),
                Err(Refusal::UsedBy("signalSettings.keyboard.textEditing")),
                "{editing}"
            );
        }
        // The panes', by their names.
        for (chord, name) in [
            ("ctrl-shift-p", "signalSettings.keyboard.members"),
            ("cmd-shift-p", "signalSettings.keyboard.members"),
            ("ctrl-shift-t", "signalSettings.keyboard.threads"),
            ("cmd-shift-t", "signalSettings.keyboard.threads"),
        ] {
            assert_eq!(used(chord, VoiceAction::Mute), Err(Refusal::UsedBy(name)));
        }
        // An action's own chord is no conflict, and a free chord passes.
        assert_eq!(used("ctrl-shift-m", VoiceAction::Mute), Ok(()));
        assert_eq!(used("ctrl-alt-f9", VoiceAction::Mute), Ok(()));
        assert_eq!(used("f5", VoiceAction::PushToTalk), Ok(()));
        assert_eq!(used("ctrl-f14", VoiceAction::PushToTalk), Ok(()));
        for text in ["m", "1", "space", "escape", "shift-a", "nonsense-key"] {
            assert_eq!(
                used(text, VoiceAction::PushToTalk),
                Err(Refusal::TypesText),
                "{text}"
            );
        }
        // Jonas 2026-11-30, "Refuse all printable": punctuation and symbols type too, for every voice action (review
        // I1: mute on `-` would eat every `-` typed in Dilla, and system-wide in every app).
        for action in VoiceAction::ALL {
            for text in ["-", "`", "§", "+", "/", "'", "shift--"] {
                assert_eq!(
                    used(text, action),
                    Err(Refusal::TypesText),
                    "{text} for {action:?}"
                );
            }
        }
        assert_eq!(used("ctrl-§", VoiceAction::Mute), Ok(()));
        let with_ptt = VoiceKeys {
            ptt: Some("f5".into()),
            ..VoiceKeys::default()
        };
        assert_eq!(
            check("f5", &with_ptt, VoiceAction::Mute, cx),
            Err(Refusal::UsedBy("signalSettings.keyboard.ptt"))
        );
    }

    /// Ctrl+Shift+P and Ctrl+Shift+T were free before the panes had them. Whoever has one of them for a voice key keeps it, stored here or set on
    /// another device; only a new choice is refused, and the other fixed shortcuts take it from nobody.
    #[gpui::test]
    fn a_key_they_have_stays_theirs(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        for chord in ["ctrl-shift-p", "cmd-shift-p", "ctrl-shift-t", "cmd-shift-t"] {
            assert!(cx.update(|cx| ptt_allowed(chord, cx)), "{chord}");
            for action in [VoiceAction::Mute, VoiceAction::Deafen] {
                let synced = cx.update(|cx| apply_synced(action, Some(chord), None, cx));
                assert_eq!(synced, Ok(()));
                assert_eq!(cx.update(|cx| taken_by(chord, &bound(cx))), Some(action));
                // Two voice keys cannot share it.
                assert!(!cx.update(|cx| ptt_allowed(chord, cx)));
                cx.update(|cx| sync(VoiceKeys::default(), cx));
            }
        }
        assert!(!cx.update(|cx| ptt_allowed("ctrl-k", cx)));
        let synced = cx.update(|cx| apply_synced(VoiceAction::Mute, Some("ctrl-k"), None, cx));
        assert!(synced.is_err());
        for (chord, name) in [
            ("ctrl-shift-p", "signalSettings.keyboard.members"),
            ("ctrl-shift-t", "signalSettings.keyboard.threads"),
        ] {
            let new = check(chord, &VoiceKeys::default(), VoiceAction::PushToTalk, cx);
            assert_eq!(new, Err(Refusal::UsedBy(name)));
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
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f9"), cx))
            .unwrap();
        assert_eq!(actions_on("ctrl-alt-f9", cx), ["dilla_voice::ToggleMute"]);
        assert_eq!(actions_on("alt-cmd-f9", cx), ["dilla_voice::ToggleMute"]);
        assert!(actions_on("ctrl-shift-m", cx).is_empty());
        assert!(actions_on("cmd-shift-m", cx).is_empty());
        assert_eq!(
            actions_on("ctrl-shift-d", cx),
            ["dilla_voice::ToggleDeafen"]
        );
        cx.update(|cx| set_key(VoiceAction::Mute, None, cx))
            .unwrap();
        assert_eq!(actions_on("ctrl-shift-m", cx), ["dilla_voice::ToggleMute"]);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dilla-voice-keys-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn keymap_version(cx: &mut gpui::TestAppContext) -> gpui::KeymapVersion {
        cx.update(|cx| cx.key_bindings().borrow().version())
    }

    /// Jonas 2026-11-30: mute and deafen are the device's. The device's keys are bound at start and written on a change;
    /// two instances whose older prefs disagree cannot flip the keymap (the first one's key is adopted once, the second's
    /// never replaces it), and an instance's state publishes, however many, do not rebuild the keymap.
    #[gpui::test]
    fn the_keys_are_the_devices_and_instances_cannot_flip_them(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let root = scratch("device");
        let device = Prefs::app(&root);
        device
            .set(
                dilla_client::features::voice_prefs::values::DEAFEN_CHORD,
                &"shift-f10",
            )
            .unwrap();
        cx.update(|cx| use_device(device.clone(), cx));
        assert_eq!(cx.update(|cx| bound(cx)).deafen, "shift-f10");
        let a_dir = scratch("a");
        let b_dir = scratch("b");
        let (a, b) = (Prefs::instance(&a_dir), Prefs::instance(&b_dir));
        let mute = dilla_client::features::voice_prefs::values::MUTE_CHORD;
        a.set(mute, &"ctrl-alt-f9").unwrap();
        b.set(mute, &"ctrl-alt-f8").unwrap();
        cx.update(|cx| adopt_from(&a, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f9");
        let settled = keymap_version(cx);
        for _ in 0..5 {
            cx.update(|cx| {
                adopt_from(&b, cx);
                adopt_from(&a, cx);
            });
        }
        assert_eq!(
            cx.update(|cx| bound(cx)).mute,
            "ctrl-alt-f9",
            "B never takes over"
        );
        assert!(
            keymap_version(cx) == settled,
            "publishes do not rebuild the keymap"
        );
        // A change in Settings -> Keyboard is the device's, for every instance.
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f7"), cx))
            .unwrap();
        assert_eq!(device.get::<String>(mute).as_deref(), Some("ctrl-alt-f7"));
        assert_eq!(
            VoiceKeys::read(Some(&Prefs::app(&root)), None).mute,
            "ctrl-alt-f7"
        );
        assert_eq!(actions_on("ctrl-alt-f7", cx), ["dilla_voice::ToggleMute"]);
        // Push to talk is never set here.
        assert_eq!(
            cx.update(|cx| set_key(VoiceAction::PushToTalk, Some("f5"), cx)),
            Err(VoiceError::Invalid)
        );
        for dir in [root, a_dir, b_dir] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A synced key slot at `value`, synced at `synced_at`, last set here at `set_here_at`.
    fn slot(
        value: Option<Option<&str>>,
        synced_at: u64,
        set_here_at: u64,
    ) -> dilla_client::state::voice_prefs::SyncedKey {
        dilla_client::state::voice_prefs::SyncedKey {
            value: value.map(|v| v.map(Into::into)),
            synced_at,
            set_here_at,
            set_here_seq: 0,
        }
    }

    /// Ruling R20: a mute key synced from another device of the account is bound here and kept in the device's prefs,
    /// once per value of its slot.
    #[gpui::test]
    fn a_synced_mute_key_rebinds_here(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let root = scratch("synced");
        let device = Prefs::app(&root);
        cx.update(|cx| use_device(device.clone(), cx));
        let mut synced = dilla_client::state::voice_prefs::SyncedKeys {
            revision: 1,
            mute: slot(Some(Some("ctrl-alt-f9")), 1, 0),
            deafen: slot(None, 0, 0),
        };
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f9");
        assert_eq!(actions_on("ctrl-alt-f9", cx), ["dilla_voice::ToggleMute"]);
        assert!(
            actions_on("ctrl-shift-m", cx).is_empty(),
            "the old key is gone"
        );
        let mute = dilla_client::features::voice_prefs::values::MUTE_CHORD;
        assert_eq!(device.get::<String>(mute).as_deref(), Some("ctrl-alt-f9"));
        // The same slot again binds nothing.
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f7"), cx))
            .unwrap();
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f7");
        // A newer synced value clearing it brings the default back.
        synced.revision = 2;
        synced.mute = slot(Some(None), 2, 0);
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, VoiceKeys::DEFAULT_MUTE);
        assert_eq!(device.get::<String>(mute), None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Review round 3: a mute key set here is never replaced by an older synced one: neither when another device later
    /// changes only deafen (the mute slot is republished unchanged), nor by a synced mute published just before this
    /// device's record of the key set here; a synced mute newer than that record binds.
    #[gpui::test]
    fn a_later_deafen_change_leaves_a_locally_set_mute_alone(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let mut synced = dilla_client::state::voice_prefs::SyncedKeys {
            revision: 3,
            mute: slot(Some(Some("ctrl-alt-f5")), 3, 0),
            deafen: slot(None, 0, 0),
        };
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f5");
        // Mute set here (mark 1); the client's record is published (set_here_at 4, mark 1).
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f6"), cx))
            .unwrap();
        cx.update(|cx| set_locally(7, VoiceAction::Mute, 1, cx));
        synced.revision = 4;
        synced.mute.set_here_at = 4;
        synced.mute.set_here_seq = 1;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        // Another device changes only deafen: the mute slot comes again, unchanged.
        synced.revision = 5;
        synced.deafen = slot(Some(Some("ctrl-alt-f4")), 5, 0);
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        let keys = cx.update(|cx| bound(cx));
        assert_eq!(keys.mute, "ctrl-alt-f6", "the mute set here stays");
        assert_eq!(keys.deafen, "ctrl-alt-f4");

        // The narrow race: a synced mute published just before the record of a key set here (mark 2, not published
        // yet) is not bound; once the record is published, it is older and stays unbound.
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f3"), cx))
            .unwrap();
        cx.update(|cx| set_locally(7, VoiceAction::Mute, 2, cx));
        synced.revision = 6;
        synced.mute = slot(Some(Some("ctrl-alt-f2")), 6, 4);
        synced.mute.set_here_seq = 1;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(
            cx.update(|cx| bound(cx)).mute,
            "ctrl-alt-f3",
            "awaiting the record"
        );
        synced.revision = 7;
        synced.mute.set_here_at = 7;
        synced.mute.set_here_seq = 2;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(
            cx.update(|cx| bound(cx)).mute,
            "ctrl-alt-f3",
            "older than the record"
        );

        // Round 4: two quick sets (marks 3 and 4) with a synced mute racing between their records. The first record's
        // publish (mark 3) does not end the wait for the second: the racing mute is never bound.
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f8"), cx))
            .unwrap();
        cx.update(|cx| set_locally(7, VoiceAction::Mute, 3, cx));
        cx.update(|cx| set_key(VoiceAction::Mute, Some("ctrl-alt-f9"), cx))
            .unwrap();
        cx.update(|cx| set_locally(7, VoiceAction::Mute, 4, cx));
        synced.revision = 9;
        synced.mute.set_here_at = 8;
        synced.mute.set_here_seq = 3;
        synced.mute.value = Some(Some("ctrl-alt-f10".into()));
        synced.mute.synced_at = 9;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(
            cx.update(|cx| bound(cx)).mute,
            "ctrl-alt-f9",
            "still awaiting the second record"
        );
        synced.revision = 10;
        synced.mute.set_here_at = 10;
        synced.mute.set_here_seq = 4;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f9");

        // A synced mute after the record binds.
        synced.revision = 11;
        synced.mute.value = Some(Some("ctrl-alt-f1".into()));
        synced.mute.synced_at = 11;
        cx.update(|cx| follow_synced(7, &synced, None, cx));
        assert_eq!(cx.update(|cx| bound(cx)).mute, "ctrl-alt-f1");
    }

    /// Ruling R23: a mute and deafen swap made on another device is refused here both ways (each chord is the other's key
    /// now); both are answered, the device keeps its keys, and one toast names both actions, never a chord.
    #[gpui::test]
    fn a_refused_synced_key_is_answered_for_its_toast(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let synced = dilla_client::state::voice_prefs::SyncedKeys {
            revision: 1,
            mute: slot(Some(Some(VoiceKeys::DEFAULT_DEAFEN)), 1, 0),
            deafen: slot(Some(Some(VoiceKeys::DEFAULT_MUTE)), 1, 0),
        };
        let refused = cx.update(|cx| follow_synced(9, &synced, None, cx));
        assert_eq!(refused, [VoiceAction::Mute, VoiceAction::Deafen]);
        assert_eq!(cx.update(|cx| bound(cx)), VoiceKeys::default(), "kept");
        assert_eq!(refused_toast(&refused), Some("sync.keysRefused"));
        let text = crate::strings::t("sync.keysRefused");
        assert!(text.contains("mute") && text.contains("deafen"));
        assert!(!text.contains(VoiceKeys::DEFAULT_MUTE), "no chord");
        assert_eq!(
            refused_toast(&[VoiceAction::Deafen]),
            Some("sync.deafenKeyRefused")
        );
        assert_eq!(refused_toast(&[]), None);
        // The same slots again are not judged (nor told) again.
        assert!(
            cx.update(|cx| follow_synced(9, &synced, None, cx))
                .is_empty()
        );
    }

    /// D6 for synced keys: a synced chord another shortcut, the other voice key or this instance's push-to-talk key uses
    /// is not bound, and the device keeps its own; a synced push-to-talk key on this device's mute key does not listen.
    #[gpui::test]
    fn a_conflicting_synced_key_is_refused_as_a_key_set_here(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let refused = |action, chord: &str, ptt: Option<&str>, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| apply_synced(action, Some(chord), ptt.map(Into::into), cx))
        };
        assert_eq!(
            refused(VoiceAction::Mute, "ctrl-k", None, cx),
            Err(Refusal::UsedBy("signalSettings.keyboard.search"))
        );
        assert_eq!(
            refused(VoiceAction::Deafen, "ctrl-shift-m", None, cx),
            Err(Refusal::UsedBy("signalSettings.keyboard.mute"))
        );
        assert_eq!(
            refused(VoiceAction::Mute, "f5", Some("f5"), cx),
            Err(Refusal::UsedBy("signalSettings.keyboard.ptt"))
        );
        assert_eq!(
            refused(VoiceAction::Mute, "m", None, cx),
            Err(Refusal::TypesText)
        );
        assert_eq!(
            cx.update(|cx| bound(cx)),
            VoiceKeys::default(),
            "nothing bound"
        );
        assert_eq!(actions_on("ctrl-shift-m", cx), ["dilla_voice::ToggleMute"]);
        // Push to talk: a chord on this device's mute key, or a fixed shortcut, does not listen; a free one does.
        assert!(!cx.update(|cx| ptt_allowed("ctrl-shift-m", cx)));
        assert!(!cx.update(|cx| ptt_allowed("ctrl-k", cx)));
        assert!(cx.update(|cx| ptt_allowed("f5", cx)));
        // Two instances on different chords each keep their verdict (one judgement, and one log, per chord).
        assert!(!cx.update(|cx| ptt_allowed("ctrl-shift-m", cx)));
        assert_eq!(cx.update(|cx| cx.global::<PttChecked>().verdicts.len()), 3);
        // Judged again once the bound keys change.
        cx.update(|cx| set_key(VoiceAction::Mute, Some("f5"), cx))
            .unwrap();
        assert!(!cx.update(|cx| ptt_allowed("f5", cx)));
    }
}
