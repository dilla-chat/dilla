//! The macOS observer (D4, Task 15): a listen-only `CGEventTap` at the HID level on a run-loop thread of its own.
//! Nothing is grabbed and nothing is held up: a listen-only tap only reads, so every key still reaches the app that has
//! the focus. The tap's callback feeds the key to the [`Matcher`](super::Matcher) (its virtual key code, `kVK_*`; a
//! modifier's down or up read from its own device flag, so left and right are apart) and sends only a bound action's
//! edge; matching allocates nothing (the matcher's lists have room to spare) and nothing is logged. The edge goes
//! straight into the UI's channel (review M5): that send never waits, but may allocate now and then (a channel block,
//! the executor's wake), which a listen-only tap can afford since the system does not hold the event for it. A tap the
//! system disabled (`kCGEventTapDisabledByTimeout`, or by user input) is enabled again, after letting go of what was
//! pressed: its key-ups may have been missed. A modifier whose key-up was missed anyway is dropped by the device flags
//! of the next key down (review I2).
//!
//! Input Monitoring withdrawn while the tap runs (review M6) is noticed within a second: the tap ends, what was pressed
//! is let go and the rows say the permission is denied.
//!
//! Observing keys needs the Input Monitoring permission. Turning the switch on asks for it once
//! (`CGPreflightListenEventAccess`, then `CGRequestListenEventAccess`, which shows the system's prompt the first time);
//! the rows say "waiting" until the person answers, and why when it is denied ([`Unsupported::PermissionDenied`]). The
//! thread watches the answer and starts the tap once it is granted.
//!
//! When the tap ends, every action still pressed is released; when it ends on its own (the tap could not be made or the
//! system took it away) the actions are reported unsupported, so push to talk is never left held and the rows say so
//! (review I2).
//!
//! The chord table ([`kvk_of`]) is a plain function, compiled and tested on every platform. `kVK_*` codes are key
//! positions: letters, digits and punctuation are read at the US (ANSI) layout's keys.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};

use super::{Edge, Matcher, Modifier, Registration, Unsupported, VoiceAction};

/// The ANSI keys' codes (`kVK_ANSI_*`), by the character the US layout types with them.
const ANSI: [(char, u32); 47] = [
    ('a', 0x00),
    ('s', 0x01),
    ('d', 0x02),
    ('f', 0x03),
    ('h', 0x04),
    ('g', 0x05),
    ('z', 0x06),
    ('x', 0x07),
    ('c', 0x08),
    ('v', 0x09),
    ('b', 0x0B),
    ('q', 0x0C),
    ('w', 0x0D),
    ('e', 0x0E),
    ('r', 0x0F),
    ('y', 0x10),
    ('t', 0x11),
    ('1', 0x12),
    ('2', 0x13),
    ('3', 0x14),
    ('4', 0x15),
    ('6', 0x16),
    ('5', 0x17),
    ('=', 0x18),
    ('9', 0x19),
    ('7', 0x1A),
    ('-', 0x1B),
    ('8', 0x1C),
    ('0', 0x1D),
    (']', 0x1E),
    ('o', 0x1F),
    ('u', 0x20),
    ('[', 0x21),
    ('i', 0x22),
    ('p', 0x23),
    ('l', 0x25),
    ('j', 0x26),
    ('\'', 0x27),
    ('k', 0x28),
    (';', 0x29),
    ('\\', 0x2A),
    (',', 0x2B),
    ('/', 0x2C),
    ('n', 0x2D),
    ('m', 0x2E),
    ('.', 0x2F),
    ('`', 0x32),
];

