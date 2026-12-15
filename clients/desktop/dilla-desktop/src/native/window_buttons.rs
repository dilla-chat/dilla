//! The macOS traffic lights per window mode (beta.5 `setWindowMode`, packages/desktop/src/main.ts:138 and :186):
//! hidden in the compact (starting and authentication) windows, which draw their own close button
//! ([`crate::screens::titlebar::compact_chrome`]); shown in the workspace at [`crate::MAC_WINDOW_BUTTONS`], inside the
//! top bar. GPUI can move the buttons but not hide them, so the hiding goes through AppKit. Elsewhere this does nothing:
//! Linux and Windows draw their own window buttons.

use gpui::Window;

use crate::screens::shell::window::WindowMode;

/// Shows or hides `window`'s traffic lights for `mode`, and places them where [`crate::mac_window_buttons`] says.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // One cast of GPUI's AppKit view handle to an NSView reference; its SAFETY note is at the cast.
pub fn apply(window: &mut Window, mode: WindowMode) {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let position = crate::mac_window_buttons(mode);
    if let Some((x, y)) = position {
        window.set_traffic_light_position(gpui::point(gpui::px(x), gpui::px(y)));
    }
    let Ok(handle) = HasWindowHandle::window_handle(&*window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI's AppKit handle is the window's live content NSView (gpui-pre-macos `MacWindow::window_handle`); it is
    // used here on the main thread, inside the window's own update, while GPUI holds the view.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(ns_window) = view.window() else {
        return;
    };
    set_hidden(&ns_window, position.is_none());
}

/// Hides or shows `ns_window`'s three traffic lights. GPUI gives every window a `Titled` style mask, even with no
/// titlebar, so AppKit draws them unless they are hidden (the voice overlay's panel hides them too).
#[cfg(target_os = "macos")]
pub fn set_hidden(ns_window: &objc2_app_kit::NSWindow, hidden: bool) {
    use objc2_app_kit::NSWindowButton;
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = ns_window.standardWindowButton(kind) {
            button.setHidden(hidden);
        }
    }
}

/// Linux and Windows: the window draws its own buttons (client decorations); nothing to do.
#[cfg(not(target_os = "macos"))]
pub fn apply(window: &mut Window, mode: WindowMode) {
    let _ = (window, mode);
}
