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
//! The chord table ([`kvk_of`], [`key_kvk_on`]) is a plain function of the layout, compiled and tested on every
//! platform. `kVK_*` codes are key positions: the named and function keys have fixed ones, and a character is read
//! where the current input source types it ([`UcTable`]: `TISCopyCurrentKeyboardLayoutInputSource` and
//! `UCKeyTranslate`, spec §4), so AZERTY's A is the key AZERTY types it with. A character the layout does not type
//! without modifiers is read at its US (`kVK_ANSI_*`) key instead (Jonas 2026-12-01, "Fall back to key position":
//! Cmd+Shift+M on Russian, Ctrl+1 on AZERTY). TIS is called on the main thread only
//! (macOS 14 asserts the main queue): the table is built there when the switch goes on and again on
//! `kTISNotifySelectedKeyboardInputSourceChanged` (the distributed notification center, observed on the main run
//! loop), and sent to the tap's thread, which remaps the chords between run-loop slices, never in the tap's callback.
//! Nothing about the layout or the keys is logged.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use dilla_client::features::voice_prefs::ptt::{Chord, HeldModifiers};

use super::{Edge, KeyAt, Matcher, Modifier, Registration, Unsupported, VoiceAction};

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

/// The keyboard layout in use as a table (spec §4): the character each key (`kVK_*` 0x00..=0x7E) types without
/// modifiers and without dead keys, lower-cased. A key that types nothing or a control character (Return, an arrow, a
/// function key) is left out, and so is the number pad; a character two keys type is read at the lower code. Built on
/// the main thread from the current input source (`UcTable::current`, macOS only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct UcTable(Vec<(char, u32)>);

/// The last key code a table reads (`kVK_UpArrow`); the keys above it are not on a Mac keyboard.
const LAST_KEY: u16 = 0x7E;

/// The number pad's keys (`kVK_ANSI_Keypad*`): left out of a table (fix round 2), since a MacBook has no pad and a
/// character only the pad types falls back to its US key on the main block instead.
const KEYPAD: [u32; 18] = [
    0x41, 0x43, 0x45, 0x47, 0x4B, 0x4C, 0x4E, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59,
    0x5B, 0x5C,
];

