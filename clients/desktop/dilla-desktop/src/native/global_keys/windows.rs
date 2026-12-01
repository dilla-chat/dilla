//! The Windows observer (D4, Task 15): a `WH_KEYBOARD_LL` low-level hook, which any desktop app may set, on a thread of
//! its own with its own message loop. Nothing is grabbed and nothing is held up: the hook procedure feeds the key to the
//! [`Matcher`](super::Matcher) (its virtual-key code; left and right modifiers have codes of their own) and returns
//! `CallNextHookEx` at once, so every key still reaches the app that has the focus and Windows' hook timeout is never
//! near. The procedure allocates nothing (the matcher's lists have room to spare), takes no lock that can wait and logs
//! nothing; a bound action's edge is posted to the thread's own queue, and the loop sends it to the UI thread. Keys
//! another program sent (`LLKHF_INJECTED`: an AutoHotkey script, a mouse's own utility) count like typed ones, as in
//! Discord (Jonas 2026-11-30), so any program that sends the bound key can trigger the action ([`key_edge`]); a key a
//! lower-integrity process sent (`LLKHF_LOWER_IL_INJECTED`, such as a sandboxed browser's content process) is refused,
//! so it cannot open the microphone (security review of the change).
//!
//! The hook does not see every key-up (review I2): input on the secure desktop (Win+L, Ctrl+Alt+Del, UAC) and, under
//! UIPI, input to an elevated window never reaches it. So before a chord's key is fed, the held modifiers are checked
//! against `GetAsyncKeyState` (a stale Win from Win+L no longer spoils every chord), and every five seconds a timer on
//! the hook's thread releases an action whose key is up. The same timer sets the hook again (review I1): Windows removes
//! a low-level hook that once took longer than `LowLevelHooksTimeout`, without notice.
//!
//! Mute and deafen have no Win-key twin here (review M1): Win+Shift+M is Windows' own shortcut.
//!
//! When the hook ends, every action still pressed is released; when it ends on its own (the hook could not be set) the
//! actions are reported unsupported, so push to talk is never left held and the rows say so (review I2).
//!
//! The chord table ([`vk_of`], [`key_vk_on`]) is a plain function of the layout, compiled and tested on every platform.
//! The named keys and F1-F24 have fixed codes; a character is read where the foreground window's layout types it
//! without modifiers (`VkKeyScanExW`, spec §4), so Swedish `+`, `-`, `§` and `ö` match at their own keys. A character
//! the layout does not type that way is matched at the key where a US keyboard has it (Jonas 2026-12-01, "Fall back to
//! key position": Ctrl+Shift+M on Russian, Ctrl+1 on AZERTY): its US scan code, as the layout's own virtual-key code
//! (`MapVirtualKeyExW`; the `VK_OEM_*` codes differ between layouts, so a fixed US code would be another key). The
//! hook's thread reads that layout again when the foreground window changes (`EVENT_SYSTEM_FOREGROUND`) and every
//! 200 ms, and remaps the chords when it changed; nothing about the layout or the keys is logged.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};

use super::{Edge, KeyAt, Matcher, Modifier, VoiceAction};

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

/// `VK_F1`; F1-F24 follow it.
const VK_F1: u32 = 0x70;

/// A layout's answer for one character, as `VkKeyScanExW` gives it: the virtual-key code and the shift state it needs
/// (1 Shift, 2 Ctrl, 4 Alt; Ctrl+Alt is AltGr). `None` when the layout has no key for it.
type Scan<'a> = &'a dyn Fn(char) -> Option<(u32, u8)>;

/// A layout's virtual-key code at the key with a PC set-1 scan code, as `MapVirtualKeyExW` gives it (`None`: no key).
type Position<'a> = &'a dyn Fn(u32) -> Option<u32>;

/// A chord's key (GPUI's lower-case name) as Windows' virtual-key code on the layout `scan` and `position` read (spec
/// §4). The named keys and F1-F24 have fixed codes. A character is read where the layout types it without any modifier
/// (`VkKeyScanExW` takes one UTF-16 unit, so one outside the BMP is never read so). Otherwise, typed only with Shift or
/// AltGr or not at all, it is read at its US key ([`super::us_key`]), as `position` names that key on this layout
/// (Jonas 2026-12-01). A character a US keyboard does not type without modifiers either is not on the layout.
fn key_vk_at(key: &str, scan: Scan, position: Position) -> Option<KeyAt> {
    if let Some((_, vk)) = NAMED.iter().find(|(k, _)| *k == key) {
        return Some(KeyAt::Char(*vk));
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(KeyAt::Char(VK_F1 + n - 1));
    }
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    let by_character = (u32::from(c) <= 0xFFFF)
        .then(|| scan(c))
        .flatten()
        .and_then(|(vk, shift)| (shift == 0).then_some(vk));
    by_character.map(KeyAt::Char).or_else(|| {
        super::us_key(key)
            .and_then(|us| position(us.scan))
            .map(KeyAt::Us)
    })
}

