//! System-wide shortcuts (desktop polish 1, #161): mute, deafen and push to talk work while another app has focus. One
//! switch, "Shortcuts work in other apps", per device (`keys.global`, `<root>/desktop.json`), off by default (D3).
//!
//! **Observe, never grab** (D4, like Discord): the key still reaches the app that has the focus. A backend compares each
//! key event with the three bound chords where it arrives, on its own thread, and passes on only `(action, Pressed |
//! Released)` ([`Event::Key`]); no other key leaves it. The backend is the one of the session GPUI itself runs on
//! ([`backend_for_this_session`], from `App::compositor_name`, gpui-pre-linux's own choice):
//!
//! - **X11** ([`x11`]): XInput2 raw key events on the root window, keycodes read through XKB's key map as the keysyms of
//!   the layout group in use and fed to the [`Matcher`], mapped again when the group or the map changes (polish 2 §4: a
//!   chord whose key is on no key of the layout is [`Unsupported::NotOnLayout`]). No `XGrabKey`.
//! - **Wayland** ([`portal`], D7): the xdg-desktop-portal GlobalShortcuts portal, as Discord does. The compositor owns the
//!   keys: the person confirms (or assigns) the trigger in the system's dialog, `Activated`/`Deactivated` give press and
//!   release. The bound set is kept per device ([`GlobalKeysPrefs::BOUND`]): a start with an unchanged set binds nothing
//!   again, so the dialog shows only when a binding changed. Where the portal is missing the switch is disabled with the
//!   reason.
//! - **Windows** ([`windows`], Task 15): a `WH_KEYBOARD_LL` low-level hook on a thread of its own; the hook only feeds
//!   the [`Matcher`] (virtual-key codes) and passes every key on at once.
//! - **macOS** ([`macos`], Task 15): a listen-only `CGEventTap` on a run-loop thread of its own (virtual key codes),
//!   with the Input Monitoring permission asked once when the switch turns on.
//! - Anything else (a headless run): none, and the switch says so.
//!
//! The events reach the UI thread over a channel ([`Events`]) and go to every window whose call is not idle
//! (`screens::voice::global_key`): mute and deafen toggle on Pressed; push to talk presses and lets go. While push to
//! talk works system-wide, a window losing the focus no longer lets go of it (`screens::voice::window_deactivated`): only
//! the key's release does.
//!
//! **Privacy.** Nothing here logs a key, a chord, a key code, a trigger or a focus change; the logs carry outcome codes
//! only (`global_keys: registered`, `global_keys: unsupported`, `global_keys: refused`).

use std::rc::Rc;

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};
use dilla_client::prefs::{GlobalKeysPrefs, Prefs};
use gpui::{App, Global, Task};

pub use dilla_client::features::voice_prefs::{VoiceAction, VoiceKeys};

// The Windows and macOS observers (Task 15). Their chord tables are plain functions, compiled and tested everywhere;
// the hook and the event tap themselves are behind their platform's cfg inside.
mod macos;
#[cfg(target_os = "linux")]
mod portal;
mod windows;
#[cfg(target_os = "linux")]
mod x11;

/// A bound chord went down or came up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Pressed,
    Released,
}

/// What became of one action's system-wide shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    /// Observed: it works in other apps.
    Active,
    /// The system's dialog asks the person (the portal).
    NeedsPermission,
    /// The system assigned this trigger (the portal's `trigger_description`); it is changed in the system's settings.
    Assigned {
        trigger: String,
    },
    Unsupported(Unsupported),
}

/// Why there is no system-wide shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// Wayland without the GlobalShortcuts portal (sway and other wlroots portals).
    NoPortal,
    /// The portal is there, but the person or the system refused the binding.
    PortalRefused,
    /// No backend in this session (no XInput2, a headless run, a platform without one yet).
    NoBackend,
    /// The system's permission to observe keys was denied (macOS Input Monitoring, Task 15).
    PermissionDenied,
    /// The chord's key is on no key of the keyboard layout in use now (spec §4): it shows, not silently dropped.
    NotOnLayout,
    /// The chord's key is on the layout only at its US position, and a chord bound by character on the same key and
    /// modifiers takes it (final review M4, Jonas 2026-12-01 "New line for collisions"): AZERTY's mute `ctrl-1` when deafen
    /// is `ctrl-&`.
    TakenOnLayout,
}

/// What a backend sends to the UI thread. A key is never in it, only the bound action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Key(VoiceAction, Edge),
    /// The registrations changed after `register` answered (the portal's dialog was answered, its shortcuts changed in
    /// the system's settings, the observer ended), for the registration `register` was given (re-review N4: an older
    /// one's answer is ignored).
    Registered(Generation, Vec<(VoiceAction, Registration)>),
    /// Whether this session can have system-wide shortcuts at all (the portal's presence, probed off the UI thread).
    Support(Result<(), Unsupported>),
}

/// The sending end of the backend's channel to the UI thread.
pub type Events = tokio::sync::mpsc::UnboundedSender<Event>;

/// Which registration an answer belongs to: counted up by every [`start`].
pub type Generation = u64;

/// A system-wide shortcut backend.
pub trait Backend {
    /// Registers the bound chords of `keys` (push to talk only when it has one), replacing what was registered. Later
    /// answers about this registration are sent as [`Event::Registered`] with `generation`.
    fn register(
        &mut self,
        keys: &VoiceKeys,
        generation: Generation,
    ) -> Vec<(VoiceAction, Registration)>;
    /// Lets go of everything registered: nothing is observed any more.
    fn clear(&mut self);
}

/// No backend in this session: every action is [`Unsupported::NoBackend`].
pub struct NoBackend;

impl Backend for NoBackend {
    fn register(&mut self, keys: &VoiceKeys, _: Generation) -> Vec<(VoiceAction, Registration)> {
        bound_actions(keys)
            .map(|(a, _)| (a, Registration::Unsupported(Unsupported::NoBackend)))
            .collect()
    }

    fn clear(&mut self) {}
}

/// Makes a backend that sends on `Events`, with the device's prefs (the portal keeps its bound set there).
pub type Factory = Rc<dyn Fn(Events, Option<Prefs>, &App) -> Box<dyn Backend>>;

/// The backend of the session GPUI runs on: X11's observer, the Wayland portal, or none.
pub fn backend_for_this_session(
    events: Events,
    device: Option<Prefs>,
    cx: &App,
) -> Box<dyn Backend> {
    #[cfg(target_os = "linux")]
    match cx.compositor_name() {
        "X11" => return Box::new(x11::X11::new(events)),
        "Wayland" => return Box::new(portal::Portal::new(events, device)),
        _ => {}
    }
    let _ = device;
    #[cfg(target_os = "windows")]
    if windowed(cx) {
        return Box::new(windows::Hook::new(events));
    }
    #[cfg(target_os = "macos")]
    if windowed(cx) {
        return Box::new(macos::Tap::new(events));
    }
    let _ = (events, cx);
    Box::new(NoBackend)
}

/// Whether this session can have system-wide shortcuts: known at once on X11 and where there is no backend; on Wayland
/// `None` until the portal has been probed ([`probe`]).
fn session_support(cx: &App) -> Option<Result<(), Unsupported>> {
    #[cfg(target_os = "linux")]
    match cx.compositor_name() {
        "X11" => return Some(Ok(())),
        "Wayland" => return None,
        _ => {}
    }
    // Windows' hook needs nothing; macOS's tap asks for its permission when the switch turns on (the rows say so).
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if windowed(cx) {
        return Some(Ok(()));
    }
    let _ = cx;
    Some(Err(Unsupported::NoBackend))
}

/// Whether the app runs windowed on Windows or macOS: GPUI's platform there names its graphical session, a headless
/// or test platform none (as the tests' own, which therefore have no backend, as on Linux).
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn windowed(cx: &App) -> bool {
    cx.graphical_environment().is_some()
}

/// The actions `keys` binds, with their chords: mute and deafen always, push to talk when it has a key.
fn bound_actions(keys: &VoiceKeys) -> impl Iterator<Item = (VoiceAction, &str)> {
    VoiceAction::ALL
        .into_iter()
        .filter_map(|a| keys.get(a).map(|k| (a, k)))
}

// ---- the app's state ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct GlobalKeys {
    /// The switch.
    on: bool,
    /// Whether this session can have them (`None`: not known yet).
    support: Option<Result<(), Unsupported>>,
    probing: bool,
    /// The tests' backend, instead of the session's.
    factory: Option<(Factory, Result<(), Unsupported>)>,
    backend: Option<Box<dyn Backend>>,
    /// The keys registered now.
    registered: Option<VoiceKeys>,
    registrations: Vec<(VoiceAction, Registration)>,
    /// Mute and deafen while the portal owns them: their in-window bindings are left out ([`suspended`]).
    suspended: Vec<VoiceAction>,
    /// The registration now ([`start`] counts it up); answers of an older one are ignored.
    generation: Generation,
    events: Option<Events>,
    _listen: Option<Task<()>>,
}

impl Global for GlobalKeys {}

fn state(cx: &App) -> Option<&GlobalKeys> {
    cx.try_global::<GlobalKeys>()
}

/// The channel's sending end, its receiving task started on first use.
fn events(cx: &mut App) -> Events {
    if let Some(tx) = state(cx).and_then(|s| s.events.clone()) {
        return tx;
    }
    // Unbounded on purpose: only matched chord edges and registration answers are sent (a few per key press at most,
    // repeats dropped by the matcher), and a bounded channel's full `try_send` could drop a Released and leave the
    // microphone open.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let listen = cx.spawn(async move |cx| {
        while let Some(event) = rx.recv().await {
            cx.update(|cx| handle(event, cx));
        }
    });
    let s = cx.default_global::<GlobalKeys>();
    s.events = Some(tx.clone());
    s._listen = Some(listen);
    tx
}