/// `c` lower-cased when that is one character, as GPUI writes a chord's key.
fn lower(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

impl UcTable {
    /// The table of each key code's character (`None`: it types none), in code order; the number pad is left out.
    fn from_keys(keys: impl IntoIterator<Item = (u32, Option<char>)>) -> Self {
        let mut table: Vec<(char, u32)> = Vec::new();
        for (code, c) in keys {
            if KEYPAD.contains(&code) {
                continue;
            }
            let Some(c) = c.filter(|c| !c.is_control()).map(lower) else {
                continue;
            };
            if !table.iter().any(|(t, _)| *t == c) {
                table.push((c, code));
            }
        }
        Self(table)
    }

    /// The key code that types `c`.
    fn code(&self, c: char) -> Option<u32> {
        self.0.iter().find(|(t, _)| *t == c).map(|(_, code)| *code)
    }
}

/// `UCKeyTranslate`'s answer as one character: `None` for nothing, two characters or a lone surrogate.
fn char_of(units: &[u16]) -> Option<char> {
    let mut chars = char::decode_utf16(units.iter().copied());
    match (chars.next(), chars.next()) {
        (Some(Ok(c)), None) => Some(c),
        _ => None,
    }
}

/// The newest of the tables the main thread sent since the last look (a burst of input source changes remaps once).
fn latest(tables: &std::sync::mpsc::Receiver<UcTable>) -> Option<UcTable> {
    tables.try_iter().last()
}

/// A chord's key (GPUI's lower-case name) as macOS's virtual key code on the layout `table` reads (spec §4). The named
/// keys and F1-F20 have fixed codes (key positions); a character is read where the layout types it without modifiers,
/// or else at its US key ([`super::us_key`], Jonas 2026-12-01). One a US keyboard does not type either is not on the
/// layout.
fn key_kvk_at(key: &str, table: &UcTable) -> Option<KeyAt> {
    if let Some((_, code)) = NAMED.iter().find(|(k, _)| *k == key) {
        return Some(KeyAt::Char(*code));
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
        return n
            .checked_sub(1)
            .and_then(|i| FUNCTION.get(i))
            .map(|code| KeyAt::Char(*code));
    }
    let mut chars = key.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    table
        .code(lower(c))
        .map(KeyAt::Char)
        .or_else(|| super::us_key(key).map(|us| KeyAt::Us(us.kvk)))
}

/// [`key_kvk_at`]'s key code, wherever it was found.
fn key_kvk_on(key: &str, table: &UcTable) -> Option<u32> {
    key_kvk_at(key, table).map(KeyAt::code)
}

/// The tap thread's look at the tables between run-loop slices (review Minor 1): the newest table the main thread sent
/// remaps the chords, outside the tap's callback (remapping allocates). Every pressed action is released into `out`
/// (Review Focus 4); held modifiers stay known. Returns whether it remapped.
fn on_tables(
    tables: &std::sync::mpsc::Receiver<UcTable>,
    matcher: &mut Matcher,
    keys: &super::VoiceKeys,
    out: &mut Vec<(VoiceAction, Edge)>,
) -> bool {
    let Some(table) = latest(tables) else {
        return false;
    };
    matcher.relayout(keys, |key| key_kvk_at(key, &table), out);
    true
}

/// A GPUI chord (`cmd-shift-m`) as macOS reads it on the layout `table`: the modifiers it needs and its key's virtual
/// key code. `None` for a key a Mac keyboard does not have (F21 on, Scroll Lock) or a character the layout lacks.
#[cfg_attr(not(test), allow(dead_code))]
pub fn kvk_of(chord: &str, table: &UcTable) -> Option<(HeldModifiers, u32)> {
    let chord = Chord::parse(chord)?;
    let code = key_kvk_on(&chord.key, table)?;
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
    use std::ffi::{c_ulong, c_void};
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    use objc2::MainThreadMarker;

    use super::super::{
        Backend, Edge, Event, Events, Generation, Matcher, Registration, Unsupported, VoiceAction,
        VoiceKeys, answer,
    };
    use super::{
        Access, LAST_KEY, UcTable, char_of, key_kvk_at, modifier_down, modifier_of_kvk, on_tables,
        registration_for, resync_from_flags,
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
        // `const UInt8 *CFDataGetBytePtr(CFDataRef theData)`.
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        // `CFNotificationCenterRef CFNotificationCenterGetDistributedCenter(void)`.
        fn CFNotificationCenterGetDistributedCenter() -> CFRef;
        // `void CFNotificationCenterAddObserver(CFNotificationCenterRef center, const void *observer,
        // CFNotificationCallback callBack, CFStringRef name, const void *object,
        // CFNotificationSuspensionBehavior suspensionBehavior)`; the behaviour is a CFIndex.
        fn CFNotificationCenterAddObserver(
            center: CFRef,
            observer: *const c_void,
            callback: unsafe extern "C" fn(CFRef, *mut c_void, CFRef, *const c_void, CFRef),
            name: CFRef,
            object: *const c_void,
            suspension_behavior: isize,
        );
        // `void CFNotificationCenterRemoveObserver(CFNotificationCenterRef center, const void *observer,
        // CFNotificationName name, const void *object)`.
        fn CFNotificationCenterRemoveObserver(
            center: CFRef,
            observer: *const c_void,
            name: CFRef,
            object: *const c_void,
        );
    }

    // HIToolbox (TextInputSources.h) and CarbonCore (UnicodeUtilities.h), through the Carbon umbrella.
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        // `extern const CFStringRef kTISPropertyUnicodeKeyLayoutData`.
        static kTISPropertyUnicodeKeyLayoutData: CFRef;
        // `extern const CFStringRef kTISNotifySelectedKeyboardInputSourceChanged`.
        static kTISNotifySelectedKeyboardInputSourceChanged: CFRef;
        // `TISInputSourceRef TISCopyCurrentKeyboardLayoutInputSource(void)` (a +1 reference).
        fn TISCopyCurrentKeyboardLayoutInputSource() -> CFRef;
        // `TISInputSourceRef TISCopyCurrentASCIICapableKeyboardLayoutInputSource(void)` (a +1 reference).
        fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> CFRef;
        // `void *TISGetInputSourceProperty(TISInputSourceRef inputSource, CFStringRef propertyKey)` (not retained).
        fn TISGetInputSourceProperty(input_source: CFRef, property_key: CFRef) -> *mut c_void;
        // `UInt8 LMGetKbdType(void)`.
        fn LMGetKbdType() -> u8;
        // `OSStatus UCKeyTranslate(const UCKeyboardLayout *keyLayoutPtr, UInt16 virtualKeyCode, UInt16 keyAction,
        // UInt32 modifierKeyState, UInt32 keyboardType, OptionBits keyTranslateOptions, UInt32 *deadKeyState,
        // UniCharCount maxStringLength, UniCharCount *actualStringLength, UniChar unicodeString[])`; UniCharCount is
        // an `unsigned long`, OptionBits a UInt32, UniChar a UInt16.
        fn UCKeyTranslate(
            key_layout: *const c_void,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: c_ulong,
            actual_string_length: *mut c_ulong,
            unicode_string: *mut u16,
        ) -> i32;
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
    const KEY_ACTION_DOWN: u16 = 0; // kUCKeyActionDown
    const NO_DEAD_KEYS: u32 = 1; // kUCKeyTranslateNoDeadKeysMask (1 << kUCKeyTranslateNoDeadKeysBit, bit 0)
    const DELIVER_IMMEDIATELY: isize = 4; // CFNotificationSuspensionBehaviorDeliverImmediately

    /// The `uchr` data of an input source, borrowed from it (null when it has none or there is no source).
    ///
    /// # Safety
    /// `source` is null or a live TISInputSourceRef; main thread only.
    unsafe fn layout_data(source: CFRef) -> *const c_void {
        if source.is_null() {
            return std::ptr::null();
        }
        // SAFETY: a live source and a property key the framework exports; the answer is not retained.
        unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) }
    }

    /// What `code` types on the layout `layout` (a `UCKeyboardLayout`) without modifiers and without dead keys.
    ///
    /// # Safety
    /// `layout` points at a live `uchr` layout.
    unsafe fn translate(layout: *const u8, code: u16, keyboard: u32) -> Option<char> {
        let mut dead: u32 = 0;
        let mut length: c_ulong = 0;
        let mut units = [0u16; 4];
        // SAFETY: the buffer holds `units.len()` UniChars and `length` says how many were written.
        let status = unsafe {
            UCKeyTranslate(
                layout.cast(),
                code,
                KEY_ACTION_DOWN,
                0,
                keyboard,
                NO_DEAD_KEYS,
                &mut dead,
                units.len() as c_ulong,
                &mut length,
                units.as_mut_ptr(),
            )
        };
        if status != 0 {
            return None;
        }
        char_of(units.get(..usize::try_from(length).ok()?)?)
    }

    impl UcTable {
        /// The current keyboard input source's table (an ASCII-capable one when the current has no `uchr` data, as an
        /// input method may). TIS runs on the main thread only (macOS 14 asserts the main queue), which the marker
        /// proves. Nothing is logged.
        pub(super) fn current(_main: MainThreadMarker) -> Self {
            // SAFETY: main thread; each source copied here is released once below, after its layout data (borrowed
            // from it) is last read.
            unsafe {
                let mut source = TISCopyCurrentKeyboardLayoutInputSource();
                let mut data = layout_data(source);
                if data.is_null() {
                    if !source.is_null() {
                        CFRelease(source);
                    }
                    source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource();
                    data = layout_data(source);
                }
                let table = if data.is_null() {
                    Self::default()
                } else {
                    let layout = CFDataGetBytePtr(data);
                    let keyboard = u32::from(LMGetKbdType());
                    Self::from_keys(
                        (0..=LAST_KEY)
                            .map(|code| (u32::from(code), translate(layout, code, keyboard))),
                    )
                };
                if !source.is_null() {
                    CFRelease(source);
                }
                table
            }
        }
    }

    /// What the input-source observer needs on the main thread: where the new table goes, and the tap's run loop to
    /// wake so it remaps at once.
    struct Observer {
        tables: Sender<UcTable>,
        running: Running,
    }

    /// `kTISNotifySelectedKeyboardInputSourceChanged`: the current input source changed. It runs on the main run loop
    /// (the observer was added there); the table is built there and sent to the tap's thread.
    unsafe extern "C" fn input_source_changed(
        _center: CFRef,
        observer: *mut c_void,
        _name: CFRef,
        _object: *const c_void,
        _info: CFRef,
    ) {
        // SAFETY: `observer` is the Tap's boxed Observer, removed from the center (on the main thread, where this runs)
        // before it is freed.
        let observer = unsafe { &*observer.cast::<Observer>() };
        if observer
            .tables
            .send(dispatch2::run_on_main(UcTable::current))
            .is_ok()
            && let Some(run_loop) = lock(&observer.running).run_loop
        {
            // SAFETY: the thread clears its run loop under this lock before it ends, so it is still running; a stop
            // from another thread is what CFRunLoopStop is for (the loop runs again after a look at the tables).
            unsafe { CFRunLoopStop(run_loop as CFRef) };
        }
    }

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
    /// it or the app is gone. A table the main thread sends (the input source changed) remaps the chords between
    /// run-loop slices.
    #[allow(clippy::too_many_arguments)]
    fn run(
        keys: VoiceKeys,
        mut matcher: Matcher,
        tables: Receiver<UcTable>,
        actions: Vec<VoiceAction>,
        generation: Generation,
        events: Events,
        running: Running,
        mut answered: Vec<(VoiceAction, Registration)>,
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
            let _ = answer(
                all(&actions, &registration),
                &mut answered,
                generation,
                &events,
            );
            let (shared, _) = running
                .1
                .wait_timeout(shared, Duration::from_secs(1))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if shared.stopped {
                return;
            }
        }
        // An input source change while waiting: nothing is pressed yet, so no edge.
        on_tables(&tables, &mut matcher, &keys, &mut Vec::new());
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
        if !stopped {
            // SAFETY: the callback runs only inside the run loop below; the Context is read on its own thread.
            let now = unsafe { (*context).matcher.registrations(&actions) };
            let _ = answer(now, &mut answered, generation, &events);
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
                // Spec §4: a new input source remaps the chords here, outside the callback.
                // SAFETY: as above; the callback is not running.
                let cx = unsafe { &mut *context };
                if on_tables(&tables, &mut cx.matcher, &keys, &mut cx.out)
                    && (cx
                        .out
                        .drain(..)
                        .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
                        || !answer(
                            cx.matcher.registrations(&actions),
                            &mut answered,
                            generation,
                            &events,
                        ))
                {
                    cx.gone = true;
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
        /// The input-source observer of the running tap, added and removed on the main thread (GPUI's, where the
        /// backend is registered, cleared and dropped).
        observer: Option<*mut Observer>,
        /// The permission was asked for (once per switch-on: turning the switch off drops the backend).
        asked: bool,
    }

    impl Tap {
        pub fn new(events: Events) -> Self {
            Self {
                events,
                running: None,
                observer: None,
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
            // The input source is observed before the first table is read, so a switch in between is not missed.
            let (tables, received) = std::sync::mpsc::channel();
            let observer = Box::into_raw(Box::new(Observer {
                tables,
                running: running.clone(),
            }));
            // SAFETY: the observer stays alive until `clear` removes it from the center; the name is the framework's.
            unsafe {
                CFNotificationCenterAddObserver(
                    CFNotificationCenterGetDistributedCenter(),
                    observer.cast_const().cast(),
                    input_source_changed,
                    kTISNotifySelectedKeyboardInputSourceChanged,
                    std::ptr::null(),
                    DELIVER_IMMEDIATELY,
                );
            }
            self.observer = Some(observer);
            // The layout in use, read on the main thread (where GPUI registers the backend).
            let table = dispatch2::run_on_main(UcTable::current);
            let matcher = Matcher::with(keys, |key| key_kvk_at(key, &table), modifier_of_kvk, true);
            // A chord not on the layout in use is said so once observing works (spec §4).
            let answer = if registration == Registration::Active {
                matcher.registrations(&actions)
            } else {
                all(&actions, &registration)
            };
            let (k, events, r, a, shown) = (
                keys.clone(),
                self.events.clone(),
                running.clone(),
                actions.clone(),
                answer.clone(),
            );
            let spawned = std::thread::Builder::new()
                .name("dilla-global-keys".into())
                .spawn(move || run(k, matcher, received, a, generation, events, r, shown));
            if spawned.is_err() {
                self.clear();
                return all(&actions, &Registration::Unsupported(Unsupported::NoBackend));
            }
            self.running = Some(running);
            answer
        }

        fn clear(&mut self) {
            if let Some(observer) = self.observer.take() {
                // SAFETY: added in `register` on this (the main) thread, where its callback runs too, so none is
                // running now; once removed it is called no more and freed once.
                unsafe {
                    CFNotificationCenterRemoveObserver(
                        CFNotificationCenterGetDistributedCenter(),
                        observer.cast_const().cast(),
                        kTISNotifySelectedKeyboardInputSourceChanged,
                        std::ptr::null(),
                    );
                    drop(Box::from_raw(observer));
                }
            }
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

    /// The US (ANSI) layout's table: the character each key types without modifiers.
    fn us() -> UcTable {
        UcTable::from_keys(
            [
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
            ]
            .map(|(c, code)| (code, Some(c))),
        )
    }

    /// The French (AZERTY) layout's table, the keys that differ from US: A and Q, Z and W swapped, M where US has `;`,
    /// `é` on the 2 key, `,` where US has M.
    fn french() -> UcTable {
        UcTable::from_keys(
            [
                ('q', 0x00),
                ('s', 0x01),
                ('d', 0x02),
                ('w', 0x06),
                ('a', 0x0C),
                ('z', 0x0D),
                ('e', 0x0E),
                ('&', 0x12),
                ('é', 0x13),
                // The number pad types the digits and some punctuation unshifted (fix round 2).
                ('.', 0x41),
                ('/', 0x4B),
                ('-', 0x4E),
                ('=', 0x51),
                ('0', 0x52),
                ('1', 0x53),
                ('2', 0x54),
                ('m', 0x29),
                (',', 0x2E),
                ('n', 0x2D),
            ]
            .map(|(c, code)| (code, Some(c))),
        )
    }

    /// A Russian layout's table: Cyrillic letters at the letter keys (`ь` where US has M, `в` where US has D).
    fn russian() -> UcTable {
        UcTable::from_keys(
            [
                ('ф', 0x00),
                ('в', 0x02),
                ('ь', 0x2E),
                ('1', 0x12),
                ('2', 0x13),
            ]
            .map(|(c, code)| (code, Some(c))),
        )
    }

    /// A Swedish layout's table: `å` where US has `[`, `ö` where US has `;`.
    fn swedish() -> UcTable {
        UcTable::from_keys(
            [('m', 0x2E), ('å', 0x21), ('ö', 0x29), ('-', 0x2C)].map(|(c, code)| (code, Some(c))),
        )
    }

    /// Jonas 2026-12-01 ("Fall back to key position"): Cmd+Shift+M works on Russian at the US M key and Ctrl+1 on
    /// AZERTY at the US 1 key; Swedish `å` is read by its character; `å` on the US layout is not on it.
    #[test]
    fn a_character_off_the_layout_keeps_its_us_key_on_macos() {
        let pressed = |chord: &str, table: &UcTable, held: &[u32], code: u32| {
            let keys = VoiceKeys {
                mute: chord.into(),
                ..VoiceKeys::default()
            };
            let mut m = Matcher::with(&keys, |k| key_kvk_on(k, table), modifier_of_kvk, true);
            let mut out = Vec::new();
            for h in held {
                m.feed(*h, *h, true, false, &mut out);
            }
            m.feed(code, code, true, false, &mut out);
            out == [(VoiceAction::Mute, Edge::Pressed)]
        };
        assert!(pressed("cmd-shift-m", &russian(), &[0x37, 0x38], 0x2E));
        assert!(pressed("ctrl-1", &french(), &[0x3B], 0x12));
        // AZERTY's own `a` stays where AZERTY types it, not at the US A key.
        assert_eq!(key_kvk_on("a", &french()), Some(0x0C));
        assert!(pressed("ctrl-å", &swedish(), &[0x3B], 0x21));
        // Swedish `/` (Shift+7) falls back to the US / key, which types `-` there.
        assert_eq!(key_kvk_on("/", &swedish()), Some(0x2C));
        let keys = VoiceKeys {
            mute: "ctrl-å".into(),
            ..VoiceKeys::default()
        };
        let table = us();
        let m = Matcher::with(&keys, |k| key_kvk_on(k, &table), modifier_of_kvk, true);
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        assert_eq!(
            m.registrations(&[VoiceAction::Mute]),
            [(
                VoiceAction::Mute,
                Registration::Unsupported(Unsupported::NotOnLayout)
            )]
        );
    }

    /// Spec §4: on AZERTY, A is read where AZERTY types it (the US Q key), not at the US A key.
    #[test]
    fn azerty_a_is_read_where_azerty_types_it() {
        let keys = VoiceKeys {
            mute: "cmd-shift-a".into(),
            ..VoiceKeys::default()
        };
        let table = french();
        let mut m = Matcher::with(&keys, |k| key_kvk_on(k, &table), modifier_of_kvk, true);
        let mut out = Vec::new();
        m.feed(0x37, 0x37, true, false, &mut out);
        m.feed(0x38, 0x38, true, false, &mut out);
        m.feed(0x00, 0x00, true, false, &mut out);
        m.feed(0x00, 0x00, false, false, &mut out);
        assert!(out.is_empty(), "the US A key types Q on AZERTY");
        m.feed(0x0C, 0x0C, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)]);
    }

    /// Spec §4: a new input source's table reaches the tap thread (the latest one wins) and remaps: "ctrl-é" is off the
    /// US layout and on the French one, and deafen's M moves to where French types it. A held push to talk is let go.
    #[test]
    fn a_layout_change_remaps_on_macos() {
        let keys = VoiceKeys {
            mute: "ctrl-é".into(),
            deafen: "ctrl-shift-m".into(),
            ptt: Some("f13".into()),
        };
        let table = us();
        let mut m = Matcher::with(&keys, |k| key_kvk_on(k, &table), modifier_of_kvk, true);
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        let mut out = Vec::new();
        m.feed(0x69, 0x69, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Pressed)]);
        out.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(!on_tables(&rx, &mut m, &keys, &mut out), "no change yet");
        assert!(out.is_empty(), "push to talk still held");
        tx.send(us()).expect("send");
        tx.send(french()).expect("send");
        assert!(on_tables(&rx, &mut m, &keys, &mut out));
        assert!(
            !on_tables(&rx, &mut m, &keys, &mut Vec::new()),
            "both tables read at once, the latest applied"
        );
        assert_eq!(out, [(VoiceAction::PushToTalk, Edge::Released)]);
        assert!(m.unmapped().is_empty());
        out.clear();
        m.feed(0x69, 0x69, false, false, &mut out);
        m.feed(0x3B, 0x3B, true, false, &mut out);
        m.feed(0x13, 0x13, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Mute, Edge::Pressed)], "é on the 2 key");
        m.feed(0x13, 0x13, false, false, &mut out);
        out.clear();
        m.feed(0x38, 0x38, true, false, &mut out);
        m.feed(0x2E, 0x2E, true, false, &mut out);
        assert!(out.is_empty(), "the US M key types a comma on AZERTY");
        m.feed(0x29, 0x29, true, false, &mut out);
        assert_eq!(out, [(VoiceAction::Deafen, Edge::Pressed)]);
    }

    /// The table: what each key types without modifiers, lower-cased; a key typing nothing or a control character
    /// (Return, an arrow, a function key) is left out, so is the number pad, and a character two keys type is read at
    /// the first.
    #[test]
    fn the_table_reads_one_character_per_key() {
        let table = UcTable::from_keys([
            (0x00, Some('A')),
            (0x24, Some('\r')),
            (0x7A, Some('\u{10}')),
            (0x12, Some('1')),
            (0x53, Some('1')),
            (0x3B, None),
        ]);
        assert_eq!(key_kvk_on("a", &table), Some(0x00));
        assert_eq!(key_kvk_on("1", &table), Some(0x12));
        assert_eq!(key_kvk_on("\r", &table), None);
        // Fix round 2: the number pad is left out (a MacBook has none), so a character only the pad types falls back
        // to its US key on the main block.
        let pad_only = UcTable::from_keys([(0x53, Some('1')), (0x4E, Some('-'))]);
        assert_eq!(key_kvk_at("1", &pad_only), Some(KeyAt::Us(0x12)));
        assert_eq!(key_kvk_at("-", &pad_only), Some(KeyAt::Us(0x1B)));
        assert_eq!(key_kvk_on("\u{10}", &table), None);
        // The named and function keys keep their codes whatever the layout.
        assert_eq!(key_kvk_on("f13", &UcTable::default()), Some(0x69));
        assert_eq!(key_kvk_on("space", &UcTable::default()), Some(0x31));
        // UCKeyTranslate's answer: one character, or none.
        assert_eq!(char_of(&[0x61]), Some('a'));
        assert_eq!(char_of(&[0xE9]), Some('é'));
        assert_eq!(char_of(&[0xD83D, 0xDE00]), Some('😀'));
        assert_eq!(char_of(&[]), None);
        assert_eq!(char_of(&[0x61, 0x62]), None, "two characters");
        assert_eq!(char_of(&[0xD83D]), None, "a lone surrogate");
    }

    /// Task 15: a GPUI chord reads as macOS's virtual key code (`kVK_*`, the key's ANSI position) and the modifiers it
    /// needs; a key a Mac keyboard does not have is none.
    #[test]
    fn kvk_of_maps_chords() {
        assert_eq!(
            kvk_of("cmd-shift-m", &us()),
            Some((mods(false, false, true, true), 0x2E))
        );
        assert_eq!(
            kvk_of("ctrl-shift-m", &us()),
            Some((mods(true, false, true, false), 0x2E))
        );
        assert_eq!(kvk_of("a", &us()), Some((HeldModifiers::default(), 0x00)));
        assert_eq!(
            kvk_of("alt-d", &us()),
            Some((mods(false, true, false, false), 0x02))
        );
        assert_eq!(kvk_of("f13", &us()), Some((HeldModifiers::default(), 0x69)));
        assert_eq!(kvk_of("f1", &us()), Some((HeldModifiers::default(), 0x7A)));
        assert_eq!(kvk_of("f20", &us()), Some((HeldModifiers::default(), 0x5A)));
        assert_eq!(kvk_of("f21", &us()), None, "no F21 on a Mac");
        assert_eq!(kvk_of("5", &us()), Some((HeldModifiers::default(), 0x17)));
        assert_eq!(kvk_of("0", &us()), Some((HeldModifiers::default(), 0x1D)));
        assert_eq!(
            kvk_of("ctrl--", &us()),
            Some((mods(true, false, false, false), 0x1B))
        );
        assert_eq!(
            kvk_of("cmd-`", &us()),
            Some((mods(false, false, false, true), 0x32))
        );
        assert_eq!(
            kvk_of("space", &us()),
            Some((HeldModifiers::default(), 0x31))
        );
        assert_eq!(
            kvk_of("enter", &us()),
            Some((HeldModifiers::default(), 0x24))
        );
        assert_eq!(
            kvk_of("backspace", &us()),
            Some((HeldModifiers::default(), 0x33))
        );
        assert_eq!(
            kvk_of("delete", &us()),
            Some((HeldModifiers::default(), 0x75))
        );
        assert_eq!(
            kvk_of("pageup", &us()),
            Some((HeldModifiers::default(), 0x74))
        );
        assert_eq!(
            kvk_of("scrolllock", &us()),
            None,
            "a Mac has no Scroll Lock"
        );
        assert_eq!(kvk_of("nonsense-key", &us()), None);
        assert_eq!(kvk_of("ctrl-é", &us()), None, "a layout's own character");
        // Every letter has its own code.
        let mut codes: Vec<u32> = ('a'..='z')
            .map(|c| key_kvk_on(&c.to_string(), &us()).unwrap_or(u32::MAX))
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
        let mut m = Matcher::with(&keys, |k| key_kvk_on(k, &us()), modifier_of_kvk, true);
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
        let mut m = Matcher::with(
            &VoiceKeys::default(),
            |k| key_kvk_on(k, &us()),
            modifier_of_kvk,
            true,
        );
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