/// GPUI's names of a chord's named keys that a Mac keyboard has (`kVK_*`); Insert is the Help key's position, where PC
/// keyboards have it.
const NAMED: [(&str, u32); 17] = [
    ("space", 0x31),     // kVK_Space
    ("enter", 0x24),     // kVK_Return
    ("tab", 0x30),       // kVK_Tab
    ("escape", 0x35),    // kVK_Escape
    ("backspace", 0x33), // kVK_Delete
    ("delete", 0x75),    // kVK_ForwardDelete
    ("insert", 0x72),    // kVK_Help
    ("help", 0x72),      // kVK_Help
    ("home", 0x73),      // kVK_Home
    ("end", 0x77),       // kVK_End
    ("pageup", 0x74),    // kVK_PageUp
    ("pagedown", 0x79),  // kVK_PageDown
    ("up", 0x7E),        // kVK_UpArrow
    ("down", 0x7D),      // kVK_DownArrow
    ("left", 0x7B),      // kVK_LeftArrow
    ("right", 0x7C),     // kVK_RightArrow
    ("clear", 0x47),     // kVK_ANSI_KeypadClear
];

/// `kVK_F1` .. `kVK_F20`.
const FUNCTION: [u32; 20] = [
    0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A,
    0x40, 0x4F, 0x50, 0x5A,
];

/// A chord's key (GPUI's lower-case name) as macOS's virtual key code.
fn key_kvk(key: &str) -> Option<u32> {
    if let Some((_, code)) = NAMED.iter().find(|(k, _)| *k == key) {
        return Some(*code);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
        return n.checked_sub(1).and_then(|i| FUNCTION.get(i)).copied();
    }
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    let c = c.to_ascii_lowercase();
    ANSI.iter().find(|(k, _)| *k == c).map(|(_, code)| *code)
}

/// A GPUI chord (`cmd-shift-m`) as macOS reads it: the modifiers it needs and its key's virtual key code. `None` for a
/// key a Mac keyboard does not have (F21 on, Scroll Lock) or a layout's own character.
#[cfg_attr(not(test), allow(dead_code))]
pub fn kvk_of(chord: &str) -> Option<(HeldModifiers, u32)> {
    let chord = Chord::parse(chord)?;
    let code = key_kvk(&chord.key)?;
    Some((
        HeldModifiers {
            ctrl: chord.ctrl,
            alt: chord.alt,
            meta: chord.cmd,
            shift: chord.shift,
            altgr: false,
        },
        code,
    ))
}

/// The modifier keys' codes, with their device flag (`NX_DEVICE*KEYMASK`) and their class flag (`kCGEventFlagMask*`).
const MODIFIERS: [(u32, Modifier, u64, u64); 8] = [
    (0x3B, Modifier::Ctrl, 0x0000_0001, 0x0004_0000), // kVK_Control
    (0x3E, Modifier::Ctrl, 0x0000_2000, 0x0004_0000), // kVK_RightControl
    (0x38, Modifier::Shift, 0x0000_0002, 0x0002_0000), // kVK_Shift
    (0x3C, Modifier::Shift, 0x0000_0004, 0x0002_0000), // kVK_RightShift
    (0x3A, Modifier::Alt, 0x0000_0020, 0x0008_0000),  // kVK_Option
    (0x3D, Modifier::Alt, 0x0000_0040, 0x0008_0000),  // kVK_RightOption
    (0x37, Modifier::Cmd, 0x0000_0008, 0x0010_0000),  // kVK_Command
    (0x36, Modifier::Cmd, 0x0000_0010, 0x0010_0000),  // kVK_RightCommand
];

/// Every modifier's device flag.
const DEVICE_FLAGS: u64 = 0x0000_207F;

/// The modifier a virtual key code is (left and right apart).
fn modifier_of_kvk(code: u32) -> Option<Modifier> {
    MODIFIERS
        .iter()
        .find(|(c, ..)| *c == code)
        .map(|(_, m, ..)| *m)
}

/// Whether the modifier key `code` of a flags-changed event is down now: its own device flag says so (the class flag
/// stays while the other side's key holds it); an event without any device flag (a synthetic one) is read by its
/// class. `None` for a key that is no chord modifier (Caps Lock, Fn).
fn modifier_down(code: u32, flags: u64) -> Option<bool> {
    let (_, _, device, class) = MODIFIERS.iter().find(|(c, ..)| *c == code)?;
    Some(if flags & DEVICE_FLAGS == 0 {
        flags & class != 0
    } else {
        flags & device != 0
    })
}