/// An event from the backend, on the UI thread.
pub fn handle(event: Event, cx: &mut App) {
    match event {
        Event::Key(action, edge) => {
            // A key observed after the switch went off (still in the channel) is dropped.
            if !on(cx) {
                return;
            }
            // Review I1: while a Dilla window is active and mute's or deafen's in-window binding is bound, that binding
            // acts on the press, so the edge is not acted on a second time (the X11 observer always sees the key too).
            // Where the portal owns the action its in-window binding is suspended ([`suspended`], fix round 1c), and the
            // portal's edge acts in every case. Push to talk is acted on: its `is_down` guard keeps it to one press.
            if action != VoiceAction::PushToTalk
                && cx.active_window().is_some()
                && !suspended(action, cx)
            {
                return;
            }
            crate::screens::voice::global_key(action, edge, cx);
        }
        Event::Registered(generation, registrations) => {
            if !on(cx)
                || state(cx).is_none_or(|s| s.backend.is_none() || s.generation != generation)
            {
                return;
            }
            let no_portal = !registrations.is_empty()
                && registrations
                    .iter()
                    .all(|(_, r)| *r == Registration::Unsupported(Unsupported::NoPortal));
            if no_portal {
                unavailable(Unsupported::NoPortal, cx);
                return;
            }
            let held = ptt_system_wide(cx);
            let before = registration(VoiceAction::PushToTalk, cx);
            let s = cx.default_global::<GlobalKeys>();
            s.registrations = registrations;
            log_outcome(&s.registrations);
            sync_suspended(cx);
            // Review I2: push to talk stopped working outside the window (the observer ended), or has another trigger now:
            // nothing may stay held.
            if held && registration(VoiceAction::PushToTalk, cx) != before {
                crate::screens::voice::release_all_ptt(cx);
            }
            cx.refresh_windows();
        }
        Event::Support(support) => {
            let s = cx.default_global::<GlobalKeys>();
            s.probing = false;
            match support {
                Err(why) => unavailable(why, cx),
                Ok(()) => s.support = Some(Ok(())),
            }
            cx.refresh_windows();
        }
    }
}

/// The session turned out to have no system-wide shortcuts (`why`): the switch shows off and disabled with the reason
/// (review M1: never a disabled switch stuck on). The device's choice is kept, for a session that has them.
fn unavailable(why: Unsupported, cx: &mut App) {
    stop(cx);
    let s = cx.default_global::<GlobalKeys>();
    s.support = Some(Err(why));
    s.on = false;
    log::info!("global_keys: unsupported");
    cx.refresh_windows();
}

/// The outcome code of a registration, for the log (never a key).
fn log_outcome(registrations: &[(VoiceAction, Registration)]) {
    let code = if registrations
        .iter()
        .any(|(_, r)| matches!(r, Registration::NeedsPermission))
    {
        "waiting"
    } else if registrations
        .iter()
        .all(|(_, r)| matches!(r, Registration::Active | Registration::Assigned { .. }))
    {
        "registered"
    } else if registrations
        .iter()
        .any(|(_, r)| *r == Registration::Unsupported(Unsupported::PortalRefused))
    {
        "refused"
    } else {
        "unsupported"
    };
    log::info!("global_keys: {code}");
}

/// The tests' backend: `factory` makes it, and `support` is the session's.
#[cfg(any(test, feature = "test-hooks"))]
pub fn use_backend(factory: Factory, support: Result<(), Unsupported>, cx: &mut App) {
    let s = cx.default_global::<GlobalKeys>();
    s.factory = Some((factory, support));
    s.support = Some(support);
}

/// Whether the switch is on.
pub fn on(cx: &App) -> bool {
    state(cx).is_some_and(|s| s.on)
}

/// Whether this session can have system-wide shortcuts: `Some(Err(reason))` disables the switch with the reason; `None`
/// while the portal is being probed.
pub fn support(cx: &App) -> Option<Result<(), Unsupported>> {
    match state(cx) {
        Some(s) if s.factory.is_some() || s.support.is_some() => s.support,
        _ => session_support(cx),
    }
}

/// Finds out, once per app, whether this session can have system-wide shortcuts (Settings -> Keyboard opens). On Wayland
/// the portal is probed off the UI thread; the answer comes back as [`Event::Support`].
pub fn probe(cx: &mut App) {
    if support(cx).is_some() || state(cx).is_some_and(|s| s.probing) {
        return;
    }
    let _tx = events(cx);
    cx.default_global::<GlobalKeys>().probing = true;
    #[cfg(target_os = "linux")]
    portal::probe(_tx);
}

/// The registration of `action` now (none: the switch is off, or the action has no key).
pub fn registration(action: VoiceAction, cx: &App) -> Option<Registration> {
    state(cx)
        .filter(|s| s.on)?
        .registrations
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, r)| r.clone())
}

/// The registration now: an answer about it carries this [`Generation`].
pub fn generation(cx: &App) -> Generation {
    state(cx).map_or(0, |s| s.generation)
}

/// Whether `action`'s in-window binding is suspended (fix round 1c): the portal owns mute or deafen (the system assigned
/// it a trigger), and its edge acts whatever has the focus, so the window's own binding is left out of the keymap and one
/// press toggles once, whether or not the compositor also lets the key reach the window.
pub fn suspended(action: VoiceAction, cx: &App) -> bool {
    state(cx).is_some_and(|s| s.suspended.contains(&action))
}

/// Brings the suspended in-window bindings in line with the registrations now: rebinds (the T13 path,
/// `crate::keys::rebind_all`) only when the set changed. Every end (the portal refused or ended, the switch off, no
/// window) leaves no assigned registration, so the bindings come back.
fn sync_suspended(cx: &mut App) {
    let next: Vec<VoiceAction> = state(cx)
        .filter(|s| s.on)
        .map(|s| {
            s.registrations
                .iter()
                .filter(|(a, r)| {
                    *a != VoiceAction::PushToTalk
                        && matches!(r, Registration::Assigned { trigger } if !trigger.trim().is_empty())
                })
                .map(|(a, _)| *a)
                .collect()
        })
        .unwrap_or_default();
    if state(cx).map_or(next.is_empty(), |s| s.suspended == next) {
        return;
    }
    cx.default_global::<GlobalKeys>().suspended = next;
    crate::keys::rebind_all(cx);
}

/// Whether push to talk works in other apps now: the switch is on and its shortcut registered. Then losing the window's
/// focus does not let go of it.
pub fn ptt_system_wide(cx: &App) -> bool {
    match registration(VoiceAction::PushToTalk, cx) {
        Some(Registration::Active) => true,
        // A trigger the person cleared in the system's settings works nowhere.
        Some(Registration::Assigned { trigger }) => !trigger.trim().is_empty(),
        _ => false,
    }
}

/// The keys system-wide shortcuts register: the device's mute and deafen, and push to talk's from the window in a call
/// (else any window with one). `None` while no window is open: the observer runs only while it can act (review I3; a
/// call never outlives its window, `screens::voice::window_closed`).
fn wanted_keys(cx: &App) -> Option<VoiceKeys> {
    crate::screens::voice::has_windows(cx).then(|| VoiceKeys {
        ptt: crate::screens::voice::global_ptt_chord(cx),
        ..crate::screens::voice::keys::bound(cx)
    })
}

/// Registers `keys` with this session's backend (made on first use) and answers each action's registration. Events then
/// reach the UI thread over the channel. Registering again lets go of a held push to talk first: the new registration
/// does not know the key is down, so its release would never be seen (review I2).
pub fn start(cx: &mut App, keys: &VoiceKeys) -> Vec<(VoiceAction, Registration)> {
    let tx = events(cx);
    if state(cx).is_some_and(|s| s.registered.is_some()) {
        crate::screens::voice::release_all_ptt(cx);
    }
    if state(cx).is_none_or(|s| s.backend.is_none()) {
        let device = crate::screens::voice::keys::device(cx);
        let backend = match state(cx).and_then(|s| s.factory.clone()) {
            Some((factory, _)) => factory(tx, device, cx),
            None => backend_for_this_session(tx, device, cx),
        };
        let s = cx.default_global::<GlobalKeys>();
        s.backend = Some(backend);
    }
    let s = cx.default_global::<GlobalKeys>();
    s.generation += 1;
    let generation = s.generation;
    let registrations = s
        .backend
        .as_mut()
        .map(|b| b.register(keys, generation))
        .unwrap_or_default();
    s.registered = Some(keys.clone());
    s.registrations = registrations.clone();
    log_outcome(&registrations);
    sync_suspended(cx);
    registrations
}

/// Lets go of the backend: nothing is observed any more. A push to talk the backend held is let go: its release will
/// not be seen (review I2).
fn stop(cx: &mut App) {
    if let Some(s) = cx.try_global::<GlobalKeys>()
        && s.backend.is_none()
        && s.registered.is_none()
    {
        return;
    }
    let s = cx.default_global::<GlobalKeys>();
    if let Some(mut backend) = s.backend.take() {
        backend.clear();
    }
    s.registered = None;
    s.registrations.clear();
    crate::screens::voice::release_all_ptt(cx);
    sync_suspended(cx);
}

/// Turns the switch on or off: kept in the device's prefs, and the backend registers or lets go. A session without
/// support keeps it off.
pub fn set_enabled(on: bool, cx: &mut App) {
    if on && matches!(support(cx), Some(Err(_))) {
        return;
    }
    if let Some(device) = crate::screens::voice::keys::device(cx)
        && let Err(e) = GlobalKeysPrefs::set_on(&device, on)
    {
        log::warn!("global_keys: the switch was not saved ({})", e.code());
    }
    cx.default_global::<GlobalKeys>().on = on;
    if on {
        refresh(cx);
    } else {
        stop(cx);
    }
    cx.refresh_windows();
}

/// The device's prefs are read (the app's first window): the switch as the person left it.
pub fn use_device(device: &Prefs, cx: &mut App) {
    if GlobalKeysPrefs::on(device) && !on(cx) {
        set_enabled(true, cx);
    }
}

/// The voice keys or the windows changed (a rebind, push to talk's key, the call's window, a window opened or closed):
/// registers again when the switch is on and the keys differ from the ones registered; stops observing while no window
/// is open (review I3), and starts again when one opens.
pub fn refresh(cx: &mut App) {
    if !on(cx) {
        return;
    }
    let Some(keys) = wanted_keys(cx) else {
        stop(cx);
        return;
    };
    if state(cx).is_some_and(|s| s.registered.as_ref() == Some(&keys)) {
        return;
    }
    start(cx, &keys);
    cx.refresh_windows();
}

// ---- the chord matcher (X11) --------------------------------------------------------------------------------------

/// A modifier, as an observer tells it from its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Cmd,
    AltGr,
}

/// The modifier a keysym is, if any (`Shift_L` .. `Hyper_R`, `ISO_Level3_Shift`, `Mode_switch`).
// X11's (the observer and the tests); Windows and macOS tell their own codes' modifiers.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn modifier_of(keysym: u32) -> Option<Modifier> {
    Some(match keysym {
        0xffe1 | 0xffe2 => Modifier::Shift,
        0xffe3 | 0xffe4 => Modifier::Ctrl,
        0xffe7..=0xffea => Modifier::Alt,
        0xffeb..=0xffee => Modifier::Cmd,
        0xfe03 | 0xff7e => Modifier::AltGr,
        _ => return None,
    })
}