/// [`key_vk_at`]'s virtual-key code, wherever it was found.
fn key_vk_on(key: &str, scan: Scan, position: Position) -> Option<u32> {
    key_vk_at(key, scan, position).map(KeyAt::code)
}

/// `VkKeyScanExW`'s answer split: the low byte is the virtual-key code, the high byte the shift state; -1 (both bytes
/// 0xFF) means the layout has no key for the character.
fn split_scan(answer: i16) -> Option<(u32, u8)> {
    if answer == -1 {
        return None;
    }
    let [vk, shift] = answer.to_le_bytes();
    Some((u32::from(vk), shift))
}

/// A layout check of the hook's thread (the foreground window changed, or the layout timer ticked): `read` is the
/// foreground layout now (`None` when there is no foreground window, which keeps the layout in use). Only a layout
/// that differs from `current` remaps the chords through `key_of` (Review Focus 4: every pressed action is released
/// into `out`, so a held push to talk is let go by a real change only). Returns whether it remapped. Never called in
/// the hook procedure: remapping allocates.
fn on_layout<L: PartialEq, K: Into<KeyAt>>(
    current: &mut L,
    read: Option<L>,
    matcher: &mut Matcher,
    keys: &super::VoiceKeys,
    key_of: impl Fn(&L, &str) -> Option<K>,
    out: &mut Vec<(VoiceAction, Edge)>,
) -> bool {
    let Some(read) = read.filter(|read| read != current) else {
        return false;
    };
    *current = read;
    let layout = &*current;
    matcher.relayout(keys, |key| key_of(layout, key), out);
    true
}

/// A GPUI chord (`ctrl-shift-m`) as Windows reads it: the modifiers it needs and its key's virtual-key code. `None` for
/// a key not on the layout (F25 on, a character neither it nor a US keyboard types without modifiers).
#[cfg_attr(not(test), allow(dead_code))]
pub fn vk_of(chord: &str, scan: Scan, position: Position) -> Option<(HeldModifiers, u32)> {
    let chord = Chord::parse(chord)?;
    let vk = key_vk_on(&chord.key, scan, position)?;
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

/// `WM_KEYDOWN`, `WM_KEYUP`, `WM_SYSKEYDOWN`, `WM_SYSKEYUP` (checked against Windows' constants in the hook module).
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;

/// `KBDLLHOOKSTRUCT.flags`: the key was sent by a program (`LLKHF_INJECTED`), and that program runs at a lower
/// integrity level than Dilla (`LLKHF_LOWER_IL_INJECTED`; checked against Windows' constants in the hook module).
const LLKHF_INJECTED: u32 = 0x10;
const LLKHF_LOWER_IL_INJECTED: u32 = 0x02;

/// What the low-level hook feeds the matcher for one event: `Some(true)` a key going down, `Some(false)` one coming up,
/// `None` anything else. A key another program sent (`LLKHF_INJECTED`) counts like a typed one (Jonas 2026-11-30),
/// so push to talk works from an AutoHotkey script or a mouse's utility, as in Discord. A key sent by a program at a
/// lower integrity level than Dilla (`LLKHF_LOWER_IL_INJECTED`, such as a sandboxed browser's content process) is
/// refused, down and up, so such a program cannot open the microphone (security review). Every other rule is the
/// matcher's and stays (a printable key needs Control or Alt, AltGr is refused, an action is released when the hook
/// ends); nothing is logged either way.
fn key_edge(message: u32, flags: u32) -> Option<bool> {
    if flags & LLKHF_LOWER_IL_INJECTED != 0 {
        return None;
    }
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
        WM_KEYUP | WM_SYSKEYUP => Some(false),
        _ => None,
    }
}

/// The hook thread's timer tick (review I1, I2): Windows removes a low-level hook that once took longer than
/// `LowLevelHooksTimeout`, without telling anyone, so the hook is set again (the new one first, then the old one let go;
/// when no new one can be set the old one is kept), and the matcher is brought in line with the keys that are down
/// (`is_down`), releasing an action whose key-up the hook never saw. Returns the hook now set.
fn on_timer<H>(
    old: H,
    set: impl FnOnce() -> Option<H>,
    unhook: impl FnOnce(H),
    matcher: &mut Matcher,
    is_down: impl Fn(u32) -> bool,
    out: &mut Vec<(VoiceAction, Edge)>,
) -> H {
    let hook = match set() {
        Some(new) => {
            unhook(old);
            new
        }
        None => old,
    };
    matcher.resync(is_down, out);
    hook
}