/// Review I2: a key goes down with these modifier flags, so a held modifier its flags no longer carry went up unseen
/// (the tap was off for a moment): it is forgotten, and an action that needs it released. Other keys are left as they
/// are (the flags say nothing about them).
fn resync_from_flags(matcher: &mut Matcher, flags: u64, out: &mut Vec<(VoiceAction, Edge)>) {
    matcher.resync(|code| modifier_down(code, flags).unwrap_or(true), out);
}

/// The Input Monitoring permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Granted,
    Denied,
    /// Not answered yet (the prompt is up, or was never shown).
    Undecided,
}

/// The rows' registration for the permission now.
fn registration_for(access: Access) -> Registration {
    match access {
        Access::Granted => Registration::Active,
        Access::Undecided => Registration::NeedsPermission,
        Access::Denied => Registration::Unsupported(Unsupported::PermissionDenied),
    }
}

#[cfg(target_os = "macos")]
pub use tap::Tap;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod tap {
    use std::ffi::c_void;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    use super::super::{
        Backend, Edge, Event, Events, Generation, Matcher, Registration, Unsupported, VoiceAction,
        VoiceKeys,
    };
    use super::{
        Access, key_kvk, modifier_down, modifier_of_kvk, registration_for, resync_from_flags,
    };

    type CFRef = *mut c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightListenEventAccess() -> bool;
        fn CGRequestListenEventAccess() -> bool;
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: unsafe extern "C" fn(CFRef, u32, CFRef, *mut c_void) -> CFRef,
            user_info: *mut c_void,
        ) -> CFRef;
        fn CGEventTapEnable(tap: CFRef, enable: bool);
        fn CGEventGetIntegerValueField(event: CFRef, field: u32) -> i64;
        fn CGEventGetFlags(event: CFRef) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: CFRef;
        fn CFMachPortCreateRunLoopSource(allocator: CFRef, port: CFRef, order: isize) -> CFRef;
        fn CFMachPortInvalidate(port: CFRef);
        fn CFRunLoopGetCurrent() -> CFRef;
        fn CFRunLoopAddSource(run_loop: CFRef, source: CFRef, mode: CFRef);
        fn CFRunLoopRemoveSource(run_loop: CFRef, source: CFRef, mode: CFRef);
        fn CFRunLoopRunInMode(mode: CFRef, seconds: f64, return_after_source_handled: u8) -> i32;
        fn CFRunLoopStop(run_loop: CFRef);
        // Apple's `CFRelease(CFTypeRef)` takes a `const void *`; updater/apply_mac.rs
        // declares it the same way, and two declarations must match.
        fn CFRelease(object: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOHIDCheckAccess(request: u32) -> u32;
    }

    const HID_EVENT_TAP: u32 = 0; // kCGHIDEventTap
    const HEAD_INSERT: u32 = 0; // kCGHeadInsertEventTap
    const LISTEN_ONLY: u32 = 1; // kCGEventTapOptionListenOnly
    const KEY_DOWN: u32 = 10; // kCGEventKeyDown
    const KEY_UP: u32 = 11; // kCGEventKeyUp
    const FLAGS_CHANGED: u32 = 12; // kCGEventFlagsChanged
    const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE; // kCGEventTapDisabledByTimeout
    const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF; // kCGEventTapDisabledByUserInput
    const AUTOREPEAT: u32 = 8; // kCGKeyboardEventAutorepeat
    const KEYCODE: u32 = 9; // kCGKeyboardEventKeycode
    const LISTEN_EVENT: u32 = 1; // kIOHIDRequestTypeListenEvent
    const ACCESS_DENIED: u32 = 1; // kIOHIDAccessTypeDenied
    const RUN_FINISHED: i32 = 1; // kCFRunLoopRunFinished
    const RUN_TIMED_OUT: i32 = 3; // kCFRunLoopRunTimedOut

    /// The permission now; never prompts.
    fn access() -> Access {
        // SAFETY: plain queries (macOS 10.15+) that never prompt.
        unsafe {
            if CGPreflightListenEventAccess() {
                Access::Granted
            } else if IOHIDCheckAccess(LISTEN_EVENT) == ACCESS_DENIED {
                Access::Denied
            } else {
                Access::Undecided
            }
        }
    }

    /// The tap's thread, as [`Tap::clear`] reaches it: its run loop (so a stop can end it) and whether it was stopped
    /// (so its end is not reported as a failure). The condition wakes a thread waiting for the permission.
    #[derive(Default)]
    struct Shared {
        run_loop: Option<usize>,
        stopped: bool,
    }

    type Running = Arc<(Mutex<Shared>, Condvar)>;

    fn lock(running: &Running) -> std::sync::MutexGuard<'_, Shared> {
        running
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn all(
        actions: &[VoiceAction],
        registration: &Registration,
    ) -> Vec<(VoiceAction, Registration)> {
        actions.iter().map(|a| (*a, registration.clone())).collect()
    }

    /// The callback's state, on the tap's thread only.
    struct Context {
        matcher: Matcher,
        out: Vec<(VoiceAction, Edge)>,
        events: Events,
        port: CFRef,
        /// The app's end of the channel is gone.
        gone: bool,
    }

    /// The tap's callback. It compares and forwards: no allocation, no lock, no log. A listen-only tap's answer is
    /// ignored; the event goes on whatever happens.
    unsafe extern "C" fn callback(
        _proxy: CFRef,
        kind: u32,
        event: CFRef,
        info: *mut c_void,
    ) -> CFRef {
        // SAFETY: `info` is the thread's Context, which outlives the tap (it is freed only after the port is
        // invalidated), and the callback runs on that thread only.
        let cx = unsafe { &mut *info.cast::<Context>() };
        match kind {
            DISABLED_BY_TIMEOUT | DISABLED_BY_USER_INPUT => {
                // Key-ups may have been missed while it was off: nothing stays pressed.
                cx.matcher.release_all(&mut cx.out);
                // SAFETY: the thread's own tap.
                unsafe { CGEventTapEnable(cx.port, true) };
            }
            KEY_DOWN | KEY_UP => {
                // SAFETY: a keyboard event of this call.
                let (code, repeat, flags) = unsafe {
                    (
                        CGEventGetIntegerValueField(event, KEYCODE),
                        CGEventGetIntegerValueField(event, AUTOREPEAT) != 0,
                        CGEventGetFlags(event),
                    )
                };
                let code = u32::try_from(code).unwrap_or(u32::MAX);
                if kind == KEY_DOWN && cx.matcher.is_chord_key(code) {
                    resync_from_flags(&mut cx.matcher, flags, &mut cx.out);
                }
                cx.matcher
                    .feed(code, code, kind == KEY_DOWN, repeat, &mut cx.out);
            }
            FLAGS_CHANGED => {
                // SAFETY: as above.
                let (code, flags) = unsafe {
                    (
                        CGEventGetIntegerValueField(event, KEYCODE),
                        CGEventGetFlags(event),
                    )
                };
                let code = u32::try_from(code).unwrap_or(u32::MAX);
                if let Some(down) = modifier_down(code, flags) {
                    cx.matcher.feed(code, code, down, false, &mut cx.out);
                }
            }
            _ => {}
        }
        for (action, edge) in cx.out.drain(..) {
            if cx.events.send(Event::Key(action, edge)).is_err() && !cx.gone {
                cx.gone = true;
                // SAFETY: this thread's own run loop.
                unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
            }
        }
        event
    }

    /// The thread: waits for the permission (the rows follow its answer), then runs the tap until [`Tap::clear`] stops
    /// it or the app is gone.
    fn run(
        matcher: Matcher,
        actions: Vec<VoiceAction>,
        generation: Generation,
        events: Events,
        running: Running,
        mut shown: Registration,
    ) {
        // The permission: checked once a second while it is not granted, or until the switch goes off.
        loop {
            let now = access();
            if now == Access::Granted {
                break;
            }
            let registration = registration_for(now);
            let shared = lock(&running);
            if shared.stopped {
                return;
            }
            if registration != shown {
                let _ = events.send(Event::Registered(generation, all(&actions, &registration)));
                shown = registration;
            }
            let (shared, _) = running
                .1
                .wait_timeout(shared, Duration::from_secs(1))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if shared.stopped {
                return;
            }
        }
        let context = Box::into_raw(Box::new(Context {
            matcher,
            out: Vec::with_capacity(8),
            events: events.clone(),
            port: std::ptr::null_mut(),
            gone: false,
        }));
        let mask = (1u64 << KEY_DOWN) | (1u64 << KEY_UP) | (1u64 << FLAGS_CHANGED);
        // SAFETY: the callback and its Context are this thread's; the Context is freed only after the port is
        // invalidated below.
        let port = unsafe {
            CGEventTapCreate(
                HID_EVENT_TAP,
                HEAD_INSERT,
                LISTEN_ONLY,
                mask,
                callback,
                context.cast(),
            )
        };
        let ended = |context: *mut Context| {
            // SAFETY: made by Box::into_raw above, freed once, after the tap is gone.
            let mut context = unsafe { Box::from_raw(context) };
            context.matcher.release_all(&mut context.out);
            for (action, edge) in context.out.drain(..) {
                let _ = events.send(Event::Key(action, edge));
            }
            if !context.gone && !lock(&running).stopped {
                let why = match access() {
                    Access::Granted => Unsupported::NoBackend,
                    _ => Unsupported::PermissionDenied,
                };
                let _ = events.send(Event::Registered(
                    generation,
                    all(&actions, &Registration::Unsupported(why)),
                ));
            }
        };
        if port.is_null() {
            ended(context);
            return;
        }
        // SAFETY: the port was just made; its run-loop source goes on this thread's run loop.
        let (run_loop, source) = unsafe {
            (*context).port = port;
            let source = CFMachPortCreateRunLoopSource(std::ptr::null_mut(), port, 0);
            let run_loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(run_loop, source, kCFRunLoopDefaultMode);
            CGEventTapEnable(port, true);
            (run_loop, source)
        };
        let stopped = {
            let mut shared = lock(&running);
            shared.run_loop = Some(run_loop as usize);
            shared.stopped
        };
        if !stopped && shown != Registration::Active {
            let _ = events.send(Event::Registered(
                generation,
                all(&actions, &Registration::Active),
            ));
        }
        // A stop that lands just before the run loop starts would be lost (each run starts unstopped), so the loop
        // runs a second at a time and looks at the flag between.
        if !stopped {
            loop {
                // SAFETY: this thread's own run loop.
                let result = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 1.0, 0) };
                // SAFETY: the callback has returned; the Context is read on its own thread.
                if unsafe { (*context).gone } || lock(&running).stopped || result == RUN_FINISHED {
                    break;
                }
                // Review M6: Input Monitoring withdrawn while running leaves the tap silent; checked once a slice,
                // the tap ends and its end reports the permission denied.
                if result == RUN_TIMED_OUT && access() != Access::Granted {
                    break;
                }
            }
        }
        lock(&running).run_loop = None;
        // SAFETY: the tap's port and source made above, let go once; no callback runs after the invalidation.
        unsafe {
            CFRunLoopRemoveSource(run_loop, source, kCFRunLoopDefaultMode);
            CFMachPortInvalidate(port);
            CFRelease(source);
            CFRelease(port);
        }
        ended(context);
    }

    pub struct Tap {
        events: Events,
        running: Option<Running>,
        /// The permission was asked for (once per switch-on: turning the switch off drops the backend).
        asked: bool,
    }

    impl Tap {
        pub fn new(events: Events) -> Self {
            Self {
                events,
                running: None,
                asked: false,
            }
        }
    }

    impl Backend for Tap {
        fn register(
            &mut self,
            keys: &VoiceKeys,
            generation: Generation,
        ) -> Vec<(VoiceAction, Registration)> {
            self.clear();
            let actions: Vec<VoiceAction> =
                super::super::bound_actions(keys).map(|(a, _)| a).collect();
            let mut now = access();
            if now != Access::Granted && !self.asked {
                self.asked = true;
                // SAFETY: shows the system's prompt the first time only; it never waits for the answer.
                if unsafe { CGRequestListenEventAccess() } {
                    now = Access::Granted;
                }
            }
            let registration = registration_for(now);
            let running: Running = Arc::default();
            let (matcher, events, r, a, shown) = (
                Matcher::with(keys, key_kvk, modifier_of_kvk, true),
                self.events.clone(),
                running.clone(),
                actions.clone(),
                registration.clone(),
            );
            let spawned = std::thread::Builder::new()
                .name("dilla-global-keys".into())
                .spawn(move || run(matcher, a, generation, events, r, shown));
            if spawned.is_err() {
                return all(&actions, &Registration::Unsupported(Unsupported::NoBackend));
            }
            self.running = Some(running);
            all(&actions, &registration)
        }

        fn clear(&mut self) {
            let Some(running) = self.running.take() else {
                return;
            };
            let mut shared = lock(&running);
            shared.stopped = true;
            running.1.notify_all();
            if let Some(run_loop) = shared.run_loop {
                // SAFETY: the thread clears its run loop under this lock before it ends, so it is still running; a
                // stop from another thread is what CFRunLoopStop is for.
                unsafe { CFRunLoopStop(run_loop as CFRef) };
            }
        }
    }

    impl Drop for Tap {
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

    /// Task 15: a GPUI chord reads as macOS's virtual key code (`kVK_*`, the key's ANSI position) and the modifiers it
    /// needs; a key a Mac keyboard does not have is none.
    #[test]
    fn kvk_of_maps_chords() {
        assert_eq!(
            kvk_of("cmd-shift-m"),
            Some((mods(false, false, true, true), 0x2E))
        );
        assert_eq!(
            kvk_of("ctrl-shift-m"),
            Some((mods(true, false, true, false), 0x2E))
        );
        assert_eq!(kvk_of("a"), Some((HeldModifiers::default(), 0x00)));
        assert_eq!(
            kvk_of("alt-d"),
            Some((mods(false, true, false, false), 0x02))
        );
        assert_eq!(kvk_of("f13"), Some((HeldModifiers::default(), 0x69)));
        assert_eq!(kvk_of("f1"), Some((HeldModifiers::default(), 0x7A)));
        assert_eq!(kvk_of("f20"), Some((HeldModifiers::default(), 0x5A)));
        assert_eq!(kvk_of("f21"), None, "no F21 on a Mac");
        assert_eq!(kvk_of("5"), Some((HeldModifiers::default(), 0x17)));
        assert_eq!(kvk_of("0"), Some((HeldModifiers::default(), 0x1D)));
        assert_eq!(
            kvk_of("ctrl--"),
            Some((mods(true, false, false, false), 0x1B))
        );
        assert_eq!(
            kvk_of("cmd-`"),
            Some((mods(false, false, false, true), 0x32))
        );
        assert_eq!(kvk_of("space"), Some((HeldModifiers::default(), 0x31)));
        assert_eq!(kvk_of("enter"), Some((HeldModifiers::default(), 0x24)));
        assert_eq!(kvk_of("backspace"), Some((HeldModifiers::default(), 0x33)));
        assert_eq!(kvk_of("delete"), Some((HeldModifiers::default(), 0x75)));
        assert_eq!(kvk_of("pageup"), Some((HeldModifiers::default(), 0x74)));
        assert_eq!(kvk_of("scrolllock"), None, "a Mac has no Scroll Lock");
        assert_eq!(kvk_of("nonsense-key"), None);
        assert_eq!(kvk_of("ctrl-é"), None, "a layout's own character");
        // Every letter has its own code.
        let mut codes: Vec<u32> = ('a'..='z')
            .map(|c| key_kvk(&c.to_string()).unwrap_or(u32::MAX))
            .collect();
        assert!(codes.iter().all(|c| *c != u32::MAX));
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 26);
    }

    /// The tap's side: left and right modifiers by their codes, each one's own device flag telling down from up.
    #[test]
    fn mac_modifiers_are_told_by_their_codes_and_flags() {
        assert_eq!(modifier_of_kvk(0x3B), Some(Modifier::Ctrl));
        assert_eq!(modifier_of_kvk(0x3E), Some(Modifier::Ctrl));
        assert_eq!(modifier_of_kvk(0x38), Some(Modifier::Shift));
        assert_eq!(modifier_of_kvk(0x3C), Some(Modifier::Shift));
        assert_eq!(modifier_of_kvk(0x3A), Some(Modifier::Alt));
        assert_eq!(modifier_of_kvk(0x3D), Some(Modifier::Alt));
        assert_eq!(modifier_of_kvk(0x37), Some(Modifier::Cmd));
        assert_eq!(modifier_of_kvk(0x36), Some(Modifier::Cmd));
        assert_eq!(modifier_of_kvk(0x2E), None);
        // Left Shift down (its device bit and Shift's class bit), then right Shift down too, then left Shift up while
        // the right one still holds Shift's class bit.
        let shift = 0x0002_0000;
        assert_eq!(modifier_down(0x38, shift | 0x2), Some(true));
        assert_eq!(modifier_down(0x3C, shift | 0x2 | 0x4), Some(true));
        assert_eq!(modifier_down(0x38, shift | 0x4), Some(false));
        assert_eq!(modifier_down(0x3C, 0), Some(false));
        // Without device bits (a synthetic event) the class bit tells it.
        assert_eq!(modifier_down(0x3B, 0x0004_0000), Some(true));
        assert_eq!(modifier_down(0x3B, 0), Some(false));
        // Caps Lock and Fn are no chord modifier.
        assert_eq!(modifier_down(0x39, 0x0001_0000), None);
        assert_eq!(modifier_down(0x3F, 0x0080_0000), None);
    }

    /// Input Monitoring: granted observes, undecided waits for the person (the row says so), denied says why.
    #[test]
    fn input_monitoring_gives_the_row() {
        assert_eq!(registration_for(Access::Granted), Registration::Active);
        assert_eq!(
            registration_for(Access::Undecided),
            Registration::NeedsPermission
        );
        assert_eq!(
            registration_for(Access::Denied),
            Registration::Unsupported(Unsupported::PermissionDenied)
        );
    }

    /// The matcher fed the tap's codes: Cmd+Shift+M is mute (mute's Cmd twin), F13 push to talk.
    #[test]
    fn the_matcher_reads_mac_codes() {
        let keys = VoiceKeys {
            ptt: Some("f13".into()),
            ..VoiceKeys::default()
        };
        let mut m = Matcher::with(&keys, key_kvk, modifier_of_kvk, true);
        let mut feed = |code: u32, down: bool| {
            let mut out = Vec::new();
            m.feed(code, code, down, false, &mut out);
            out
        };
        assert!(feed(0x37, true).is_empty());
        assert!(feed(0x38, true).is_empty());
        assert_eq!(feed(0x2E, true), [(VoiceAction::Mute, Edge::Pressed)]);
        assert_eq!(
            feed(0x37, false),
            [(VoiceAction::Mute, Edge::Released)],
            "Cmd let go first"
        );
        assert!(feed(0x2E, false).is_empty());
        assert!(feed(0x38, false).is_empty());
        assert_eq!(feed(0x69, true), [(VoiceAction::PushToTalk, Edge::Pressed)]);
        assert_eq!(
            feed(0x69, false),
            [(VoiceAction::PushToTalk, Edge::Released)]
        );
    }

    /// Review I2: a modifier whose up the tap missed is dropped by the flags of the next key down, so the chord matches.
    #[test]
    fn a_key_down_s_flags_drop_a_stale_modifier() {
        let mut m = Matcher::with(&VoiceKeys::default(), key_kvk, modifier_of_kvk, true);
        let mut out = Vec::new();
        // Cmd down, its up missed; then Ctrl and Shift.
        for code in [0x37, 0x3B, 0x38] {
            m.feed(code, code, true, false, &mut out);
        }
        // M goes down with only Ctrl and Shift in its flags.
        let flags = 0x0004_0000 | 0x0002_0000 | 0x1 | 0x2;
        resync_from_flags(&mut m, flags, &mut out);
        m.feed(0x2E, 0x2E, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)]);
    }
}
