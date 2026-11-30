//! The Windows observer (D4, Task 15): a `WH_KEYBOARD_LL` low-level hook, which any desktop app may set, on a thread of
//! its own with its own message loop. Nothing is grabbed and nothing is held up: the hook procedure feeds the key to the
//! [`Matcher`](super::Matcher) (its virtual-key code; left and right modifiers have codes of their own) and returns
//! `CallNextHookEx` at once, so every key still reaches the app that has the focus and Windows' hook timeout is never
//! near. The procedure allocates nothing (the matcher's lists have room to spare), takes no lock that can wait and logs
//! nothing; a bound action's edge is posted to the thread's own queue, and the loop sends it to the UI thread. Keys
//! another program injected (`LLKHF_INJECTED`) are not looked at.
//!
//! When the hook ends, every action still pressed is released; when it ends on its own (the hook could not be set) the
//! actions are reported unsupported, so push to talk is never left held and the rows say so (review I2).
//!
//! The chord table ([`vk_of`]) is a plain function, compiled and tested on every platform. Letters, digits, the named
//! keys and F1-F24 have fixed codes; punctuation is read at the US layout's keys (Windows' `VK_OEM_*`).

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};

use super::Modifier;

/// GPUI's names of a chord's named keys as Windows' virtual-key codes.
const NAMED: [(&str, u32); 24] = [
    ("space", 0x20),       // VK_SPACE
    ("enter", 0x0D),       // VK_RETURN
    ("tab", 0x09),         // VK_TAB
    ("escape", 0x1B),      // VK_ESCAPE
    ("backspace", 0x08),   // VK_BACK
    ("delete", 0x2E),      // VK_DELETE
    ("insert", 0x2D),      // VK_INSERT
    ("home", 0x24),        // VK_HOME
    ("end", 0x23),         // VK_END
    ("pageup", 0x21),      // VK_PRIOR
    ("pagedown", 0x22),    // VK_NEXT
    ("up", 0x26),          // VK_UP
    ("down", 0x28),        // VK_DOWN
    ("left", 0x25),        // VK_LEFT
    ("right", 0x27),       // VK_RIGHT
    ("pause", 0x13),       // VK_PAUSE
    ("break", 0x03),       // VK_CANCEL (Ctrl+Pause)
    ("scrolllock", 0x91),  // VK_SCROLL
    ("printscreen", 0x2C), // VK_SNAPSHOT
    ("menu", 0x5D),        // VK_APPS
    ("help", 0x2F),        // VK_HELP
    ("clear", 0x0C),       // VK_CLEAR
    ("select", 0x29),      // VK_SELECT
    ("execute", 0x2B),     // VK_EXECUTE
];

/// ASCII punctuation at the US layout's keys (`VK_OEM_*`).
const PUNCTUATION: [(char, u32); 11] = [
    (';', 0xBA),  // VK_OEM_1
    ('=', 0xBB),  // VK_OEM_PLUS
    (',', 0xBC),  // VK_OEM_COMMA
    ('-', 0xBD),  // VK_OEM_MINUS
    ('.', 0xBE),  // VK_OEM_PERIOD
    ('/', 0xBF),  // VK_OEM_2
    ('`', 0xC0),  // VK_OEM_3
    ('[', 0xDB),  // VK_OEM_4
    ('\\', 0xDC), // VK_OEM_5
    (']', 0xDD),  // VK_OEM_6
    ('\'', 0xDE), // VK_OEM_7
];

/// `VK_F1`; F1-F24 follow it.
const VK_F1: u32 = 0x70;

/// A chord's key (GPUI's lower-case name) as Windows' virtual-key code.
fn key_vk(key: &str) -> Option<u32> {
    if let Some((_, vk)) = NAMED.iter().find(|(k, _)| *k == key) {
        return Some(*vk);
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(VK_F1 + n - 1);
    }
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    if c.is_ascii_alphanumeric() {
        // VK_A..VK_Z and VK_0..VK_9 are the upper-case character's code.
        return Some(u32::from(c.to_ascii_uppercase()));
    }
    PUNCTUATION.iter().find(|(p, _)| *p == c).map(|(_, vk)| *vk)
}

/// A GPUI chord (`ctrl-shift-m`) as Windows reads it: the modifiers it needs and its key's virtual-key code. `None` for
/// a key Windows has no fixed code for (F25 on, a layout's own character).
#[cfg_attr(not(test), allow(dead_code))]
pub fn vk_of(chord: &str) -> Option<(HeldModifiers, u32)> {
    let chord = Chord::parse(chord)?;
    let vk = key_vk(&chord.key)?;
    Some((
        HeldModifiers {
            ctrl: chord.ctrl,
            alt: chord.alt,
            meta: chord.cmd,
            shift: chord.shift,
            altgr: false,
        },
        vk,
    ))
}