fn needs(m: HeldModifiers, modifier: Modifier) -> bool {
    match modifier {
        Modifier::Ctrl => m.ctrl,
        Modifier::Alt => m.alt,
        Modifier::Shift => m.shift,
        Modifier::Cmd => m.meta,
        Modifier::AltGr => m.altgr,
    }
}

/// Compares key events (key code, keysym, down or up) with the three bound chords and yields `(action, Edge)` for them
/// only; every other key is dropped where it is compared. The keysym is X11's; another platform's observer gives its
/// own key value in its place and says how its chords' keys and modifiers read in it ([`Matcher::with`]: Windows'
/// virtual-key codes, macOS's virtual key codes). Held modifiers are tracked by key code (left and right apart),
/// a key that is already down (auto-repeat) presses nothing again, and an action is released when its key comes up or
/// the last key of a modifier it needs does. On macOS mute and deafen match their Ctrl/Cmd twin as well, as the
/// in-window keymap binds both; X11 and Windows do not (`twins`, review M2 and Task 15 M1: Super+Shift+M and Win+Shift+M
/// are the window manager's and Windows' own chords).
pub struct Matcher {
    chords: Vec<(VoiceAction, HeldModifiers, u32)>,
    /// The bound actions without a chord on the layout, and why: none of their chords' keys is on it (spec §4,
    /// [`Unsupported::NotOnLayout`]), or a chord bound by character takes the key ([`Unsupported::TakenOnLayout`]).
    unmapped: Vec<(VoiceAction, Unsupported)>,
    held: Vec<(u32, Modifier)>,
    /// The codes of chord keys that are down (whatever the modifiers).
    down: Vec<u32>,
    active: Vec<(VoiceAction, u32, HeldModifiers)>,
    /// The modifier a key value is ([`modifier_of`] for X11's keysyms).
    modifier_of: fn(u32) -> Option<Modifier>,
    /// Whether mute and deafen match their Ctrl/Cmd twin too (macOS).
    twins: bool,
}

/// Where a US (ANSI) keyboard has a character (spec §4, Jonas 2026-12-01 "Fall back to key position"): a chord whose
/// character the layout in use does not type without modifiers is matched at this key, so Ctrl+Shift+M works on a
/// Russian or Greek layout and Ctrl+1 on AZERTY. `scan` is the PC set-1 scan code: Windows maps it to the layout's
/// virtual-key code, and X11's XKB key code is the evdev code plus 8, which equals the scan code for these keys. `kvk`
/// is macOS's `kVK_ANSI_*` code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UsKey {
    pub scan: u32,
    pub kvk: u32,
}

/// The 47 characters a US keyboard types without modifiers: `(character, scan code, kVK)`.
pub(super) const US_KEYS: [(char, u32, u32); 47] = [
    ('1', 0x02, 0x12),
    ('2', 0x03, 0x13),
    ('3', 0x04, 0x14),
    ('4', 0x05, 0x15),
    ('5', 0x06, 0x17),
    ('6', 0x07, 0x16),
    ('7', 0x08, 0x1A),
    ('8', 0x09, 0x1C),
    ('9', 0x0A, 0x19),
    ('0', 0x0B, 0x1D),
    ('-', 0x0C, 0x1B),
    ('=', 0x0D, 0x18),
    ('q', 0x10, 0x0C),
    ('w', 0x11, 0x0D),
    ('e', 0x12, 0x0E),
    ('r', 0x13, 0x0F),
    ('t', 0x14, 0x11),
    ('y', 0x15, 0x10),
    ('u', 0x16, 0x20),
    ('i', 0x17, 0x22),
    ('o', 0x18, 0x1F),
    ('p', 0x19, 0x23),
    ('[', 0x1A, 0x21),
    (']', 0x1B, 0x1E),
    ('a', 0x1E, 0x00),
    ('s', 0x1F, 0x01),
    ('d', 0x20, 0x02),
    ('f', 0x21, 0x03),
    ('g', 0x22, 0x05),
    ('h', 0x23, 0x04),
    ('j', 0x24, 0x26),
    ('k', 0x25, 0x28),
    ('l', 0x26, 0x25),
    (';', 0x27, 0x29),
    ('\'', 0x28, 0x27),
    ('`', 0x29, 0x32),
    ('\\', 0x2B, 0x2A),
    ('z', 0x2C, 0x06),
    ('x', 0x2D, 0x07),
    ('c', 0x2E, 0x08),
    ('v', 0x2F, 0x09),
    ('b', 0x30, 0x0B),
    ('n', 0x31, 0x2D),
    ('m', 0x32, 0x2E),
    (',', 0x33, 0x2B),
    ('.', 0x34, 0x2F),
    ('/', 0x35, 0x2C),
];

/// The US key of a chord's key (GPUI's lower-case name): `None` for a named key or a character a US keyboard does not
/// type without modifiers.
pub(super) fn us_key(key: &str) -> Option<UsKey> {
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    US_KEYS
        .iter()
        .find(|(k, _, _)| *k == c)
        .map(|(_, scan, kvk)| UsKey {
            scan: *scan,
            kvk: *kvk,
        })
}

/// Sends `now` as the bound actions' registrations when it differs from what was answered last (`answered`), as every
/// observer does after starting and after a relayout; false when the app is gone (its end of the channel is).
#[cfg_attr(
    not(any(test, target_os = "linux", target_os = "windows", target_os = "macos")),
    allow(dead_code)
)]
pub(super) fn answer(
    now: Vec<(VoiceAction, Registration)>,
    answered: &mut Vec<(VoiceAction, Registration)>,
    generation: Generation,
    events: &Events,
) -> bool {
    if now == *answered {
        return true;
    }
    if events
        .send(Event::Registered(generation, now.clone()))
        .is_err()
    {
        return false;
    }
    *answered = now;
    true
}

/// Where the layout seam found a chord's key: a key that types its character (or a named key's fixed code), or the
/// character's US key, the fallback (Jonas 2026-12-01). A plain `u32` is the former.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyAt {
    Char(u32),
    Us(u32),
}

impl KeyAt {
    pub(super) fn code(self) -> u32 {
        match self {
            Self::Char(code) | Self::Us(code) => code,
        }
    }
}

impl From<u32> for KeyAt {
    fn from(code: u32) -> Self {
        Self::Char(code)
    }
}

/// The chords of `keys` as `key_of` reads their keys, and the bound actions left without a chord, with why.
type Chords = (
    Vec<(VoiceAction, HeldModifiers, u32)>,
    Vec<(VoiceAction, Unsupported)>,
);

fn map_chords<K: Into<KeyAt>>(
    keys: &VoiceKeys,
    key_of: impl Fn(&str) -> Option<K>,
    twins: bool,
) -> Chords {
    let mut found: Vec<(VoiceAction, HeldModifiers, KeyAt)> = Vec::new();
    let mut bound = Vec::new();
    for (action, keystroke) in bound_actions(keys) {
        // A chord that does not parse is no key at all (never stored by the capture), not a layout's.
        let Some(chord) = Chord::parse(keystroke) else {
            continue;
        };
        bound.push(action);
        let twin = if action == VoiceAction::PushToTalk || !twins {
            None
        } else {
            chord.twin()
        };
        for c in std::iter::once(chord).chain(twin) {
            if let Some(at) = key_of(&c.key) {
                let m = HeldModifiers {
                    ctrl: c.ctrl,
                    alt: c.alt,
                    meta: c.cmd,
                    shift: c.shift,
                    altgr: false,
                };
                found.push((action, m, at.into()));
            }
        }
    }
    // Fix round 2 of the Task 7 review: a chord at a character's US key (the fallback) on the same key and modifiers as
    // a chord matched by character is dropped, so the by-character binding wins and one press never fires two actions.
    let by_character = |m: HeldModifiers, code: u32| {
        found
            .iter()
            .any(|(_, cm, at)| *cm == m && *at == KeyAt::Char(code))
    };
    let chords: Vec<(VoiceAction, HeldModifiers, u32)> = found
        .iter()
        .filter(|(_, m, at)| match at {
            KeyAt::Char(_) => true,
            KeyAt::Us(code) => !by_character(*m, *code),
        })
        .map(|(action, m, at)| (*action, *m, at.code()))
        .collect();
    // Final review M4 (Jonas 2026-12-01 "New line for collisions"): an action left without a chord because a fallback
    // of its was dropped that way says another shortcut takes the key, not that the key is missing.
    let unmapped = bound
        .into_iter()
        .filter(|action| !chords.iter().any(|(a, _, _)| a == action))
        .map(|action| {
            let taken = found.iter().any(|(a, m, at)| {
                *a == action && matches!(at, KeyAt::Us(code) if by_character(*m, *code))
            });
            let why = if taken {
                Unsupported::TakenOnLayout
            } else {
                Unsupported::NotOnLayout
            };
            (action, why)
        })
        .collect();
    (chords, unmapped)
}

impl Matcher {
    /// The matcher of X11's keysyms on any layout (every character a keysym), without the Super twin of mute and deafen
    /// (review M2). The X11 observer reads the layout in use instead (`x11::key_of`).
    #[cfg(test)]
    pub fn new(keys: &VoiceKeys) -> Self {
        Self::with(
            keys,
            |key| keysym(key).map(|(value, _)| value),
            modifier_of,
            false,
        )
    }

    /// The matcher of another key value: `key_of` reads a chord's key (GPUI's name) as it, `modifier_of` tells a
    /// modifier's. `key_of` is the layout seam (spec §4): each backend builds it from the layout in use, and a key it does
    /// not read leaves its action [`Matcher::unmapped`]. Its lists are made with room to spare, so feeding it a key
    /// allocates nothing (the Windows hook and the macOS tap call it in their callbacks).
    pub(super) fn with<K: Into<KeyAt>>(
        keys: &VoiceKeys,
        key_of: impl Fn(&str) -> Option<K>,
        modifier_of: fn(u32) -> Option<Modifier>,
        twins: bool,
    ) -> Self {
        let (chords, unmapped) = map_chords(keys, key_of, twins);
        Self {
            chords,
            unmapped,
            held: Vec::with_capacity(16),
            down: Vec::with_capacity(8),
            active: Vec::with_capacity(VoiceAction::ALL.len()),
            modifier_of,
            twins,
        }
    }