#[cfg(target_os = "windows")]
pub use hook::Hook;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod hook {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        self as vk, GetAsyncKeyState, GetKeyboardLayout, HKL, MAPVK_VSC_TO_VK, MapVirtualKeyExW,
        VkKeyScanExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        self as wm, CallNextHookEx, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetMessageW,
        GetWindowThreadProcessId, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, KillTimer, MSG, PM_NOREMOVE,
        PM_REMOVE, PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT, WM_APP, WM_QUIT, WM_TIMER,
    };

    use super::super::{
        Backend, Edge, Event, Events, Generation, Matcher, Registration, Unsupported, VoiceAction,
        VoiceKeys, answer,
    };
    use super::{
        KeyAt, VK_F1, key_edge, key_vk_at, modifier_of_vk, on_layout, on_timer, split_scan,
    };

    // The table's codes are Windows' own (checked here, where the constants exist).
    const _: () = {
        assert!(VK_F1 == vk::VK_F1 as u32);
        assert!(VK_F1 + 12 == vk::VK_F13 as u32);
        assert!(VK_F1 + 23 == vk::VK_F24 as u32);
        assert!(0x91 == vk::VK_SCROLL as u32);
        assert!(0x2C == vk::VK_SNAPSHOT as u32);
        assert!(0x5D == vk::VK_APPS as u32);
        assert!(0xA2 == vk::VK_LCONTROL as u32);
        assert!(0xA5 == vk::VK_RMENU as u32);
        assert!(0x5C == vk::VK_RWIN as u32);
        assert!(super::WM_KEYDOWN == wm::WM_KEYDOWN);
        assert!(super::WM_KEYUP == wm::WM_KEYUP);
        assert!(super::WM_SYSKEYDOWN == wm::WM_SYSKEYDOWN);
        assert!(super::WM_SYSKEYUP == wm::WM_SYSKEYUP);
        assert!(super::LLKHF_INJECTED == wm::LLKHF_INJECTED);
        assert!(super::LLKHF_LOWER_IL_INJECTED == wm::LLKHF_LOWER_IL_INJECTED);
    };

    /// A bound action's edge, posted from the hook procedure to its own thread's queue: `wParam` the action's index in
    /// `VoiceAction::ALL`, `lParam` 1 pressed, 0 released.
    const WM_EDGE: u32 = WM_APP + 1;

    /// How often the hook's thread sets the hook again and releases actions whose key is up (review I1, I2): a runtime
    /// safety net, in milliseconds.
    const TICK_MS: u32 = 5000;

    /// A layout check is due (the foreground window changed): posted by [`foreground`] to its own thread's queue.
    const WM_LAYOUT: u32 = WM_APP + 2;

    /// How often the hook's thread reads the foreground layout (spec §4): a layout switch inside the same foreground
    /// window sends no event this thread can see (GPUI's `WM_INPUTLANGCHANGE` reaches only Dilla's own windows), so it
    /// is polled, in milliseconds.
    const LAYOUT_TICK_MS: u32 = 200;

    /// The keyboard layout of the foreground window's thread: Windows keeps a layout per thread, and the low-level hook
    /// reports the foreground's virtual-key codes. `None` without a foreground window (the layout in use stays).
    fn foreground_layout() -> Option<HKL> {
        // SAFETY: plain queries; a window that is gone by now gives thread 0, refused below.
        unsafe {
            let window = GetForegroundWindow();
            if window.is_null() {
                return None;
            }
            let thread = GetWindowThreadProcessId(window, std::ptr::null_mut());
            if thread == 0 {
                return None;
            }
            let layout = GetKeyboardLayout(thread);
            (!layout.is_null()).then_some(layout)
        }
    }

    /// Where `layout` types `c`: `VkKeyScanExW`'s virtual-key code and shift state. No allocation, nothing logged.
    fn scan(layout: &HKL, c: char) -> Option<(u32, u8)> {
        let unit = u16::try_from(u32::from(c)).ok()?;
        // SAFETY: a plain query of a layout handle (an identifier, not memory; one the system no longer has gives -1).
        split_scan(unsafe { VkKeyScanExW(unit, *layout) })
    }

    /// The virtual-key code `layout` gives the key with PC scan code `scan` (`MapVirtualKeyExW`; 0 is no key).
    fn position(layout: &HKL, scan: u32) -> Option<u32> {
        // SAFETY: a plain query of a layout handle, as in `scan`.
        let vk = unsafe { MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK, *layout) };
        (vk != 0).then_some(vk)
    }

    /// A chord's key on `layout`: [`key_vk_at`] with the layout's answers. No allocation, nothing logged.
    fn vk_on(layout: &HKL, key: &str) -> Option<KeyAt> {
        key_vk_at(key, &|c| scan(layout, c), &|s| position(layout, s))
    }

    /// The out-of-context WinEvent procedure for `EVENT_SYSTEM_FOREGROUND`: it runs on the thread that set it, inside
    /// its message loop, and only posts that thread a layout check (the remap happens in the loop, never here).
    unsafe extern "system" fn foreground(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _window: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        // SAFETY: a post to this thread's own queue; it never waits.
        unsafe {
            PostThreadMessageW(GetCurrentThreadId(), WM_LAYOUT, 0, 0);
        }
    }

    /// Whether a key is down now, as the system's key state says (not the hook's events). No allocation, no wait.
    fn key_down(vk_code: u32) -> bool {
        // SAFETY: a plain query of the key state.
        i32::try_from(vk_code).is_ok_and(|vk_code| unsafe { GetAsyncKeyState(vk_code) } < 0)
    }

    /// Sets the low-level keyboard hook; `None` when Windows refuses.
    fn set_hook() -> Option<HHOOK> {
        // SAFETY: the procedure is this module's, in this executable (the process's own module handle).
        let handle = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard),
                GetModuleHandleW(std::ptr::null()),
                0,
            )
        };
        (!handle.is_null()).then_some(handle)
    }

    fn unhook(handle: HHOOK) {
        // SAFETY: a hook this thread set; one Windows already removed is refused harmlessly.
        unsafe { UnhookWindowsHookEx(handle) };
    }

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
            // A key another program sent counts too (Jonas 2026-11-30): see `key_edge`.
            if let Some(down) = key_edge(wparam as u32, info.flags) {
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
            // Review I2: a modifier whose key-up the hook never saw is let go before a chord's key is looked at. (The
            // key being fed is not asked: its own state changes only after the hook.)
            if down && matcher.is_chord_key(vk_code) {
                matcher.resync(|code| code == vk_code || key_down(code), out);
            }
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

    /// The thread: reads the foreground layout, sets the hook, then runs its message loop until `WM_QUIT`
    /// ([`Hook::clear`]) or the app is gone. The chords follow the foreground layout (spec §4): it is read again when
    /// the foreground window changes and every [`LAYOUT_TICK_MS`], and a changed one remaps them here, outside the
    /// hook.
    fn run(
        keys: VoiceKeys,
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
        // Without a foreground window, this thread's own layout (the default input language) until there is one.
        // SAFETY: a plain query; thread 0 is the calling thread.
        let mut layout = foreground_layout().unwrap_or_else(|| unsafe { GetKeyboardLayout(0) });
        let matcher = Matcher::with(&keys, |key| vk_on(&layout, key), modifier_of_vk, false);
        // `register` answered every action active; a chord not on the layout in use is said so (spec §4).
        let mut answered: Vec<(VoiceAction, Registration)> =
            actions.iter().map(|a| (*a, Registration::Active)).collect();
        let now = matcher.registrations(&actions);
        HOOK.with(|hook| {
            *hook.borrow_mut() = Some(HookState {
                matcher,
                out: Vec::with_capacity(8),
                thread,
            });
        });
        let Some(mut handle) = set_hook() else {
            HOOK.with(|hook| hook.borrow_mut().take());
            if !lock(&running).stopped {
                let _ = events.send(failed(&actions, generation));
            }
            return;
        };
        // SAFETY: thread timers (no window): their WM_TIMER comes to this thread's queue, `wParam` the id returned
        // here. The WinEvent hook is out of context, so its procedure runs on this thread; without it the layout timer
        // still notices a switch.
        let (timer, layout_timer, foreground_hook) = unsafe {
            (
                SetTimer(std::ptr::null_mut(), 0, TICK_MS, None),
                SetTimer(std::ptr::null_mut(), 0, LAYOUT_TICK_MS, None),
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(foreground),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                ),
            )
        };
        let stopped = {
            let mut shared = lock(&running);
            shared.thread = Some(thread);
            shared.stopped
        };
        let mut gone = !stopped && !answer(now, &mut answered, generation, &events);
        // SAFETY: the loop's message buffer is this thread's own.
        while !stopped && !gone && unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0
        {
            if msg.message == WM_LAYOUT || (msg.message == WM_TIMER && msg.wParam == layout_timer) {
                let remapped = HOOK.with(|hook| {
                    let mut hook = hook.borrow_mut();
                    let state = hook.as_mut()?;
                    let read = foreground_layout();
                    on_layout(
                        &mut layout,
                        read,
                        &mut state.matcher,
                        &keys,
                        vk_on,
                        &mut state.out,
                    )
                    .then(|| {
                        // Copied and cleared, not taken, as below.
                        let edges = state.out.clone();
                        state.out.clear();
                        (edges, state.matcher.registrations(&actions))
                    })
                });
                if let Some((edges, now)) = remapped
                    && (edges
                        .into_iter()
                        .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
                        || !answer(now, &mut answered, generation, &events))
                {
                    gone = true;
                    break;
                }
                continue;
            }
            if msg.message == WM_TIMER {
                let released = HOOK.with(|hook| {
                    let mut hook = hook.borrow_mut();
                    let state = hook.as_mut()?;
                    handle = on_timer(
                        handle,
                        set_hook,
                        unhook,
                        &mut state.matcher,
                        key_down,
                        &mut state.out,
                    );
                    // Copied and cleared, not taken: the procedure's buffer keeps its room (no allocation in the
                    // hook).
                    let edges = state.out.clone();
                    state.out.clear();
                    Some(edges)
                });
                if released
                    .into_iter()
                    .flatten()
                    .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
                {
                    gone = true;
                    break;
                }
                continue;
            }
            if let Some(event) = edge_of(&msg)
                && events.send(event).is_err()
            {
                // The app is gone when its end of the channel is: the hook stops.
                gone = true;
                break;
            }
        }
        lock(&running).thread = None;
        // SAFETY: the timers and the WinEvent hook set above, on this thread (a null one was never set).
        unsafe {
            KillTimer(std::ptr::null_mut(), timer);
            KillTimer(std::ptr::null_mut(), layout_timer);
            if !foreground_hook.is_null() {
                UnhookWinEvent(foreground_hook);
            }
        }
        unhook(handle);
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
            let (keys, events, r, a) = (
                keys.clone(),
                self.events.clone(),
                running.clone(),
                actions.clone(),
            );
            let spawned = std::thread::Builder::new()
                .name("dilla-global-keys".into())
                .spawn(move || run(keys, a, generation, events, r));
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
    use super::super::VoiceKeys;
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

    /// What `VkKeyScanExW` answers on the US layout: `(vk, shift state)`.
    fn us(c: char) -> Option<(u32, u8)> {
        let unshifted = [
            (';', 0xBA),
            ('=', 0xBB),
            (',', 0xBC),
            ('-', 0xBD),
            ('.', 0xBE),
            ('/', 0xBF),
            ('`', 0xC0),
            ('[', 0xDB),
            ('\\', 0xDC),
            (']', 0xDD),
            ('\'', 0xDE),
        ];
        match c {
            'a'..='z' => Some((u32::from(c.to_ascii_uppercase()), 0)),
            '0'..='9' => Some((u32::from(c), 0)),
            '+' => Some((0xBB, 1)),
            _ => unshifted
                .iter()
                .find(|(p, _)| *p == c)
                .map(|(_, vk)| (*vk, 0)),
        }
    }

    /// What `VkKeyScanExW` answers on the Swedish layout: `+`, `-` and `§` unshifted at their own keys, `ö` too, `/`
    /// only with Shift (Shift+7).
    fn swedish(c: char) -> Option<(u32, u8)> {
        match c {
            'a'..='z' => Some((u32::from(c.to_ascii_uppercase()), 0)),
            '0'..='9' => Some((u32::from(c), 0)),
            '+' => Some((0xBB, 0)),
            '-' => Some((0xBD, 0)),
            '§' => Some((0xDC, 0)),
            'ö' => Some((0xC0, 0)),
            'ä' => Some((0xDE, 0)),
            'å' => Some((0xDD, 0)),
            ',' => Some((0xBC, 0)),
            '.' => Some((0xBE, 0)),
            '/' => Some((0x37, 1)),
            '@' => Some((0x32, 6)),
            _ => None,
        }
    }

    /// What `MapVirtualKeyExW` answers on the US layout: the virtual-key code at a scan code.
    fn on_us(scan: u32) -> Option<u32> {
        let (c, _, _) = super::super::US_KEYS.iter().find(|(_, s, _)| *s == scan)?;
        us(*c).map(|(vk, _)| vk)
    }

    /// What `MapVirtualKeyExW` answers on the Swedish layout: the US `/` key (scan 0x35) is `-` (`VK_OEM_MINUS`), the
    /// US `-` key is `+` (`VK_OEM_PLUS`); letters and digits as on US.
    fn on_swedish(scan: u32) -> Option<u32> {
        match scan {
            0x35 => Some(0xBD),
            0x0C => Some(0xBB),
            _ => on_us(scan),
        }
    }

    /// A Russian layout: Cyrillic letters at the letter keys (`ь` where US has M), digits as on US. Its letter keys
    /// keep the US letters' virtual-key codes, as on Windows.
    fn russian(c: char) -> Option<(u32, u8)> {
        match c {
            'ь' => Some((0x4D, 0)),
            'в' => Some((0x44, 0)),
            '0'..='9' => Some((u32::from(c), 0)),
            _ => None,
        }
    }

    /// An AZERTY layout: the digits only with Shift, `&` and `é` unshifted on the top row, `a` at the US Q key.
    fn azerty(c: char) -> Option<(u32, u8)> {
        match c {
            '1' => Some((0x31, 1)),
            '2' => Some((0x32, 1)),
            '&' => Some((0x31, 0)),
            'é' => Some((0x32, 0)),
            'a' => Some((0x41, 0)),
            'm' => Some((0xBA, 0)),
            _ => None,
        }
    }

    /// The mute action pressed by Ctrl (and Shift when `shift`) and the key `vk`, on a matcher of `key_of`.
    fn presses_mute(chord: &str, key_of: impl Fn(&str) -> Option<u32>, vk: u32) -> bool {
        let mut m = Matcher::with(&mute_on(chord), key_of, modifier_of_vk, false);
        let mut out = Vec::new();
        m.feed(0xA2, 0xA2, true, false, &mut out);
        if chord.contains("shift") {
            m.feed(0xA0, 0xA0, true, false, &mut out);
        }
        m.feed(vk, vk, true, false, &mut out);
        out == [(VoiceAction::Mute, Edge::Pressed)]
    }

    /// Fix round 2: on AZERTY, mute `ctrl-1` (the US 1 key) and deafen `ctrl-&` (typed by that key) would share a key;
    /// deafen, matched by character, wins.
    #[test]
    fn a_fallback_yields_to_a_character_on_windows() {
        let keys = VoiceKeys {
            mute: "ctrl-1".into(),
            deafen: "ctrl-&".into(),
            ptt: None,
        };
        let mut m = Matcher::with(
            &keys,
            |k| key_vk_at(k, &azerty, &on_us),
            modifier_of_vk,
            false,
        );
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        let mut out = Vec::new();
        m.feed(0xA2, 0xA2, true, false, &mut out);
        m.feed(0x31, 0x31, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Deafen, Edge::Pressed)]);
    }

    fn mute_on(chord: &str) -> VoiceKeys {
        VoiceKeys {
            mute: chord.into(),
            ..VoiceKeys::default()
        }
    }

    /// Spec §4: Swedish `+`, `-` and `§` match at the keys the Swedish layout types them with.
    #[test]
    fn swedish_punctuation_matches_through_the_layout() {
        for (key, vk) in [("+", 0xBB), ("-", 0xBD), ("§", 0xDC)] {
            let keys = mute_on(&format!("ctrl-{key}"));
            let mut m = Matcher::with(
                &keys,
                |k| key_vk_on(k, &swedish, &on_swedish),
                modifier_of_vk,
                false,
            );
            let mut out = Vec::new();
            m.feed(0xA2, 0xA2, true, false, &mut out);
            m.feed(vk, vk, true, false, &mut out);
            assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)], "ctrl-{key}");
            assert!(m.unmapped().is_empty(), "ctrl-{key}");
        }
    }

    /// Spec §4: a character outside ASCII maps where the layout types it; one outside the BMP never does
    /// (`VkKeyScanExW` takes one UTF-16 unit).
    #[test]
    fn non_ascii_maps_on_windows() {
        assert_eq!(key_vk_on("ö", &swedish, &on_swedish), Some(0xC0));
        let keys = mute_on("ctrl-ö");
        let mut m = Matcher::with(
            &keys,
            |k| key_vk_on(k, &swedish, &on_swedish),
            modifier_of_vk,
            false,
        );
        let mut out = Vec::new();
        m.feed(0xA3, 0xA3, true, false, &mut out);
        m.feed(0xC0, 0xC0, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)]);
        assert_eq!(
            key_vk_on("😀", &|_| Some((0x41, 0)), &|_| None),
            None,
            "outside the BMP"
        );
    }

    /// Jonas 2026-12-01 ("Fall back to key position"): a character the layout types only with Shift or AltGr, or not at
    /// all, is read at its US key, as the layout names that key: Swedish `/` (Shift+7) at the US `/` key, which is
    /// Swedish `-`. One a US keyboard does not type without modifiers either (`@`) is not on the layout.
    #[test]
    fn a_character_needing_shift_falls_back_to_its_us_key() {
        assert_eq!(
            key_vk_on("/", &swedish, &on_swedish),
            Some(0xBD),
            "the US / key"
        );
        assert_eq!(
            key_vk_on("@", &swedish, &on_swedish),
            None,
            "AltGr+2, not on US"
        );
        let m = Matcher::with(
            &mute_on("ctrl-@"),
            |k| key_vk_on(k, &swedish, &on_swedish),
            modifier_of_vk,
            false,
        );
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        assert_eq!(
            m.registrations(&[VoiceAction::Mute]),
            [(
                VoiceAction::Mute,
                super::super::Registration::Unsupported(super::super::Unsupported::NotOnLayout)
            )]
        );
        // The named keys and F1-F24 keep their codes whatever the layout says.
        assert_eq!(key_vk_on("f13", &|_| None, &|_| None), Some(0x7C));
        assert_eq!(key_vk_on("space", &|_| None, &|_| None), Some(0x20));
    }

    /// Jonas 2026-12-01: Ctrl+Shift+M works on a Cyrillic layout at the US M key, Ctrl+1 on AZERTY at the US 1 key;
    /// Swedish `å` is read by its character; `å` on the US layout is not on it.
    #[test]
    fn a_character_off_the_layout_keeps_its_us_key_on_windows() {
        assert!(presses_mute(
            "ctrl-shift-m",
            |k| key_vk_on(k, &russian, &on_us),
            0x4D
        ));
        assert!(presses_mute(
            "ctrl-1",
            |k| key_vk_on(k, &azerty, &on_us),
            0x31
        ));
        // AZERTY's own `a` and `m` stay where AZERTY types them.
        assert_eq!(key_vk_on("a", &azerty, &on_us), Some(0x41));
        assert_eq!(key_vk_on("m", &azerty, &on_us), Some(0xBA));
        assert!(presses_mute(
            "ctrl-å",
            |k| key_vk_on(k, &swedish, &on_swedish),
            0xDD
        ));
        let m = Matcher::with(
            &mute_on("ctrl-å"),
            |k| key_vk_on(k, &us, &on_us),
            modifier_of_vk,
            false,
        );
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        assert_eq!(
            m.registrations(&[VoiceAction::Mute]),
            [(
                VoiceAction::Mute,
                super::super::Registration::Unsupported(super::super::Unsupported::NotOnLayout)
            )]
        );
    }

    /// Spec §4: "ctrl-ö" is off the US layout and on the Swedish one once the foreground layout changes; the same
    /// layout read again changes nothing (a held push to talk is let go by a real change only).
    #[test]
    fn a_layout_change_remaps_on_windows() {
        let keys = VoiceKeys {
            mute: "ctrl-ö".into(),
            ptt: Some("f13".into()),
            ..VoiceKeys::default()
        };
        let scan = |layout: &&str, k: &str| {
            if *layout == "sv" {
                key_vk_on(k, &swedish, &on_swedish)
            } else {
                key_vk_on(k, &us, &on_us)
            }
        };
        let mut layout = "us";
        let mut m = Matcher::with(&keys, |k| scan(&layout, k), modifier_of_vk, false);
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        let mut out = Vec::new();
        m.feed(0x7C, 0x7C, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Pressed)]);
        out.clear();
        assert!(
            !on_layout(&mut layout, Some("us"), &mut m, &keys, scan, &mut out),
            "the same layout"
        );
        assert!(
            !on_layout(&mut layout, None, &mut m, &keys, scan, &mut out),
            "no foreground window"
        );
        assert!(out.is_empty(), "push to talk still held");
        assert!(on_layout(
            &mut layout,
            Some("sv"),
            &mut m,
            &keys,
            scan,
            &mut out
        ));
        assert_eq!(layout, "sv");
        assert_eq!(
            out,
            [(VoiceAction::PushToTalk, Edge::Released)],
            "let go on a real change"
        );
        assert!(m.unmapped().is_empty());
        out.clear();
        m.feed(0x7C, 0x7C, false, false, &mut out);
        m.feed(0xA2, 0xA2, true, false, &mut out);
        m.feed(0xC0, 0xC0, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)]);
    }

    /// `VkKeyScanExW`'s answer: the low byte the virtual-key code, the high byte the shift state; -1 no key.
    #[test]
    fn a_scan_answer_splits_into_code_and_shift_state() {
        assert_eq!(split_scan(0x00BB), Some((0xBB, 0)));
        assert_eq!(split_scan(0x0137), Some((0x37, 1)));
        assert_eq!(split_scan(0x0632), Some((0x32, 6)));
        assert_eq!(split_scan(-1), None);
    }

    /// Task 15: a GPUI chord reads as Windows' virtual-key code and the modifiers it needs; a key Windows has no code
    /// for is none.
    #[test]
    fn vk_of_maps_chords() {
        assert_eq!(
            vk_of("ctrl-shift-m", &us, &on_us),
            Some((mods(true, false, true, false), 0x4D))
        );
        assert_eq!(
            vk_of("f13", &us, &on_us),
            Some((HeldModifiers::default(), 0x7C))
        );
        assert_eq!(
            vk_of("f24", &us, &on_us),
            Some((HeldModifiers::default(), 0x87))
        );
        assert_eq!(vk_of("f25", &us, &on_us), None, "Windows has no F25");
        assert_eq!(vk_of("nonsense-key", &us, &on_us), None);
        assert_eq!(
            vk_of("ctrl-é", &us, &on_us),
            None,
            "a layout's own character"
        );
        assert_eq!(
            vk_of("alt-cmd-1", &us, &on_us),
            Some((mods(false, true, false, true), 0x31))
        );
        assert_eq!(
            vk_of("ctrl--", &us, &on_us),
            Some((mods(true, false, false, false), 0xBD))
        );
        assert_eq!(
            vk_of("ctrl-/", &us, &on_us),
            Some((mods(true, false, false, false), 0xBF))
        );
        assert_eq!(
            vk_of("space", &us, &on_us),
            Some((HeldModifiers::default(), 0x20))
        );
        assert_eq!(
            vk_of("pageup", &us, &on_us),
            Some((HeldModifiers::default(), 0x21))
        );
        assert_eq!(
            vk_of("printscreen", &us, &on_us),
            Some((HeldModifiers::default(), 0x2C))
        );
        assert_eq!(
            vk_of("scrolllock", &us, &on_us),
            Some((HeldModifiers::default(), 0x91))
        );
        assert_eq!(
            vk_of("insert", &us, &on_us),
            Some((HeldModifiers::default(), 0x2D))
        );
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
            assert!(key_vk_on(key, &us, &on_us).is_some(), "{key}");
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
        let mut m = Matcher::with(&keys, |k| key_vk_on(k, &us, &on_us), modifier_of_vk, false);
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

    /// Jonas 2026-11-30: a key another program sent (`LLKHF_INJECTED`) is fed like a typed one, down and up, so push to
    /// talk from an AutoHotkey script presses and releases; other messages are not keys.
    #[test]
    fn injected_keys_count() {
        for flags in [0, LLKHF_INJECTED] {
            assert_eq!(key_edge(WM_KEYDOWN, flags), Some(true), "{flags:#x}");
            assert_eq!(key_edge(WM_SYSKEYDOWN, flags), Some(true), "{flags:#x}");
            assert_eq!(key_edge(WM_KEYUP, flags), Some(false), "{flags:#x}");
            assert_eq!(key_edge(WM_SYSKEYUP, flags), Some(false), "{flags:#x}");
            assert_eq!(key_edge(0x0102, flags), None, "WM_CHAR is no key edge");
        }
        // Fed to the matcher, an injected F13 is push to talk until its injected key-up.
        let keys = VoiceKeys {
            ptt: Some("f13".into()),
            ..VoiceKeys::default()
        };
        let mut m = Matcher::with(&keys, |k| key_vk_on(k, &us, &on_us), modifier_of_vk, false);
        let mut out = Vec::new();
        for message in [WM_KEYDOWN, WM_KEYUP] {
            let down = key_edge(message, LLKHF_INJECTED).expect("a key edge");
            m.feed(0x7C, 0x7C, down, false, &mut out);
        }
        assert_eq!(
            out,
            [
                (VoiceAction::PushToTalk, Edge::Pressed),
                (VoiceAction::PushToTalk, Edge::Released)
            ]
        );
    }

    /// Security review of the change: a key a lower-integrity process sent (`LLKHF_LOWER_IL_INJECTED` with
    /// `LLKHF_INJECTED`, e.g. a sandboxed browser's content process) is refused, down and up, so push to talk never opens.
    #[test]
    fn lower_integrity_injected_keys_are_refused() {
        let flags = LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED;
        for message in [WM_KEYDOWN, WM_SYSKEYDOWN, WM_KEYUP, WM_SYSKEYUP] {
            assert_eq!(key_edge(message, flags), None, "{message:#x}");
            assert_eq!(
                key_edge(message, LLKHF_LOWER_IL_INJECTED),
                None,
                "{message:#x}"
            );
        }
    }

    /// Review M1: Windows has no Cmd twin of mute and deafen (Win+Shift+M is Windows' own shortcut).
    #[test]
    fn windows_has_no_win_key_twin() {
        let mut m = Matcher::with(
            &VoiceKeys::default(),
            |k| key_vk_on(k, &us, &on_us),
            modifier_of_vk,
            false,
        );
        let mut out = Vec::new();
        for (vk, down) in [(0x5B, true), (0xA0, true), (0x4D, true), (0x4D, false)] {
            m.feed(vk, vk, down, false, &mut out);
        }
        assert!(out.is_empty(), "Win+Shift+M is not mute");
    }

    /// Review I1, I2: the timer sets a fresh hook before it lets the old one go (a hook Windows removed silently works
    /// again), keeps the old one when no new one can be set, and releases an action whose key went up unseen.
    #[test]
    fn the_timer_sets_the_hook_again_and_resyncs() {
        use std::cell::RefCell;
        let keys = VoiceKeys {
            ptt: Some("f13".into()),
            ..VoiceKeys::default()
        };
        let mut m = Matcher::with(&keys, |k| key_vk_on(k, &us, &on_us), modifier_of_vk, false);
        let mut out = Vec::new();
        m.feed(0x7C, 0x7C, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Pressed)]);
        out.clear();
        let log = RefCell::new(Vec::new());
        let hook = on_timer(
            1,
            || {
                log.borrow_mut().push("set 2");
                Some(2)
            },
            |h| {
                log.borrow_mut()
                    .push(if h == 1 { "unhook 1" } else { "unhook ?" })
            },
            &mut m,
            |_| true,
            &mut out,
        );
        assert_eq!(hook, 2);
        assert_eq!(*log.borrow(), ["set 2", "unhook 1"], "the new hook first");
        assert!(out.is_empty(), "F13 still down: still pressed");
        log.borrow_mut().clear();
        let hook = on_timer(
            hook,
            || None,
            |_| log.borrow_mut().push("unhook"),
            &mut m,
            |vk| vk != 0x7C,
            &mut out,
        );
        assert_eq!(hook, 2, "no new hook: the old one stays");
        assert!(log.borrow().is_empty());
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Released)]);
    }
}
