//! The key-up of an in-window ⌘ chord (2026-12-18, fix round 1 of the ⌘J latch). AppKit never dispatches to a window
//! the key-up of a key pressed with Cmd held, so ⌘J let go J first (⌘ still held) left push to talk open until ⌘ came up.
//! An app-local `NSEvent` monitor sees the app's own events before they are dispatched (it needs no permission and sees
//! nothing of other apps): it notes each key-down's key code ([`note_key_down`]), which the window's push-to-talk press
//! takes as the key that pressed it, and hands a key-up made with Cmd held to the UI by its code
//! ([`crate::screens::voice::ptt_key_up_seen`]). Every event goes on unchanged, and nothing is logged.
//!
//! A key code is a key position (`kVK_*`), whatever the layout types there, so the key-up and the key-down that pressed
//! push to talk are compared by position alone. Both happen on the main thread, so the noted code is the thread's own.

use std::cell::Cell;

use gpui::App;

thread_local! {
    /// The key code of the last key-down the monitor saw on this thread, until the window's push-to-talk press takes it.
    static LAST_DOWN: Cell<Option<u16>> = const { Cell::new(None) };
    /// The same key, whoever takes it, and how many times it was let go with Cmd held.
    static HELD: Cell<Option<u16>> = const { Cell::new(None) };
    static LET_GO: Cell<u64> = const { Cell::new(0) };
}

/// The monitor saw a key-down: the window's handlers see it next.
pub fn note_key_down(code: u16) {
    LAST_DOWN.with(|c| c.set(Some(code)));
    HELD.with(|c| c.set(Some(code)));
}

/// The monitor saw a key-up made with Cmd held.
pub fn note_key_up(code: u16) {
    if HELD.with(Cell::get) == Some(code) {
        LET_GO.with(|c| c.set(c.get() + 1));
    }
}

/// Grows each time the last key pressed is let go with Cmd held: a chord pressed again since is no held key's repeat.
pub fn let_go() -> u64 {
    LET_GO.with(Cell::get)
}

/// The key code of the key-down being handled now, taken so a later press the monitor did not see gets none.
pub fn take_key_down() -> Option<u16> {
    LAST_DOWN.with(Cell::take)
}

/// Installs the monitor for the app's life (removed when the app quits). Off macOS, nothing.
pub fn install(cx: &mut App) {
    #[cfg(target_os = "macos")]
    macos::install(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use gpui::App;
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};

    // Three AppKit calls (the monitor's add and remove, the event it is handed); their SAFETY notes are at each.
    #[allow(unsafe_code)]
    pub(super) fn install(cx: &mut App) {
        let (ups, mut seen) = tokio::sync::mpsc::unbounded_channel::<u16>();
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit hands the monitor a valid event for the length of the call.
            let e = unsafe { event.as_ref() };
            match e.r#type() {
                NSEventType::KeyDown => super::note_key_down(e.keyCode()),
                NSEventType::KeyUp if e.modifierFlags().contains(NSEventModifierFlags::Command) => {
                    super::note_key_up(e.keyCode());
                    let _ = ups.send(e.keyCode());
                }
                _ => {}
            }
            event.as_ptr()
        });
        // SAFETY: the block returns the event it was given, a valid pointer.
        let Some(monitor) = (unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown | NSEventMask::KeyUp,
                &block,
            )
        }) else {
            return;
        };
        cx.spawn(async move |cx| {
            while let Some(code) = seen.recv().await {
                cx.update(|cx| crate::screens::voice::ptt_key_up_seen(code, cx));
            }
        })
        .detach();
        let monitor = std::cell::RefCell::new(Some(monitor));
        cx.on_app_quit(move |_| {
            if let Some(m) = monitor.borrow_mut().take() {
                // SAFETY: `m` is the monitor AppKit returned above.
                unsafe { NSEvent::removeMonitor(&m) };
            }
            async {}
        })
        .detach();
    }
}