    /// The bound actions none of whose chords' keys the layout has: their rows say the key is not on the layout.
    // The backends answer through `registrations`; the tests read it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn unmapped(&self) -> Vec<VoiceAction> {
        self.unmapped.iter().map(|(a, _)| *a).collect()
    }

    /// The layout changed: the chords of `keys` are read again through `key_of` (the new layout's). Every action pressed
    /// is released into `out` (Review Focus 4: a push to talk held across the switch never keeps the microphone open,
    /// whether its key moved, went or stayed); held modifiers stay known, so the next chord still matches. Keys that are
    /// down stay known too, so a held key's auto-repeat presses nothing.
    pub(super) fn relayout<K: Into<KeyAt>>(
        &mut self,
        keys: &VoiceKeys,
        key_of: impl Fn(&str) -> Option<K>,
        out: &mut Vec<(VoiceAction, Edge)>,
    ) {
        out.extend(self.active.drain(..).map(|(a, _, _)| (a, Edge::Released)));
        (self.chords, self.unmapped) = map_chords(keys, key_of, self.twins);
    }

    /// Each of the `bound` actions' registration on the layout in use: [`Registration::Active`],
    /// [`Unsupported::NotOnLayout`] where its key is not on the layout, or [`Unsupported::TakenOnLayout`] where a chord
    /// bound by character takes it. A backend sends it as [`Event::Registered`] after a relayout.
    pub(super) fn registrations(&self, bound: &[VoiceAction]) -> Vec<(VoiceAction, Registration)> {
        bound
            .iter()
            .map(|a| {
                let r = match self.unmapped.iter().find(|(u, _)| u == a) {
                    Some((_, why)) => Registration::Unsupported(*why),
                    None => Registration::Active,
                };
                (*a, r)
            })
            .collect()
    }

    fn modifiers(&self) -> HeldModifiers {
        let has = |m| self.held.iter().any(|(_, h)| *h == m);
        HeldModifiers {
            ctrl: has(Modifier::Ctrl),
            alt: has(Modifier::Alt),
            meta: has(Modifier::Cmd),
            shift: has(Modifier::Shift),
            altgr: has(Modifier::AltGr),
        }
    }

    /// Whether `keysym` is a bound chord's key (the Windows hook and the macOS tap resync before one is fed).
    #[cfg_attr(
        not(any(test, target_os = "windows", target_os = "macos")),
        allow(dead_code)
    )]
    pub(super) fn is_chord_key(&self, keysym: u32) -> bool {
        self.chords.iter().any(|(_, _, ks)| *ks == keysym)
    }

    /// Brings the matcher in line with the keys that are down now (`is_down`, by key code; Task 15 review I2): an
    /// observer misses some key-ups (Windows' secure desktop after Win+L or Ctrl+Alt+Del, an elevated window's keys,
    /// a macOS tap that was off for a moment). Held modifiers and chord keys that are up are forgotten, and every action
    /// whose key or a modifier it needs is up is released. Nothing is allocated.
    pub(super) fn resync(
        &mut self,
        is_down: impl Fn(u32) -> bool,
        out: &mut Vec<(VoiceAction, Edge)>,
    ) {
        self.held.retain(|(code, _)| is_down(*code));
        self.down.retain(|code| is_down(*code));
        let now = self.modifiers();
        let modifiers = [
            Modifier::Ctrl,
            Modifier::Alt,
            Modifier::Shift,
            Modifier::Cmd,
            Modifier::AltGr,
        ];
        self.active.retain(|(action, code, m)| {
            let release = !is_down(*code)
                || modifiers
                    .iter()
                    .any(|modifier| needs(*m, *modifier) && !needs(now, *modifier));
            if release {
                out.push((*action, Edge::Released));
            }
            !release
        });
    }

    /// The observer ends: every action still pressed is released (review I2: no push to talk left held).
    pub fn release_all(&mut self, out: &mut Vec<(VoiceAction, Edge)>) {
        out.extend(self.active.drain(..).map(|(a, _, _)| (a, Edge::Released)));
        self.down.clear();
        self.held.clear();
    }

    /// One key event (`repeat`: the server marks it as auto-repeat); the bound actions it presses or releases are pushed
    /// to `out`.
    pub fn feed(
        &mut self,
        code: u32,
        keysym: u32,
        down: bool,
        repeat: bool,
        out: &mut Vec<(VoiceAction, Edge)>,
    ) {
        if let Some(modifier) = (self.modifier_of)(keysym) {
            if down {
                if !self.held.iter().any(|(c, _)| *c == code) {
                    self.held.push((code, modifier));
                }
                return;
            }
            self.held.retain(|(c, _)| *c != code);
            if self.held.iter().any(|(_, m)| *m == modifier) {
                return;
            }
            self.active.retain(|(action, _, m)| {
                let release = needs(*m, modifier);
                if release {
                    out.push((*action, Edge::Released));
                }
                !release
            });
            return;
        }
        if !down {
            // Forgotten whatever it reads as now: a relayout may have made a key that was down no chord's key.
            self.down.retain(|c| *c != code);
        }
        // Only a chord's key is remembered as down, and only by its code: every other key is dropped here.
        if !self.chords.iter().any(|(_, _, ks)| *ks == keysym) {
            return;
        }
        if !down {
            self.active.retain(|(action, c, _)| {
                let release = *c == code;
                if release {
                    out.push((*action, Edge::Released));
                }
                !release
            });
            return;
        }
        // Review M4: a key already down (held before its modifiers, its auto-repeat) or one the server marks as a repeat
        // (held when the observer started) is no new press.
        if repeat || self.down.contains(&code) {
            return;
        }
        self.down.push(code);
        let now = self.modifiers();
        for (action, m, ks) in &self.chords {
            if *ks == keysym && *m == now && !self.active.iter().any(|(a, _, _)| a == action) {
                self.active.push((*action, code, *m));
                out.push((*action, Edge::Pressed));
            }
        }
    }
}

// ---- keysyms and the portal's triggers ----------------------------------------------------------------------------

/// The named keys of a chord (GPUI's names, `ptt::NAMED_KEYS`) as xkb keysyms: value and name.
const NAMED: [(&str, u32, &str); 24] = [
    ("space", 0x0020, "space"),
    ("enter", 0xff0d, "Return"),
    ("tab", 0xff09, "Tab"),
    ("escape", 0xff1b, "Escape"),
    ("backspace", 0xff08, "BackSpace"),
    ("delete", 0xffff, "Delete"),
    ("insert", 0xff63, "Insert"),
    ("home", 0xff50, "Home"),
    ("end", 0xff57, "End"),
    ("pageup", 0xff55, "Page_Up"),
    ("pagedown", 0xff56, "Page_Down"),
    ("up", 0xff52, "Up"),
    ("down", 0xff54, "Down"),
    ("left", 0xff51, "Left"),
    ("right", 0xff53, "Right"),
    ("pause", 0xff13, "Pause"),
    ("break", 0xff6b, "Break"),
    ("scrolllock", 0xff14, "Scroll_Lock"),
    ("printscreen", 0xff61, "Print"),
    ("menu", 0xff67, "Menu"),
    ("help", 0xff6a, "Help"),
    ("clear", 0xff0b, "Clear"),
    ("select", 0xff60, "Select"),
    ("execute", 0xff62, "Execute"),
];

/// ASCII punctuation as xkb names it (the keysym is the character's code).
const PUNCTUATION: [(char, &str); 32] = [
    ('!', "exclam"),
    ('"', "quotedbl"),
    ('#', "numbersign"),
    ('$', "dollar"),
    ('%', "percent"),
    ('&', "ampersand"),
    ('\'', "apostrophe"),
    ('(', "parenleft"),
    (')', "parenright"),
    ('*', "asterisk"),
    ('+', "plus"),
    (',', "comma"),
    ('-', "minus"),
    ('.', "period"),
    ('/', "slash"),
    (':', "colon"),
    (';', "semicolon"),
    ('<', "less"),
    ('=', "equal"),
    ('>', "greater"),
    ('?', "question"),
    ('@', "at"),
    ('[', "bracketleft"),
    ('\\', "backslash"),
    (']', "bracketright"),
    ('^', "asciicircum"),
    ('_', "underscore"),
    ('`', "grave"),
    ('{', "braceleft"),
    ('|', "bar"),
    ('}', "braceright"),
    ('~', "asciitilde"),
];

/// A chord's key (GPUI's lower-case name) as an xkb keysym: its value (what X11 reports) and its name (what the
/// shortcuts spec and xkb_keysym_from_name read).
pub fn keysym(key: &str) -> Option<(u32, String)> {
    if let Some((_, value, name)) = NAMED.iter().find(|(k, _, _)| *k == key) {
        return Some((*value, (*name).to_owned()));
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=35).contains(n))
    {
        return Some((0xffbe + n - 1, format!("F{n}")));
    }
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    if c.is_ascii_alphanumeric() {
        let c = c.to_ascii_lowercase();
        return Some((u32::from(c), c.to_string()));
    }
    if let Some((_, name)) = PUNCTUATION.iter().find(|(p, _)| *p == c) {
        return Some((u32::from(c), (*name).to_owned()));
    }
    let code = u32::from(c);
    // Latin-1 keysyms are the code point; every other character is 0x01000000 + its code point (xkbcommon's `U+XXXX`).
    let value = if (0xa0..=0xff).contains(&code) {
        code
    } else {
        0x0100_0000 | code
    };
    Some((value, format!("U{code:04X}")))
}