/// The modifier a virtual-key code is: the low-level hook reports left and right apart (`VK_LSHIFT`..`VK_RMENU`, the
/// Windows keys); the side-less codes are read too.
fn modifier_of_vk(vk: u32) -> Option<Modifier> {
    Some(match vk {
        0x10 | 0xA0 | 0xA1 => Modifier::Shift,
        0x11 | 0xA2 | 0xA3 => Modifier::Ctrl,
        0x12 | 0xA4 | 0xA5 => Modifier::Alt,
        0x5B | 0x5C => Modifier::Cmd,
        _ => return None,
    })
}

#[cfg(target_os = "windows")]
pub use hook::Hook;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod hook {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as vk;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PM_NOREMOVE,
        PM_REMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
        WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    use super::super::{
        Backend, Edge, Event, Events, Generation, Matcher, Registration, Unsupported, VoiceAction,
        VoiceKeys,
    };
    use super::{VK_F1, key_vk, modifier_of_vk};

    // The table's codes are Windows' own (checked here, where the constants exist).
    const _: () = {
        assert!(VK_F1 == vk::VK_F1 as u32);
        assert!(VK_F1 + 12 == vk::VK_F13 as u32);
        assert!(VK_F1 + 23 == vk::VK_F24 as u32);
        assert!(0x91 == vk::VK_SCROLL as u32);
        assert!(0x2C == vk::VK_SNAPSHOT as u32);
        assert!(0x5D == vk::VK_APPS as u32);
        assert!(0xBD == vk::VK_OEM_MINUS as u32);
        assert!(0xDE == vk::VK_OEM_7 as u32);
        assert!(0xA2 == vk::VK_LCONTROL as u32);
        assert!(0xA5 == vk::VK_RMENU as u32);
        assert!(0x5C == vk::VK_RWIN as u32);
    };

    /// A bound action's edge, posted from the hook procedure to its own thread's queue: `wParam` the action's index in
    /// `VoiceAction::ALL`, `lParam` 1 pressed, 0 released.
    const WM_EDGE: u32 = WM_APP + 1;

    /// The hook procedure's state, on the hook's thread (the procedure runs there, inside its `GetMessageW`).
    struct HookState {
        matcher: Matcher,
        out: Vec<(VoiceAction, Edge)>,
        thread: u32,
    }

    thread_local! {
        static HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) };
    }

    /// The low-level keyboard hook. It compares and forwards: no allocation, no lock that can wait, no log; whatever
    /// happens the key is passed on at once.
    unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 && lparam != 0 {
            // SAFETY: for HC_ACTION, lParam points at the event's KBDLLHOOKSTRUCT for this call.
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let down = match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                WM_KEYUP | WM_SYSKEYUP => Some(false),
                _ => None,
            };
            if let Some(down) = down
                && info.flags & LLKHF_INJECTED == 0
            {
                feed(info.vkCode, down);
            }
        }
        // SAFETY: passing the event on, as every hook procedure must (the hook handle is ignored since Windows 2000).
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    fn feed(vk_code: u32, down: bool) {
        HOOK.with(|hook| {
            let Ok(mut hook) = hook.try_borrow_mut() else {
                return;
            };
            let Some(HookState {
                matcher,
                out,
                thread,
            }) = hook.as_mut()
            else {
                return;
            };
            matcher.feed(vk_code, vk_code, down, false, out);
            for (action, edge) in out.drain(..) {
                post(*thread, action, edge);
            }
        });
    }

    fn post(thread: u32, action: VoiceAction, edge: Edge) {
        let index = VoiceAction::ALL
            .iter()
            .position(|a| *a == action)
            .unwrap_or(0);
        // SAFETY: a plain post to this process's own thread queue; it never waits.
        unsafe {
            PostThreadMessageW(thread, WM_EDGE, index, isize::from(edge == Edge::Pressed));
        }
    }

    fn edge_of(msg: &MSG) -> Option<Event> {
        if msg.message != WM_EDGE {
            return None;
        }
        let action = *VoiceAction::ALL.get(msg.wParam)?;
        let edge = if msg.lParam == 1 {
            Edge::Pressed
        } else {
            Edge::Released
        };
        Some(Event::Key(action, edge))
    }

    /// The hook's thread, as [`Hook::clear`] reaches it: its id (so a stop can post it `WM_QUIT`) and whether it was
    /// stopped (so its end is not reported as a failure).
    #[derive(Default)]
    struct Shared {
        thread: Option<u32>,
        stopped: bool,
    }

    type Running = Arc<Mutex<Shared>>;

    fn lock(running: &Running) -> std::sync::MutexGuard<'_, Shared> {
        running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn failed(actions: &[VoiceAction], generation: Generation) -> Event {
        Event::Registered(
            generation,
            actions
                .iter()
                .map(|a| (*a, Registration::Unsupported(Unsupported::NoBackend)))
                .collect(),
        )
    }

    /// The thread: sets the hook, then runs its message loop until `WM_QUIT` ([`Hook::clear`]) or the app is gone.
    fn run(
        matcher: Matcher,
        actions: Vec<VoiceAction>,
        generation: Generation,
        events: Events,
        running: Running,
    ) {
        // SAFETY: MSG is plain data; all zeroes is a valid value.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: plain calls on this thread; the peek makes the thread's queue, so posts to it are kept from now on.
        let thread = unsafe {
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            GetCurrentThreadId()
        };
        HOOK.with(|hook| {
            *hook.borrow_mut() = Some(HookState {
                matcher,
                out: Vec::with_capacity(8),
                thread,
            });
        });
        // SAFETY: the procedure is this module's, in this executable (the process's own module handle).
        let handle = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard),
                GetModuleHandleW(std::ptr::null()),
                0,
            )
        };
        if handle.is_null() {
            HOOK.with(|hook| hook.borrow_mut().take());
            if !lock(&running).stopped {
                let _ = events.send(failed(&actions, generation));
            }
            return;
        }
        let stopped = {
            let mut shared = lock(&running);
            shared.thread = Some(thread);
            shared.stopped
        };
        let mut gone = false;
        // SAFETY: the loop's message buffer is this thread's own.
        while !stopped && unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            if let Some(event) = edge_of(&msg)
                && events.send(event).is_err()
            {
                // The app is gone when its end of the channel is: the hook stops.
                gone = true;
                break;
            }
        }
        lock(&running).thread = None;
        // SAFETY: the hook set above, removed once.
        unsafe { UnhookWindowsHookEx(handle) };
        // The edges still in the queue go out first (a Released among them must not be lost), then nothing stays
        // pressed.
        // SAFETY: as above.
        while !gone && unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
        {
            if let Some(event) = edge_of(&msg) {
                let _ = events.send(event);
            }
        }
        if let Some(mut state) = HOOK.with(|hook| hook.borrow_mut().take()) {
            state.matcher.release_all(&mut state.out);
            for (action, edge) in state.out.drain(..) {
                let _ = events.send(Event::Key(action, edge));
            }
        }
        if !gone && !lock(&running).stopped {
            let _ = events.send(failed(&actions, generation));
        }
    }

    pub struct Hook {
        events: Events,
        running: Option<Running>,
    }

    impl Hook {
        pub fn new(events: Events) -> Self {
            Self {
                events,
                running: None,
            }
        }
    }

    impl Backend for Hook {
        fn register(
            &mut self,
            keys: &VoiceKeys,
            generation: Generation,
        ) -> Vec<(VoiceAction, Registration)> {
            self.clear();
            let actions: Vec<VoiceAction> =
                super::super::bound_actions(keys).map(|(a, _)| a).collect();
            let running: Running = Arc::default();
            let (matcher, events, r, a) = (
                Matcher::with(keys, key_vk, modifier_of_vk),
                self.events.clone(),
                running.clone(),
                actions.clone(),
            );
            let spawned = std::thread::Builder::new()
                .name("dilla-global-keys".into())
                .spawn(move || run(matcher, a, generation, events, r));
            if spawned.is_err() {
                return actions
                    .into_iter()
                    .map(|a| (a, Registration::Unsupported(Unsupported::NoBackend)))
                    .collect();
            }
            self.running = Some(running);
            // Observing needs no permission on Windows: the actions work unless the thread reports otherwise.
            actions
                .into_iter()
                .map(|a| (a, Registration::Active))
                .collect()
        }

        fn clear(&mut self) {
            let Some(running) = self.running.take() else {
                return;
            };
            let mut shared = lock(&running);
            shared.stopped = true;
            if let Some(thread) = shared.thread {
                // SAFETY: the thread clears its id under this lock before it ends, so the id is still the hook
                // thread's; the post never waits.
                unsafe {
                    PostThreadMessageW(thread, WM_QUIT, 0, 0);
                }
            }
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Edge, Matcher, VoiceAction, VoiceKeys};
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool, meta: bool) -> HeldModifiers {
        HeldModifiers {
            ctrl,
            alt,
            shift,
            meta,
            altgr: false,
        }
    }

    /// Task 15: a GPUI chord reads as Windows' virtual-key code and the modifiers it needs; a key Windows has no code
    /// for is none.
    #[test]
    fn vk_of_maps_chords() {
        assert_eq!(
            vk_of("ctrl-shift-m"),
            Some((mods(true, false, true, false), 0x4D))
        );
        assert_eq!(vk_of("f13"), Some((HeldModifiers::default(), 0x7C)));
        assert_eq!(vk_of("f24"), Some((HeldModifiers::default(), 0x87)));
        assert_eq!(vk_of("f25"), None, "Windows has no F25");
        assert_eq!(vk_of("nonsense-key"), None);
        assert_eq!(vk_of("ctrl-é"), None, "a layout's own character");
        assert_eq!(
            vk_of("alt-cmd-1"),
            Some((mods(false, true, false, true), 0x31))
        );
        assert_eq!(
            vk_of("ctrl--"),
            Some((mods(true, false, false, false), 0xBD))
        );
        assert_eq!(
            vk_of("ctrl-/"),
            Some((mods(true, false, false, false), 0xBF))
        );
        assert_eq!(vk_of("space"), Some((HeldModifiers::default(), 0x20)));
        assert_eq!(vk_of("pageup"), Some((HeldModifiers::default(), 0x21)));
        assert_eq!(vk_of("printscreen"), Some((HeldModifiers::default(), 0x2C)));
        assert_eq!(vk_of("scrolllock"), Some((HeldModifiers::default(), 0x91)));
        assert_eq!(vk_of("insert"), Some((HeldModifiers::default(), 0x2D)));
        // Every named key of a chord has a code.
        for key in [
            "space",
            "enter",
            "tab",
            "escape",
            "backspace",
            "delete",
            "insert",
            "home",
            "end",
            "pageup",
            "pagedown",
            "up",
            "down",
            "left",
            "right",
            "pause",
            "break",
            "scrolllock",
            "printscreen",
            "menu",
            "help",
            "clear",
            "select",
            "execute",
        ] {
            assert!(key_vk(key).is_some(), "{key}");
        }
    }

    /// The hook's side: left and right modifiers are told apart, other keys are no modifier.
    #[test]
    fn windows_modifiers_are_told_by_their_codes() {
        assert_eq!(modifier_of_vk(0xA2), Some(Modifier::Ctrl));
        assert_eq!(modifier_of_vk(0xA3), Some(Modifier::Ctrl));
        assert_eq!(modifier_of_vk(0xA0), Some(Modifier::Shift));
        assert_eq!(modifier_of_vk(0xA5), Some(Modifier::Alt));
        assert_eq!(modifier_of_vk(0x5B), Some(Modifier::Cmd));
        assert_eq!(modifier_of_vk(0x5C), Some(Modifier::Cmd));
        assert_eq!(modifier_of_vk(0x4D), None);
    }

    /// The matcher fed the hook's codes: Ctrl+Shift+M is mute, the right Ctrl too, F13 push to talk until it comes up.
    #[test]
    fn the_matcher_reads_windows_codes() {
        let keys = VoiceKeys {
            ptt: Some("f13".into()),
            ..VoiceKeys::default()
        };
        let mut m = Matcher::with(&keys, key_vk, modifier_of_vk);
        let mut feed = |vk: u32, down: bool| {
            let mut out = Vec::new();
            m.feed(vk, vk, down, false, &mut out);
            out
        };
        assert!(feed(0x4D, true).is_empty(), "M alone");
        assert!(feed(0x4D, false).is_empty());
        assert!(feed(0xA3, true).is_empty());
        assert!(feed(0xA0, true).is_empty());
        assert_eq!(feed(0x4D, true), [(VoiceAction::Mute, Edge::Pressed)]);
        assert!(feed(0x4D, true).is_empty(), "auto-repeat");
        assert_eq!(feed(0x4D, false), [(VoiceAction::Mute, Edge::Released)]);
        assert!(feed(0xA0, false).is_empty());
        assert!(feed(0xA3, false).is_empty());
        assert_eq!(feed(0x7C, true), [(VoiceAction::PushToTalk, Edge::Pressed)]);
        assert_eq!(
            feed(0x7C, false),
            [(VoiceAction::PushToTalk, Edge::Released)]
        );
    }
}