/// A GPUI keystroke (`ctrl-shift-m`) as the shortcuts spec's trigger (`CTRL+SHIFT+m`), the portal's `preferred_trigger`.
///
/// KDE's portal reads it as it is: `xdg-desktop-portal-kde` parses `preferred_trigger` with `XdgShortcut::parse`
/// (src/xdgshortcut.cpp, used by src/globalshortcuts.cpp's BindShortcuts since the portal's first version, 2022-11-30):
/// `+`-separated, the modifier names `SHIFT`, `CTRL`, `ALT`, `LOGO`, `NUM` and `CAPS` matched upper case only, and the last
/// part's leading `[\w\d_]+` looked up with `xkb_keysym_from_name` (`XKB_KEYSYM_CASE_INSENSITIVE`). So KDE's form is the
/// spec's, with the key always an xkb keysym name made of word characters (`minus`, `slash`, `Page_Up`), never the
/// character itself.
pub fn portal_trigger(keystroke: &str) -> Option<String> {
    let chord = Chord::parse(keystroke)?;
    let (_, key) = keysym(&chord.key)?;
    let mut out = String::new();
    for (held, name) in [
        (chord.ctrl, "CTRL+"),
        (chord.alt, "ALT+"),
        (chord.shift, "SHIFT+"),
        (chord.cmd, "LOGO+"),
    ] {
        if held {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

/// The portal's id of an action.
pub fn shortcut_id(action: VoiceAction) -> &'static str {
    match action {
        VoiceAction::Mute => "mute",
        VoiceAction::Deafen => "deafen",
        VoiceAction::PushToTalk => "push-to-talk",
    }
}

/// The action of a portal shortcut id.
pub fn action_of(id: &str) -> Option<VoiceAction> {
    VoiceAction::ALL.into_iter().find(|a| shortcut_id(*a) == id)
}

/// The shortcuts `keys` binds through the portal: each action's id and preferred trigger.
pub fn portal_shortcuts(keys: &VoiceKeys) -> Vec<(VoiceAction, String)> {
    bound_actions(keys)
        .filter_map(|(a, k)| portal_trigger(k).map(|t| (a, t)))
        .collect()
}

/// The bound set as the device keeps it ([`GlobalKeysPrefs::BOUND`]): `mute=CTRL+SHIFT+m;deafen=CTRL+SHIFT+d`.
pub fn bound_set(shortcuts: &[(VoiceAction, String)]) -> String {
    shortcuts
        .iter()
        .map(|(a, t)| format!("{}={t}", shortcut_id(*a)))
        .collect::<Vec<_>>()
        .join(";")
}

/// Whether the portal must bind (and show its dialog): the set to bind is not the one the device bound last, or the
/// session does not list every shortcut of it (the system forgot them).
pub fn needs_bind(stored: Option<&str>, wanted: &[(VoiceAction, String)], listed: &[&str]) -> bool {
    stored != Some(bound_set(wanted).as_str())
        || wanted
            .iter()
            .any(|(a, _)| !listed.contains(&shortcut_id(*a)))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn keys(ptt: Option<&str>) -> VoiceKeys {
        VoiceKeys {
            ptt: ptt.map(str::to_owned),
            ..VoiceKeys::default()
        }
    }

    // Keysyms and key codes of a test keyboard (the codes are arbitrary; the matcher only compares them).
    const CTRL_L: (u32, u32) = (37, 0xffe3);
    const CTRL_R: (u32, u32) = (105, 0xffe4);
    const SHIFT_L: (u32, u32) = (50, 0xffe1);
    const ALT_L: (u32, u32) = (64, 0xffe9);
    const ALTGR: (u32, u32) = (108, 0xfe03);
    const SUPER_L: (u32, u32) = (133, 0xffeb);
    const M: (u32, u32) = (58, 0x6d);
    const D: (u32, u32) = (40, 0x64);
    const A: (u32, u32) = (38, 0x61);
    const F13: (u32, u32) = (191, 0xffca);

    fn feed(m: &mut Matcher, key: (u32, u32), down: bool) -> Vec<(VoiceAction, Edge)> {
        let mut out = Vec::new();
        m.feed(key.0, key.1, down, false, &mut out);
        out
    }

    /// Jonas 2026-12-01: the US keys every backend falls back to. Each character has its own key, in every column, and
    /// a named key or a character a US keyboard lacks has none.
    #[test]
    fn every_us_character_has_its_own_key() {
        assert_eq!(
            us_key("m"),
            Some(UsKey {
                scan: 0x32,
                kvk: 0x2E
            })
        );
        assert_eq!(
            us_key("1"),
            Some(UsKey {
                scan: 0x02,
                kvk: 0x12
            })
        );
        assert_eq!(
            us_key("/"),
            Some(UsKey {
                scan: 0x35,
                kvk: 0x2C
            })
        );
        assert_eq!(us_key("å"), None);
        assert_eq!(us_key("space"), None);
        assert_eq!(us_key("f13"), None);
        for column in [|k: UsKey| k.scan, |k: UsKey| k.kvk] {
            let mut codes: Vec<u32> = US_KEYS
                .iter()
                .map(|(c, _, _)| us_key(&c.to_string()).map_or(u32::MAX, column))
                .collect();
            assert!(codes.iter().all(|c| *c != u32::MAX));
            codes.sort_unstable();
            codes.dedup();
            assert_eq!(codes.len(), US_KEYS.len());
        }
    }

    /// Task 7 review, fix round 2: a fallback chord on the same key and modifiers as a chord matched by character is
    /// dropped, so the by-character binding wins and one press never fires two actions (AZERTY: mute `ctrl-1` at the
    /// US 1 key, deafen `ctrl-&` typed by that key). Mute has no chord left, so it is not on the layout.
    #[test]
    fn a_fallback_never_shadows_a_chord_matched_by_character() {
        use VoiceAction::{Deafen, Mute};
        let keys = VoiceKeys {
            mute: "ctrl-1".into(),
            deafen: "ctrl-&".into(),
            ptt: None,
        };
        let azerty = |k: &str| match k {
            "1" => Some(KeyAt::Us(10)),
            "&" => Some(KeyAt::Char(10)),
            _ => None,
        };
        let mut m = Matcher::with(&keys, azerty, modifier_of, false);
        assert_eq!(m.unmapped(), [Mute]);
        // Final review M4: the key is on the layout, another shortcut takes it.
        assert_eq!(
            m.registrations(&[Mute, Deafen]),
            [
                (Mute, Registration::Unsupported(Unsupported::TakenOnLayout)),
                (Deafen, Registration::Active),
            ]
        );
        let mut out = Vec::new();
        m.feed(CTRL_L.0, CTRL_L.1, true, false, &mut out);
        m.feed(10, 10, true, false, &mut out);
        assert_eq!(out, [(Deafen, Edge::Pressed)]);
        // With other modifiers the fallback is no one's: it stays.
        let keys = VoiceKeys {
            mute: "ctrl-shift-1".into(),
            ..keys
        };
        let m = Matcher::with(&keys, azerty, modifier_of, false);
        assert!(m.unmapped().is_empty());
    }

    /// Final review M4 (Jonas 2026-12-01 "New line for collisions"): a fallback dropped for a by-character chord is
    /// taken on the layout, a character the layout lacks is not on it, and both clear when the layout comes back to one
    /// that has every key free; going back to the colliding layout says so again.
    #[test]
    fn a_collision_is_taken_a_missing_key_is_not_on_the_layout_and_both_clear_on_relayout() {
        use VoiceAction::{Deafen, Mute, PushToTalk};
        let keys = VoiceKeys {
            mute: "ctrl-1".into(),
            deafen: "ctrl-&".into(),
            ptt: Some("ctrl-ö".into()),
        };
        let all = [Mute, Deafen, PushToTalk];
        let azerty = |k: &str| match k {
            "1" => Some(KeyAt::Us(10)),
            "&" => Some(KeyAt::Char(10)),
            _ => None,
        };
        let swedish = |k: &str| match k {
            "1" => Some(KeyAt::Char(10)),
            "&" => Some(KeyAt::Char(11)),
            "ö" => Some(KeyAt::Char(12)),
            _ => None,
        };
        let colliding = [
            (Mute, Registration::Unsupported(Unsupported::TakenOnLayout)),
            (Deafen, Registration::Active),
            (
                PushToTalk,
                Registration::Unsupported(Unsupported::NotOnLayout),
            ),
        ];
        let mut m = Matcher::with(&keys, azerty, modifier_of, false);
        assert_eq!(m.registrations(&all), colliding);
        let mut out = Vec::new();
        m.relayout(&keys, swedish, &mut out);
        assert!(m.unmapped().is_empty());
        assert!(
            m.registrations(&all)
                .iter()
                .all(|(_, r)| *r == Registration::Active)
        );
        m.relayout(&keys, azerty, &mut out);
        assert_eq!(m.registrations(&all), colliding);
        assert!(out.is_empty(), "nothing was pressed");
    }

    /// Minor 2 of the Task 7 review: one answer for every observer. The registrations are sent only when they changed,
    /// and a closed channel says the app is gone.
    #[test]
    fn registrations_are_answered_only_when_they_change() {
        use VoiceAction::{Mute, PushToTalk};
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let mut answered = vec![
            (Mute, Registration::Active),
            (PushToTalk, Registration::Active),
        ];
        let same = answered.clone();
        assert!(answer(same, &mut answered, 7, &events));
        assert!(received.try_recv().is_err(), "nothing changed");
        let off = vec![
            (Mute, Registration::Unsupported(Unsupported::NotOnLayout)),
            (PushToTalk, Registration::Active),
        ];
        assert!(answer(off.clone(), &mut answered, 7, &events));
        assert_eq!(
            received.try_recv().ok(),
            Some(Event::Registered(7, off.clone()))
        );
        assert_eq!(answered, off);
        drop(received);
        let back = vec![
            (Mute, Registration::Active),
            (PushToTalk, Registration::Active),
        ];
        assert!(!answer(back, &mut answered, 7, &events), "the app is gone");
    }

    /// D4: the pure matcher yields `(action, Edge)` for the three bound chords only, ignores every other key and
    /// auto-repeat, and releases push to talk when its key or a modifier it needs comes up.
    #[test]
    fn a_chord_matcher_reports_only_bound_chords() {
        use Edge::{Pressed, Released};
        use VoiceAction::{Deafen, Mute, PushToTalk};
        let mut m = Matcher::new(&keys(Some("ctrl-f13")));
        // A plain key and a key with the wrong modifiers: nothing.
        assert!(feed(&mut m, A, true).is_empty());
        assert!(feed(&mut m, A, false).is_empty());
        assert!(
            feed(&mut m, M, true).is_empty(),
            "m without the chord's modifiers"
        );
        assert!(feed(&mut m, M, false).is_empty());
        // Ctrl+Shift+M: mute, once however long it is held (auto-repeat), released when M comes up.
        assert!(feed(&mut m, CTRL_L, true).is_empty());
        assert!(feed(&mut m, SHIFT_L, true).is_empty());
        assert_eq!(feed(&mut m, M, true), [(Mute, Pressed)]);
        assert!(feed(&mut m, M, true).is_empty(), "auto-repeat");
        assert!(feed(&mut m, CTRL_L, true).is_empty(), "a modifier's repeat");
        assert_eq!(feed(&mut m, M, false), [(Mute, Released)]);
        // Ctrl+Shift+D with Alt too is not deafen; without it, it is.
        assert!(feed(&mut m, ALT_L, true).is_empty());
        assert!(feed(&mut m, D, true).is_empty());
        assert!(feed(&mut m, D, false).is_empty());
        assert!(feed(&mut m, ALT_L, false).is_empty());
        assert_eq!(feed(&mut m, D, true), [(Deafen, Pressed)]);
        assert_eq!(feed(&mut m, D, false), [(Deafen, Released)]);
        assert!(feed(&mut m, SHIFT_L, false).is_empty());
        // Ctrl+F13 is push to talk; its Ctrl let go (either Ctrl key, the last one) releases it before F13 comes up.
        assert_eq!(feed(&mut m, F13, true), [(PushToTalk, Pressed)]);
        assert!(feed(&mut m, F13, true).is_empty(), "auto-repeat");
        assert!(feed(&mut m, CTRL_R, true).is_empty());
        assert!(
            feed(&mut m, CTRL_L, false).is_empty(),
            "the other Ctrl still holds it"
        );
        assert_eq!(feed(&mut m, CTRL_R, false), [(PushToTalk, Released)]);
        assert!(feed(&mut m, F13, false).is_empty(), "released once");
        // Push to talk has no Cmd twin; F13 alone is nothing.
        assert!(feed(&mut m, F13, true).is_empty());
        assert!(feed(&mut m, F13, false).is_empty());
        assert!(feed(&mut m, SUPER_L, true).is_empty());
        assert!(feed(&mut m, F13, true).is_empty());
        assert!(feed(&mut m, F13, false).is_empty());
        // Review M2: X11 has no Super twin of mute and deafen system-wide (Super+Shift+M and Super+Shift+D are common
        // window-manager chords), as Windows has no Win twin; only macOS, where ⌘ is the platform key, keeps the twin.
        assert!(feed(&mut m, SHIFT_L, true).is_empty());
        assert!(
            feed(&mut m, M, true).is_empty(),
            "Super+Shift+M is not mute"
        );
        assert!(feed(&mut m, M, false).is_empty());
        assert!(
            feed(&mut m, D, true).is_empty(),
            "Super+Shift+D is not deafen"
        );
        assert!(feed(&mut m, D, false).is_empty());
        assert!(feed(&mut m, SUPER_L, false).is_empty());
        assert!(feed(&mut m, SHIFT_L, false).is_empty());
        // With AltGr held the chord types a character: nothing.
        assert!(feed(&mut m, CTRL_L, true).is_empty());
        assert!(feed(&mut m, ALTGR, true).is_empty());
        assert!(feed(&mut m, F13, true).is_empty());
        // Without push to talk's key, nothing binds it.
        let none = Matcher::new(&keys(None));
        assert!(none.chords.iter().all(|(a, _, _)| *a != PushToTalk));
    }

    /// Spec §4: a chord whose character the layout does not have is reported as not on the layout, not dropped.
    #[test]
    fn an_unmapped_chord_is_reported_not_dropped() {
        use VoiceAction::{Deafen, Mute, PushToTalk};
        let keys = VoiceKeys {
            mute: "ctrl-shift-ö".into(),
            deafen: VoiceKeys::DEFAULT_DEAFEN.into(),
            ptt: Some("ctrl-f13".into()),
        };
        // A layout table without 'ö' (Latin-1 0xf6).
        let no_o = |k: &str| keysym(k).map(|(v, _)| v).filter(|v| *v != 0xf6);
        let m = Matcher::with(&keys, no_o, modifier_of, false);
        assert_eq!(m.unmapped(), [Mute]);
        assert_eq!(
            m.registrations(&[Mute, Deafen, PushToTalk]),
            [
                (Mute, Registration::Unsupported(Unsupported::NotOnLayout)),
                (Deafen, Registration::Active),
                (PushToTalk, Registration::Active),
            ]
        );
        // On a layout that has it, nothing is unmapped.
        let all = Matcher::with(&keys, |k| keysym(k).map(|(v, _)| v), modifier_of, false);
        assert!(all.unmapped().is_empty());
    }

    /// Review Focus 4: a layout change while push to talk is held releases it (the microphone never stays open), and a
    /// held modifier stays known, so the next chord still matches. A key held across the change is not stuck as down.
    #[test]
    fn a_layout_change_releases_what_is_held() {
        use Edge::{Pressed, Released};
        use VoiceAction::{Mute, PushToTalk};
        let keys = keys(Some("ctrl-f13"));
        let full = |k: &str| keysym(k).map(|(v, _)| v);
        let no_f13 = |k: &str| keysym(k).map(|(v, _)| v).filter(|v| *v != F13.1);
        let mut m = Matcher::with(&keys, full, modifier_of, false);
        assert!(feed(&mut m, CTRL_L, true).is_empty());
        assert_eq!(feed(&mut m, F13, true), [(PushToTalk, Pressed)]);
        let mut out = Vec::new();
        m.relayout(&keys, no_f13, &mut out);
        assert_eq!(out, [(PushToTalk, Released)]);
        assert_eq!(m.unmapped(), [PushToTalk]);
        // F13 comes up on the new layout (no chord key there): nothing, and it is not left down.
        assert!(feed(&mut m, F13, false).is_empty());
        // Ctrl is still held: Ctrl+Shift+M is mute.
        assert!(feed(&mut m, SHIFT_L, true).is_empty());
        assert_eq!(feed(&mut m, M, true), [(Mute, Pressed)]);
        assert_eq!(feed(&mut m, M, false), [(Mute, Released)]);
        assert!(feed(&mut m, SHIFT_L, false).is_empty());
        // Back on a layout with F13: a new press of it is push to talk again.
        let mut out = Vec::new();
        m.relayout(&keys, full, &mut out);
        assert!(out.is_empty(), "nothing was pressed");
        assert!(m.unmapped().is_empty());
        assert_eq!(feed(&mut m, F13, true), [(PushToTalk, Pressed)]);
        assert_eq!(feed(&mut m, CTRL_L, false), [(PushToTalk, Released)]);
    }

    /// D7: "ctrl-shift-m" is the spec's `CTRL+SHIFT+m`, which is also what KDE's portal reads (see [`portal_trigger`]): the
    /// modifiers upper case, the key an xkb keysym name of word characters only.
    #[test]
    fn portal_trigger_maps_from_gpui_chord() {
        assert_eq!(
            portal_trigger("ctrl-shift-m").as_deref(),
            Some("CTRL+SHIFT+m")
        );
        assert_eq!(portal_trigger("cmd-f5").as_deref(), Some("LOGO+F5"));
        assert_eq!(
            portal_trigger("ctrl-alt-shift-cmd-pageup").as_deref(),
            Some("CTRL+ALT+SHIFT+LOGO+Page_Up")
        );
        assert_eq!(portal_trigger("ctrl--").as_deref(), Some("CTRL+minus"));
        assert_eq!(portal_trigger("ctrl-/").as_deref(), Some("CTRL+slash"));
        assert_eq!(portal_trigger("scrolllock").as_deref(), Some("Scroll_Lock"));
        assert_eq!(portal_trigger("insert").as_deref(), Some("Insert"));
        assert_eq!(portal_trigger("ctrl-space").as_deref(), Some("CTRL+space"));
        assert_eq!(portal_trigger("nonsense-key"), None);
        // KDE's XdgShortcut::parse, as written there: upper-case modifiers from its table, `+` between, the key's leading
        // word characters. Every trigger this client makes parses whole.
        let kde_parses = |t: &str| {
            let mut parts: Vec<&str> = t.split('+').collect();
            let key = parts.pop().unwrap_or_default();
            parts
                .iter()
                .all(|m| ["SHIFT", "CAPS", "CTRL", "ALT", "NUM", "LOGO"].contains(m))
                && !key.is_empty()
                && key.chars().all(|c| c.is_alphanumeric() || c == '_')
        };
        for chord in [
            "ctrl-shift-m",
            "ctrl-alt-f9",
            "shift-f10",
            "ctrl--",
            "ctrl-=",
            "ctrl-`",
            "ctrl-\\",
            "ctrl-,",
            "alt-printscreen",
            "ctrl-é",
        ] {
            let t = portal_trigger(chord).unwrap_or_default();
            assert!(kde_parses(&t), "{chord} -> {t}");
        }
        assert_eq!(portal_trigger("ctrl-é").as_deref(), Some("CTRL+U00E9"));
    }

    /// D7: the bound set is kept per device; an unchanged set at start binds without a new dialog, a changed key or a
    /// shortcut the system no longer lists binds again.
    #[test]
    fn the_portal_binds_again_only_when_bindings_change() {
        let dir = std::env::temp_dir().join(format!(
            "dilla-global-keys-bound-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let device = Prefs::app(&dir);
        let wanted = portal_shortcuts(&keys(Some("f13")));
        assert_eq!(
            bound_set(&wanted),
            "mute=CTRL+SHIFT+m;deafen=CTRL+SHIFT+d;push-to-talk=F13"
        );
        let all = ["mute", "deafen", "push-to-talk"];
        // The first start binds (the dialog), then keeps the set on the device.
        let stored = GlobalKeysPrefs::bound(&device);
        assert!(needs_bind(stored.as_deref(), &wanted, &[]));
        GlobalKeysPrefs::set_bound(&device, &bound_set(&wanted)).unwrap();
        // The next launch: the same set, listed by the session: no bind.
        let stored = GlobalKeysPrefs::bound(&Prefs::app(&dir));
        assert!(!needs_bind(stored.as_deref(), &wanted, &all));
        // A changed key binds again; so does a shortcut the system dropped.
        let changed = portal_shortcuts(&keys(Some("f14")));
        assert!(needs_bind(stored.as_deref(), &changed, &all));
        assert!(needs_bind(stored.as_deref(), &wanted, &["mute", "deafen"]));
        // Without push to talk's key it is not bound at all.
        assert_eq!(portal_shortcuts(&keys(None)).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A backend that records what it was asked and answers `outcome` for every action.
    struct FakeBackend {
        log: Rc<RefCell<Vec<String>>>,
        outcome: Registration,
    }

    impl Backend for FakeBackend {
        fn register(
            &mut self,
            keys: &VoiceKeys,
            _: Generation,
        ) -> Vec<(VoiceAction, Registration)> {
            self.log
                .borrow_mut()
                .push(format!("register {}", bound_actions(keys).count()));
            bound_actions(keys)
                .map(|(a, _)| (a, self.outcome.clone()))
                .collect()
        }

        fn clear(&mut self) {
            self.log.borrow_mut().push("clear".into());
        }
    }

    fn fake(
        outcome: Registration,
        support: Result<(), Unsupported>,
        cx: &mut gpui::TestAppContext,
    ) -> Rc<RefCell<Vec<String>>> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        cx.update(|cx| {
            use_backend(
                Rc::new(move |_, _, _| {
                    Box::new(FakeBackend {
                        log: l.clone(),
                        outcome: outcome.clone(),
                    })
                }),
                support,
                cx,
            );
        });
        log
    }

    /// A window of the app (its voice area synced), in a call or not; push to talk on F13 with no release delay.
    fn open_window(in_call: bool, cx: &mut gpui::TestAppContext) -> gpui::WindowId {
        let (_, vcx) = cx.add_window_view(|_, _| gpui::EmptyView);
        vcx.update(|window, cx| sync_window(crate::screens::voice::wid(window), in_call, cx))
    }

    fn sync_window(w: gpui::WindowId, in_call: bool, cx: &mut App) -> gpui::WindowId {
        let mut s = dilla_client::state::AppState::default();
        if in_call {
            s.voice.call.phase = dilla_client::calls::CallPhase::In;
        }
        crate::screens::voice::sync(w, std::sync::Arc::new(s), None, cx);
        crate::screens::voice::set_ptt_key(w, Some(("f13".into(), 0)), cx);
        w
    }

    fn ptt(w: gpui::WindowId, cx: &mut gpui::TestAppContext) -> bool {
        cx.update(|cx| crate::screens::voice::ptt_sending(w, cx))
    }

    /// D3: on registers the device's keys; off clears the backend, drops the registrations and lets a focus loss release
    /// push to talk again; a key still in the channel after the switch went off does nothing.
    #[gpui::test]
    fn turning_the_switch_off_clears_the_backend(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let log = fake(Registration::Active, Ok(()), cx);
        open_window(false, cx);
        assert!(!cx.update(|cx| on(cx)), "off by default");
        cx.update(|cx| set_enabled(true, cx));
        assert!(cx.update(|cx| on(cx)));
        assert_eq!(
            cx.update(|cx| registration(VoiceAction::Mute, cx)),
            Some(Registration::Active)
        );
        // A rebind registers again; the same keys again do not.
        cx.update(|cx| {
            crate::screens::voice::keys::set_key(VoiceAction::Mute, Some("ctrl-alt-f9"), cx)
        })
        .unwrap();
        cx.update(refresh);
        assert_eq!(*log.borrow(), ["register 3", "register 3"]);
        cx.update(|cx| set_enabled(false, cx));
        assert_eq!(log.borrow().last().map(String::as_str), Some("clear"));
        assert!(!cx.update(|cx| on(cx)));
        assert_eq!(cx.update(|cx| registration(VoiceAction::Mute, cx)), None);
        assert!(!cx.update(|cx| ptt_system_wide(cx)));
        // Off, a refresh registers nothing.
        let n = log.borrow().len();
        cx.update(refresh);
        assert_eq!(log.borrow().len(), n);
        cx.update(|cx| {
            crate::screens::voice::keys::set_key(VoiceAction::Mute, None, cx).unwrap();
        });
    }

    /// D7: where there is no backend (or no portal) the switch stays off and says why.
    #[gpui::test]
    fn no_backend_disables_the_switch_with_a_reason(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let log = fake(Registration::Active, Err(Unsupported::NoPortal), cx);
        assert_eq!(
            cx.update(|cx| support(cx)),
            Some(Err(Unsupported::NoPortal))
        );
        cx.update(|cx| set_enabled(true, cx));
        assert!(!cx.update(|cx| on(cx)), "it cannot be turned on");
        assert!(log.borrow().is_empty(), "nothing registered");
        assert_eq!(
            crate::screens::user_settings::keyboard::global_reason(Unsupported::NoPortal),
            "This desktop doesn’t offer system-wide shortcuts"
        );
        // A headless session (the tests' own) has no backend.
        cx.update(|cx| cx.remove_global::<GlobalKeys>());
        assert_eq!(
            cx.update(|cx| support(cx)),
            Some(Err(Unsupported::NoBackend))
        );
    }

    /// The portal answering later: its registrations replace the waiting ones, and "no portal" disables the switch.
    #[gpui::test]
    fn the_portal_s_answer_replaces_the_waiting_state(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        fake(Registration::NeedsPermission, Ok(()), cx);
        open_window(false, cx);
        cx.update(|cx| set_enabled(true, cx));
        assert_eq!(
            cx.update(|cx| registration(VoiceAction::Deafen, cx)),
            Some(Registration::NeedsPermission)
        );
        assert!(!cx.update(|cx| ptt_system_wide(cx)));
        let assigned = Registration::Assigned {
            trigger: "Ctrl+Shift+D".into(),
        };
        cx.update(|cx| {
            handle(
                Event::Registered(
                    generation(cx),
                    vec![
                        (VoiceAction::Mute, Registration::Active),
                        (VoiceAction::Deafen, assigned.clone()),
                    ],
                ),
                cx,
            )
        });
        assert_eq!(
            cx.update(|cx| registration(VoiceAction::Deafen, cx)),
            Some(assigned)
        );
        cx.update(|cx| handle(Event::Support(Err(Unsupported::NoPortal)), cx));
        assert_eq!(
            cx.update(|cx| support(cx)),
            Some(Err(Unsupported::NoPortal))
        );
        cx.update(|cx| set_enabled(false, cx));
    }

    /// Review M1: a switch that was on (from the device's prefs) when the portal turns out to be missing shows off, with
    /// the reason, instead of on and disabled; turning it off still works.
    #[gpui::test]
    fn a_switch_that_becomes_unavailable_shows_off(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let log = fake(Registration::NeedsPermission, Ok(()), cx);
        open_window(false, cx);
        cx.update(|cx| set_enabled(true, cx));
        cx.update(|cx| handle(Event::Support(Err(Unsupported::NoPortal)), cx));
        assert!(!cx.update(|cx| on(cx)), "shown off");
        assert_eq!(log.borrow().last().map(String::as_str), Some("clear"));
        assert_eq!(cx.update(|cx| registration(VoiceAction::Mute, cx)), None);
        // The same when the portal's own answer is "no portal".
        let log = fake(Registration::NeedsPermission, Ok(()), cx);
        cx.update(|cx| set_enabled(true, cx));
        assert!(cx.update(|cx| on(cx)));
        cx.update(|cx| {
            handle(
                Event::Registered(
                    generation(cx),
                    vec![(
                        VoiceAction::Mute,
                        Registration::Unsupported(Unsupported::NoPortal),
                    )],
                ),
                cx,
            )
        });
        assert!(!cx.update(|cx| on(cx)));
        assert_eq!(log.borrow().last().map(String::as_str), Some("clear"));
        cx.update(|cx| set_enabled(false, cx));
        assert!(!cx.update(|cx| on(cx)));
    }

    /// Review I1: an observer (X11) sees the mute chord a focused Dilla window also gets through its own key binding, so
    /// the observed edge is dropped while a Dilla window is active, and acted on when another app has the focus; push to
    /// talk is never dropped. (The portal: `a_portal_mute_toggles_once_in_a_focused_window`.)
    #[gpui::test]
    fn an_observed_mute_does_not_toggle_twice_in_a_focused_window(cx: &mut gpui::TestAppContext) {
        use crate::screens::voice::GLOBAL_TOGGLES;
        cx.update(crate::install);
        fake(Registration::Active, Ok(()), cx);
        let (_, vcx) = cx.add_window_view(|_, _| gpui::EmptyView);
        vcx.update(|window, cx| {
            sync_window(crate::screens::voice::wid(window), true, cx);
            window.activate_window();
            set_enabled(true, cx);
        });
        vcx.run_until_parked();
        let toggles = || GLOBAL_TOGGLES.with(std::cell::Cell::get);
        let before = toggles();
        vcx.update(|_, cx| {
            assert!(cx.active_window().is_some(), "a Dilla window has the focus");
            handle(Event::Key(VoiceAction::Mute, Edge::Pressed), cx);
            handle(Event::Key(VoiceAction::Deafen, Edge::Pressed), cx);
        });
        assert_eq!(toggles(), before, "the window's own binding acts, once");
        vcx.deactivate_window();
        vcx.update(|_, cx| handle(Event::Key(VoiceAction::Mute, Edge::Pressed), cx));
        assert_eq!(toggles(), before + 1, "another app has the focus: acted on");
        // The in-window bindings stay (the observer passes the key on to the window that acts on it).
        assert_eq!(
            vcx.update(|_, cx| mute_actions(cx)),
            ["dilla_voice::ToggleMute"]
        );
        // Push to talk is never dropped (its own is_down guard keeps it to one press).
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        let w = vcx.update(|window, _| crate::screens::voice::wid(window));
        vcx.update(|_, cx| handle(Event::Key(VoiceAction::PushToTalk, Edge::Pressed), cx));
        assert!(vcx.update(|_, cx| crate::screens::voice::ptt_sending(w, cx)));
        vcx.update(|_, cx| set_enabled(false, cx));
    }

    /// What the keymap does on Ctrl+Shift+M (mute's default chord).
    fn mute_actions(cx: &App) -> Vec<&'static str> {
        let input = [gpui::Keystroke::parse("ctrl-shift-m").unwrap()];
        cx.all_bindings_for_input(&input)
            .iter()
            .map(|b| b.action().name())
            .collect()
    }

    /// Fix round 1c (the controller's ruling): with the portal's registration (an assigned trigger) mute's and deafen's
    /// in-window bindings are suspended and the portal's edge acts in every case, a Dilla window focused or not, so one
    /// press toggles exactly once whatever the compositor does with the key. The bindings come back when the portal
    /// ends, refuses, or the switch goes off.
    #[gpui::test]
    fn a_portal_mute_toggles_once_in_a_focused_window(cx: &mut gpui::TestAppContext) {
        use crate::screens::voice::GLOBAL_TOGGLES;
        cx.update(crate::install);
        fake(
            Registration::Assigned {
                trigger: "Ctrl+Shift+M".into(),
            },
            Ok(()),
            cx,
        );
        let (_, vcx) = cx.add_window_view(|_, _| gpui::EmptyView);
        vcx.update(|window, cx| {
            sync_window(crate::screens::voice::wid(window), true, cx);
            window.activate_window();
            set_enabled(true, cx);
        });
        vcx.run_until_parked();
        let toggles = || GLOBAL_TOGGLES.with(std::cell::Cell::get);
        let before = toggles();
        assert!(
            vcx.update(|_, cx| mute_actions(cx)).is_empty(),
            "the in-window mute binding is suspended"
        );
        vcx.update(|_, cx| {
            assert!(cx.active_window().is_some());
            handle(Event::Key(VoiceAction::Mute, Edge::Pressed), cx);
        });
        assert_eq!(
            toggles(),
            before + 1,
            "focused: the portal's edge acts, once"
        );
        vcx.deactivate_window();
        vcx.update(|_, cx| handle(Event::Key(VoiceAction::Deafen, Edge::Pressed), cx));
        assert_eq!(toggles(), before + 2, "another app focused: acts");
        // The portal ends (its session's end is reported as refused): the in-window bindings come back.
        vcx.update(|_, cx| {
            handle(
                Event::Registered(
                    generation(cx),
                    vec![
                        (
                            VoiceAction::Mute,
                            Registration::Unsupported(Unsupported::PortalRefused),
                        ),
                        (
                            VoiceAction::Deafen,
                            Registration::Unsupported(Unsupported::PortalRefused),
                        ),
                    ],
                ),
                cx,
            )
        });
        assert_eq!(
            vcx.update(|_, cx| mute_actions(cx)),
            ["dilla_voice::ToggleMute"]
        );
        // Bound again, then the switch off: back again.
        vcx.update(|_, cx| {
            set_enabled(false, cx);
            set_enabled(true, cx);
        });
        assert!(vcx.update(|_, cx| mute_actions(cx)).is_empty());
        vcx.update(|_, cx| set_enabled(false, cx));
        assert_eq!(
            vcx.update(|_, cx| mute_actions(cx)),
            ["dilla_voice::ToggleMute"]
        );
    }

    /// Re-review N3: a whitespace-only trigger works nowhere: no system-wide push to talk, nothing suspended.
    #[gpui::test]
    fn a_blank_trigger_is_not_system_wide(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        fake(
            Registration::Assigned {
                trigger: "  ".into(),
            },
            Ok(()),
            cx,
        );
        open_window(true, cx);
        cx.update(|cx| set_enabled(true, cx));
        assert!(!cx.update(|cx| ptt_system_wide(cx)));
        assert!(!cx.update(|cx| suspended(VoiceAction::Mute, cx)));
        cx.update(|cx| set_enabled(false, cx));
    }

    /// Re-review N4: an answer from an earlier registration (an old X11 thread, an old portal session) arriving after a
    /// re-registration is ignored; the current one applies.
    #[gpui::test]
    fn a_stale_registration_answer_is_ignored(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        fake(Registration::NeedsPermission, Ok(()), cx);
        open_window(false, cx);
        cx.update(|cx| set_enabled(true, cx));
        let old = cx.update(|cx| generation(cx));
        cx.update(|cx| {
            crate::screens::voice::keys::set_key(VoiceAction::Deafen, Some("shift-f10"), cx)
        })
        .unwrap();
        let now = cx.update(|cx| generation(cx));
        assert!(now > old, "registered again");
        let assigned = || {
            vec![(
                VoiceAction::Mute,
                Registration::Assigned {
                    trigger: "Ctrl+Shift+M".into(),
                },
            )]
        };
        cx.update(|cx| handle(Event::Registered(old, assigned()), cx));
        assert_eq!(
            cx.update(|cx| registration(VoiceAction::Mute, cx)),
            Some(Registration::NeedsPermission),
            "stale: ignored"
        );
        assert!(!cx.update(|cx| suspended(VoiceAction::Mute, cx)));
        cx.update(|cx| handle(Event::Registered(now, assigned()), cx));
        assert!(cx.update(|cx| suspended(VoiceAction::Mute, cx)));
        cx.update(|cx| {
            set_enabled(false, cx);
            crate::screens::voice::keys::set_key(VoiceAction::Deafen, None, cx).unwrap();
        });
    }

    /// The trigger is changed in the system's settings while push to talk is held: the old one's release may never come.
    /// An answer that leaves it as it is does not end the hold.
    #[gpui::test]
    fn a_trigger_changed_while_held_lets_go(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let trigger = |t: &str| Registration::Assigned { trigger: t.into() };
        fake(trigger("F13"), Ok(()), cx);
        let w = open_window(true, cx);
        cx.update(|cx| set_enabled(true, cx));
        cx.update(|cx| handle(Event::Key(VoiceAction::PushToTalk, Edge::Pressed), cx));
        for (now, held) in [("F13", true), ("F14", false)] {
            let all = VoiceAction::ALL.map(|a| (a, trigger(now))).to_vec();
            cx.update(|cx| handle(Event::Registered(generation(cx), all), cx));
            assert_eq!(ptt(w, cx), held, "{now}");
        }
        cx.update(|cx| set_enabled(false, cx));
    }

    /// Review I2: push to talk never stays held when system-wide shortcuts stop working: the observer ending on its own
    /// (its Released, then the actions reported unsupported, which the row says), the switch turned off while the key is
    /// held, and a re-registration while it is held.
    #[gpui::test]
    fn push_to_talk_is_let_go_when_the_observer_ends(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        fake(Registration::Active, Ok(()), cx);
        let w = open_window(true, cx);
        cx.update(|cx| set_enabled(true, cx));
        let press = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| handle(Event::Key(VoiceAction::PushToTalk, Edge::Pressed), cx));
        };
        // The observer ends on its own, its Released lost: the unsupported answer lets go all the same.
        press(cx);
        assert!(ptt(w, cx));
        let gone = |a| (a, Registration::Unsupported(Unsupported::NoBackend));
        cx.update(|cx| {
            handle(
                Event::Registered(
                    generation(cx),
                    VoiceAction::ALL.into_iter().map(gone).collect(),
                ),
                cx,
            )
        });
        assert!(!ptt(w, cx), "the observer ended: released");
        assert!(!cx.update(|cx| ptt_system_wide(cx)));
        assert_eq!(
            cx.update(|cx| registration(VoiceAction::PushToTalk, cx)),
            Some(Registration::Unsupported(Unsupported::NoBackend))
        );
        // Turned off while held.
        cx.update(|cx| {
            set_enabled(false, cx);
            set_enabled(true, cx);
        });
        press(cx);
        assert!(ptt(w, cx));
        cx.update(|cx| set_enabled(false, cx));
        assert!(!ptt(w, cx), "switched off: released");
        // Registered again (a rebind) while held.
        cx.update(|cx| set_enabled(true, cx));
        press(cx);
        assert!(ptt(w, cx));
        cx.update(|cx| {
            crate::screens::voice::keys::set_key(VoiceAction::Deafen, Some("shift-f10"), cx)
        })
        .unwrap();
        assert!(!ptt(w, cx), "registered again: released");
        cx.update(|cx| {
            set_enabled(false, cx);
            crate::screens::voice::keys::set_key(VoiceAction::Deafen, None, cx).unwrap();
        });
    }

    /// Task 15 review I2: key-ups the observer never saw (Win+L's Win on the lock screen, a key let go in an elevated
    /// window) are found by asking which keys are down: a stale modifier no longer spoils every chord, and an action
    /// whose key or needed modifier is up is released.
    #[test]
    fn a_resync_forgets_keys_that_went_up_unseen() {
        use Edge::{Pressed, Released};
        use VoiceAction::{Mute, PushToTalk};
        let mut m = Matcher::new(&keys(Some("f13")));
        let mut out = Vec::new();
        // Super went down, its up was never seen: Ctrl+Shift+M would carry Super and match nothing.
        assert!(feed(&mut m, SUPER_L, true).is_empty());
        m.resync(|code| code != SUPER_L.0, &mut out);
        assert!(out.is_empty(), "nothing was pressed");
        assert!(feed(&mut m, CTRL_L, true).is_empty());
        assert!(feed(&mut m, SHIFT_L, true).is_empty());
        assert_eq!(feed(&mut m, M, true), [(Mute, Pressed)]);
        // Ctrl came up unseen: mute, which needs it, is released; M and Shift still down.
        m.resync(|code| code != CTRL_L.0, &mut out);
        assert_eq!(out, [(Mute, Released)]);
        out.clear();
        assert!(feed(&mut m, M, false).is_empty(), "released once");
        assert!(feed(&mut m, SHIFT_L, false).is_empty());
        // Push to talk's key let go unseen: released, and the next press presses again.
        assert_eq!(feed(&mut m, F13, true), [(PushToTalk, Pressed)]);
        m.resync(|_| false, &mut out);
        assert_eq!(out, [(PushToTalk, Released)]);
        out.clear();
        assert_eq!(feed(&mut m, F13, true), [(PushToTalk, Pressed)]);
        // Keys that are down stay as they are.
        m.resync(|_| true, &mut out);
        assert!(out.is_empty());
        assert!(m.is_chord_key(F13.1));
        assert!(!m.is_chord_key(A.1));
    }

    /// Review I2, the observer's own side: when it ends, every action still pressed is released.
    #[test]
    fn the_matcher_releases_what_is_pressed_when_it_ends() {
        let mut m = Matcher::new(&keys(Some("f13")));
        assert_eq!(
            feed(&mut m, F13, true),
            [(VoiceAction::PushToTalk, Edge::Pressed)]
        );
        let mut out = Vec::new();
        m.release_all(&mut out);
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Released)]);
        out.clear();
        m.release_all(&mut out);
        assert!(out.is_empty(), "once");
    }

    /// Review M4: a chord's key held before its modifiers (its auto-repeat then arrives with them), or held when the
    /// observer started (the server marks it as a repeat), presses nothing.
    #[test]
    fn a_key_held_before_its_modifiers_presses_nothing() {
        let mut m = Matcher::new(&keys(None));
        assert!(feed(&mut m, M, true).is_empty());
        assert!(feed(&mut m, CTRL_L, true).is_empty());
        assert!(feed(&mut m, SHIFT_L, true).is_empty());
        assert!(feed(&mut m, M, true).is_empty(), "M's auto-repeat");
        assert!(feed(&mut m, M, false).is_empty());
        assert_eq!(
            feed(&mut m, M, true),
            [(VoiceAction::Mute, Edge::Pressed)],
            "a fresh press"
        );
        assert_eq!(
            feed(&mut m, M, false),
            [(VoiceAction::Mute, Edge::Released)]
        );
        let mut fresh = Matcher::new(&keys(None));
        let mut out = Vec::new();
        fresh.feed(CTRL_L.0, CTRL_L.1, true, false, &mut out);
        fresh.feed(SHIFT_L.0, SHIFT_L.1, true, false, &mut out);
        fresh.feed(M.0, M.1, true, true, &mut out);
        assert!(out.is_empty(), "held when the observer started");
    }

    /// Review I3 (the controller's ruling): a call never outlives its window, so the observer runs only while a window
    /// is open: it stops when the last window closes and starts again when one opens.
    #[gpui::test]
    fn the_observer_runs_only_while_a_window_is_open(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let log = fake(Registration::Active, Ok(()), cx);
        cx.update(|cx| set_enabled(true, cx));
        assert!(cx.update(|cx| on(cx)));
        assert!(log.borrow().is_empty(), "no window: nothing observed");
        let w = open_window(true, cx);
        assert_eq!(log.borrow().last().map(String::as_str), Some("register 3"));
        cx.update(|cx| crate::screens::voice::window_closed(w, cx));
        assert_eq!(log.borrow().last().map(String::as_str), Some("clear"));
        assert!(cx.update(|cx| on(cx)), "the switch stays on");
        assert_eq!(cx.update(|cx| registration(VoiceAction::Mute, cx)), None);
        open_window(false, cx);
        assert_eq!(log.borrow().last().map(String::as_str), Some("register 3"));
        cx.update(|cx| set_enabled(false, cx));
    }
}
