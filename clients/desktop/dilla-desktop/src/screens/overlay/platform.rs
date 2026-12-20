//! The platform's overlay window: on Linux a wlr-layer-shell surface on the overlay layer that takes no keyboard and no
//! pointer, so the game underneath keeps both; on Windows and macOS a topmost popup that never activates and lets every
//! click through.

use dilla_client::prefs::OverlayCorner;
use gpui::{App, WindowHandle, WindowId};

use super::view::OverlayView;

/// Why the overlay window did not open.
#[derive(Debug)]
pub enum OverlayOpenError {
    /// The Wayland compositor has no wlr-layer-shell (GNOME).
    NoLayerShell,
    /// An X11 session: GPUI's X11 backend has no input-transparent, always-on-top window.
    X11,
    Other(anyhow::Error),
}

/// The overlay's size: a row wide, and tall enough for its most rows.
fn overlay_size() -> gpui::Size<gpui::Pixels> {
    use dilla_desktop_ui::tokens::layout;
    let rows = super::rows::MAX_ROWS as f32;
    gpui::size(
        layout::OVERLAY_ROW_W,
        layout::ROW_H_SUB * rows + layout::OVERLAY_GAP * (rows - 1.0),
    )
}

/// The layer-shell anchor of `corner`.
#[cfg(target_os = "linux")]
fn anchor(corner: OverlayCorner) -> gpui::layer_shell::Anchor {
    use gpui::layer_shell::Anchor;
    match corner {
        OverlayCorner::TopLeft => Anchor::TOP | Anchor::LEFT,
        OverlayCorner::TopRight => Anchor::TOP | Anchor::RIGHT,
        OverlayCorner::BottomLeft => Anchor::BOTTOM | Anchor::LEFT,
        OverlayCorner::BottomRight => Anchor::BOTTOM | Anchor::RIGHT,
    }
}

/// The margin on the two edges `corner` is anchored to (CSS order: top, right, bottom, left).
#[cfg(target_os = "linux")]
fn margin(corner: OverlayCorner) -> (gpui::Pixels, gpui::Pixels, gpui::Pixels, gpui::Pixels) {
    use dilla_desktop_ui::tokens::layout::OVERLAY_MARGIN as M;
    let zero = gpui::Pixels::ZERO;
    match corner {
        OverlayCorner::TopLeft => (M, zero, zero, M),
        OverlayCorner::TopRight => (M, M, zero, zero),
        OverlayCorner::BottomLeft => (zero, zero, M, M),
        OverlayCorner::BottomRight => (zero, M, M, zero),
    }
}

/// Opens the overlay of the call of window `main` in `corner`: on Wayland a layer-shell surface that never takes the
/// focus and lets every click through. An X11 session is refused without trying.
#[cfg(target_os = "linux")]
pub fn open_overlay(
    main: WindowId,
    corner: OverlayCorner,
    cx: &mut App,
) -> Result<WindowHandle<OverlayView>, OverlayOpenError> {
    use gpui::layer_shell::{
        KeyboardInteractivity, Layer, LayerShellNotSupportedError, LayerShellOptions,
    };
    use gpui::{Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};

    // GPUI's backend is chosen from the environment the same way (`WAYLAND_DISPLAY` first, then `DISPLAY`).
    if gpui::guess_compositor() == "X11" {
        return Err(OverlayOpenError::X11);
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            gpui::Point::default(),
            overlay_size(),
        ))),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "dilla-overlay".into(),
            layer: Layer::Overlay,
            anchor: anchor(corner),
            exclusive_zone: None,
            margin: Some(margin(corner)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some(crate::window_app_id().to_owned()),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        // No pointer input at all: clicks go through to the window underneath.
        window.set_input_region(Some(&[]));
        gpui::AppContext::new(cx, |_| OverlayView::new(main, corner))
    })
    .map_err(|e| {
        if e.downcast_ref::<LayerShellNotSupportedError>().is_some() {
            OverlayOpenError::NoLayerShell
        } else {
            OverlayOpenError::Other(e)
        }
    })
}

/// Opens the overlay of the call of window `main` in `corner`: on Windows and macOS a borderless popup above every
/// window (GPUI's `PopUp`: a topmost tool window; a non-activating panel at the popup level that joins every Space and
/// full-screen app), placed `layout.overlayMargin` in from the primary display's work-area corner, then made to take no
/// focus and let every click through by [`click_through`]. A window that cannot be made click-through is closed again
/// and the open fails: it would eat the clicks of the game underneath.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn open_overlay(
    main: WindowId,
    corner: OverlayCorner,
    cx: &mut App,
) -> Result<WindowHandle<OverlayView>, OverlayOpenError> {
    use dilla_desktop_ui::tokens::layout::OVERLAY_MARGIN;
    use gpui::{WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};

    let display = cx
        .primary_display()
        .ok_or_else(|| OverlayOpenError::Other(anyhow::anyhow!("no display")))?;
    let bounds = corner_bounds(
        display.visible_bounds(),
        overlay_size(),
        corner,
        OVERLAY_MARGIN,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some(crate::window_app_id().to_owned()),
        ..Default::default()
    };
    let mut setup = Ok(());
    let handle = cx
        .open_window(options, |window, cx| {
            setup = click_through(window);
            if setup.is_ok() {
                keep_out_of_captures(window);
            }
            gpui::AppContext::new(cx, |_| OverlayView::new(main, corner))
        })
        .map_err(OverlayOpenError::Other)?;
    match setup {
        Ok(()) => Ok(handle),
        Err(e) => {
            super::controller::OverlayController::discard(handle, cx);
            Err(OverlayOpenError::Other(e))
        }
    }
}

/// Windows: adds `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` to GPUI's `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`
/// (plus `WS_EX_NOREDIRECTIONBITMAP` under DirectComposition). Hit-testing skips a window only when it is both layered
/// and transparent: `WS_EX_TRANSPARENT` alone still takes the clicks meant for other apps' windows. A layered window is
/// not drawn until its attributes are set, so it gets a whole-window alpha of 255 (`LWA_ALPHA`, as Chromium does for
/// `setIgnoreMouseEvents`); the swap chain's per-pixel alpha still shapes it. `WS_EX_NOACTIVATE` keeps a click or the
/// taskbar from ever giving it the focus. Then it is put back on top, the new styles taking effect.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // user32 calls on GPUI's live HWND; the SAFETY note is at the block.
fn click_through(window: &gpui::Window) -> anyhow::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };

    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| anyhow::anyhow!("no window handle: {e}"))?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        anyhow::bail!("not a Win32 window handle");
    };
    let hwnd = win32.hwnd.get() as HWND;
    let added = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
    // SAFETY: `hwnd` is GPUI's live window (gpui-pre-windows `WindowsWindow::window_handle`), used on the thread that
    // created it, inside its own build closure while GPUI owns it; the calls only read and set its extended style, its
    // layered alpha and its z-order, and take no pointers besides the handle.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        // GPUI's PopUp always has `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`: zero is the call failing.
        if style == 0 {
            anyhow::bail!("could not read the window's extended style");
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | added);
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & added != added {
            anyhow::bail!("could not set the window's extended style");
        }
        if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
            anyhow::bail!("could not set the layered window's alpha");
        }
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0 {
            anyhow::bail!("could not put the window on top");
        }
    }
    // A refusal fails nothing: the overlay still lets every click through.
    if !borderless_popup(hwnd) {
        log::info!("overlay: the borderless popup style was refused");
    }
    remeasure_frame(hwnd);
    Ok(())
}

/// GPUI keeps the frame's size (window rect less client rect, gpui-pre-windows `WindowBorderOffset`) from the window's
/// creation and counts it in `bounds()` and every move or resize; after [`borderless_popup`] it is stale (about 1 px).
/// GPUI measures it again on `WM_SETTINGCHANGE` with a non-zero action (its `handle_system_settings_changed`); the
/// action sent is `SPI_GETWHEELSCROLLLINES`, whose only other effect there is re-reading the wheel's settings. Final
/// review of #286: no patch of the vendored GPUI is needed.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // One user32 call on a live HWND; the SAFETY note is at the block.
fn remeasure_frame(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SendMessageW, WM_SETTINGCHANGE,
    };
    // SAFETY: `hwnd` is a live window of this thread; the message is sent to it alone (no broadcast), with a null
    // `lParam`, which GPUI reads only when the action is zero.
    unsafe {
        SendMessageW(hwnd, WM_SETTINGCHANGE, SPI_GETWHEELSCROLLLINES as usize, 0);
    }
}

/// Jonas 2026-12-19 (alpha.44): "theres a small white line on windows overlay when no one is speaking". GPUI makes a
/// `PopUp` with the window style 0, `WS_OVERLAPPED`, which Windows always gives a caption and a border; GPUI's
/// `WM_NCCALCSIZE` handler (gpui-pre-windows `handle_calc_client_size`) gives back only the top edge, so a 1 px frame
/// line of the non-client area stays, seen on the empty transparent overlay. The style becomes `WS_POPUP` (kept: whether
/// it is shown or disabled), which has no non-client area, and the frame is recomputed. GPUI's handler still runs for
/// it: it only restores the top edge DefWindowProc already leaves alone for a popup, and the overlay is never maximized
/// or full screen. Copilot on #286: the window then keeps the client rect GPUI placed (its intended bounds, in screen
/// pixels), now its whole rect, so no row aligned to the right or bottom sits inside the real edge; the move and resize
/// send `WM_SIZE`, which GPUI's viewport follows. Answers whether the style took: `WS_POPUP` set and no frame bit
/// ([`FRAME_BITS`]) left. #286's Windows CI: the style read back is not the one set, as the system adds bits of its own
/// to a top-level window (`WS_CLIPSIBLINGS` always), so it is never compared whole.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // user32 calls on a live HWND; the SAFETY note is at the block.
fn borderless_popup(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_DISABLED, WS_POPUP, WS_VISIBLE,
    };
    // SAFETY: `hwnd` is a live top-level window of this thread (GPUI's overlay inside its build closure, or a test's
    // own window); the calls only read and set its style and place, read its client rect into locals that outlive
    // them, and take no other pointers (the null insert-after is ignored under `SWP_NOZORDER`).
    unsafe {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(hwnd, &mut client) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        // Kept: shown or disabled, the clipping bits, and the low word (the window class's own styles).
        let kept = WS_VISIBLE | WS_DISABLED | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | 0xFFFF;
        let want = WS_POPUP | (style & kept);
        SetWindowLongPtrW(hwnd, GWL_STYLE, want as isize);
        let flags = SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            origin.x,
            origin.y,
            client.right - client.left,
            client.bottom - client.top,
            flags,
        ) != 0
            && is_borderless_popup(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32)
    }
}

/// The window style bits that give a window a non-client frame: a caption (`WS_CAPTION` is `WS_BORDER | WS_DLGFRAME`),
/// a border, a sizing frame, a dialog frame, or a window menu (which only a caption shows).
#[cfg(target_os = "windows")]
const FRAME_BITS: [u32; 5] = {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_SYSMENU, WS_THICKFRAME,
    };
    [
        WS_CAPTION,
        WS_BORDER,
        WS_THICKFRAME,
        WS_DLGFRAME,
        WS_SYSMENU,
    ]
};

/// Whether `style` is a popup with no frame bit: what [`borderless_popup`] asks, whatever bits the system adds.
#[cfg(target_os = "windows")]
fn is_borderless_popup(style: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_POPUP;
    style & WS_POPUP != 0 && FRAME_BITS.iter().all(|bit| style & bit == 0)
}

/// What the overlay window asks of the system so that no screen share shows it. Jonas 2026-12-18 ("bug on windows,
/// theres a border"): a Windows sharer's screen capture recorded the overlay, Windows 11's 1 px DWM border around its
/// transparent window as a light rectangle over the game, and the names of who was speaking. Jonas 2026-12-19 (alpha.44,
/// photos): while nobody speaks, a thin white line along the overlay's top edge over a dark game, and over a white page
/// the empty window as a faint rectangle with DWM's drop shadow below and to the right: the frame and shadow DWM draws
/// for a framed window, so its non-client rendering is turned off too (with [`borderless_popup`]'s style). Any request
/// may be refused (Windows 10 draws no such border and has no attribute for it); a refusal never fails the open.
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
trait CaptureHiding {
    /// No frame of the system's around the window (Windows 11's DWM border).
    fn drop_border(&mut self) -> bool;
    /// No non-client rendering of the system's: no frame edge and no drop shadow (DWM's for a framed window).
    fn drop_frame_rendering(&mut self) -> bool;
    /// The window is left out of every screen capture, shown on the monitor only.
    fn exclude_from_capture(&mut self) -> bool;
}

/// What [`hide_from_capture`] got: whether each request was granted.
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hidden {
    border_dropped: bool,
    frame_dropped: bool,
    excluded: bool,
}

/// Asks for all three, each whatever the ones before answered.
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
fn hide_from_capture(sys: &mut impl CaptureHiding) -> Hidden {
    let border_dropped = sys.drop_border();
    let frame_dropped = sys.drop_frame_rendering();
    let excluded = sys.exclude_from_capture();
    Hidden {
        border_dropped,
        frame_dropped,
        excluded,
    }
}

/// Windows: the border colour `DWMWA_COLOR_NONE` (Windows 11; refused on Windows 10, which draws no such border), the
/// non-client rendering policy `DWMNCRP_DISABLED` (no frame edge, no drop shadow), and the display affinity `WDA_EXCLUDEFROMCAPTURE` (Windows 10 2004+, the Store package's minimum 10.0.19041: shown on
/// the monitor, absent from every capture; on older systems it would act as `WDA_MONITOR`, a black box).
#[cfg(target_os = "windows")]
struct Win32Hiding(windows_sys::Win32::Foundation::HWND);

#[cfg(target_os = "windows")]
#[allow(unsafe_code)] // dwmapi and user32 calls on GPUI's live HWND; the SAFETY notes are at the blocks.
impl CaptureHiding for Win32Hiding {
    fn drop_border(&mut self) -> bool {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
        };
        let none: u32 = DWMWA_COLOR_NONE;
        // SAFETY: `self.0` is GPUI's live window, used on its own thread inside its build closure; the attribute's value
        // is a `u32` (a COLORREF) that outlives the call, and its size is passed with it.
        let hr = unsafe {
            DwmSetWindowAttribute(
                self.0,
                DWMWA_BORDER_COLOR as u32,
                (&raw const none).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        hr >= 0
    }

    fn drop_frame_rendering(&mut self) -> bool {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute,
        };
        let policy: i32 = DWMNCRP_DISABLED;
        // SAFETY: `self.0` is GPUI's live window, used on its own thread inside its build closure; the attribute's value
        // is an `i32` (a DWMNCRENDERINGPOLICY) that outlives the call, and its size is passed with it.
        let hr = unsafe {
            DwmSetWindowAttribute(
                self.0,
                DWMWA_NCRENDERING_POLICY as u32,
                (&raw const policy).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };
        hr >= 0
    }

    fn exclude_from_capture(&mut self) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };
        // SAFETY: `self.0` is GPUI's live top-level window, owned by this process and used on its own thread; the call
        // takes no pointers.
        unsafe { SetWindowDisplayAffinity(self.0, WDA_EXCLUDEFROMCAPTURE) != 0 }
    }
}

/// Windows: the overlay draws no DWM border, frame or shadow and is in no screen capture ([`CaptureHiding`]). A refusal is logged and
/// the overlay stays up: it still lets every click through.
#[cfg(target_os = "windows")]
fn keep_out_of_captures(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    let got = hide_from_capture(&mut Win32Hiding(hwnd));
    if !got.border_dropped || !got.frame_dropped || !got.excluded {
        log::info!(
            "overlay: border dropped {}, frame rendering dropped {}, out of captures {}",
            got.border_dropped,
            got.frame_dropped,
            got.excluded
        );
    }
}

/// macOS: the panel draws no shadow already ([`click_through`]), so there is no border to drop; its sharing type
/// `none` keeps it out of the captures that honour it.
#[cfg(target_os = "macos")]
struct MacHiding(objc2::rc::Retained<objc2_app_kit::NSWindow>);

#[cfg(target_os = "macos")]
impl CaptureHiding for MacHiding {
    fn drop_border(&mut self) -> bool {
        true
    }

    fn drop_frame_rendering(&mut self) -> bool {
        true
    }

    fn exclude_from_capture(&mut self) -> bool {
        self.0
            .setSharingType(objc2_app_kit::NSWindowSharingType::None);
        self.0.sharingType() == objc2_app_kit::NSWindowSharingType::None
    }
}

/// macOS: see [`MacHiding`]. A refusal is logged and the overlay stays up.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // One cast of GPUI's AppKit view handle to an NSView reference; its SAFETY note is at the cast.
fn keep_out_of_captures(window: &gpui::Window) {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: as in `click_through`: GPUI's live content NSView, on the main thread, inside the window's build closure.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(ns_window) = view.window() else {
        return;
    };
    if !hide_from_capture(&mut MacHiding(ns_window)).excluded {
        log::info!("overlay: not out of captures");
    }
}

/// macOS: GPUI's non-activating popup panel stops taking the mouse (every click and scroll goes to the window
/// underneath), drops its shadow, which would outline the transparent rectangle, hides its window buttons and stays up
/// while another app is active.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)] // One cast of GPUI's AppKit view handle to an NSView reference; its SAFETY note is at the cast.
fn click_through(window: &gpui::Window) -> anyhow::Result<()> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| anyhow::anyhow!("no window handle: {e}"))?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        anyhow::bail!("not an AppKit window handle");
    };
    // SAFETY: GPUI's AppKit handle is the window's live content NSView (gpui-pre-macos `MacWindow::window_handle`); it is
    // used here on the main thread, inside the window's own build closure, while GPUI holds the view.
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(ns_window) = view.window() else {
        anyhow::bail!("the view has no window");
    };
    ns_window.setIgnoresMouseEvents(true);
    ns_window.setHasShadow(false);
    // GPUI's panel is `Titled` even with no titlebar: AppKit would draw the three window buttons in the overlay at all
    // times, even when nobody speaks and the overlay must draw nothing.
    crate::native::window_buttons::set_hidden(&ns_window, true);
    // An NSPanel hides whenever the app is not active, and the overlay shows exactly then (another app in front).
    ns_window.setHidesOnDeactivate(false);
    // GPUI ordered the panel in before the line above, while Dilla was not the active app: ordered front now, whatever
    // AppKit made of that. Neither activates the app nor makes the panel key.
    ns_window.orderFrontRegardless();
    Ok(())
}

/// Any other platform: no overlay window.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn open_overlay(
    _main: WindowId,
    _corner: OverlayCorner,
    _cx: &mut App,
) -> Result<WindowHandle<OverlayView>, OverlayOpenError> {
    Err(OverlayOpenError::Other(anyhow::anyhow!(
        "no overlay window on this platform"
    )))
}

/// Where the overlay of `size` sits in `corner` of a display's `visible` area (its work area: no taskbar, dock or menu
/// bar), `margin` in from the corner's two edges. Windows and macOS place their window with it; Wayland anchors instead.
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
fn corner_bounds(
    visible: gpui::Bounds<gpui::Pixels>,
    size: gpui::Size<gpui::Pixels>,
    corner: OverlayCorner,
    margin: gpui::Pixels,
) -> gpui::Bounds<gpui::Pixels> {
    let left = visible.origin.x + margin;
    let right = visible.origin.x + visible.size.width - margin - size.width;
    let top = visible.origin.y + margin;
    let bottom = visible.origin.y + visible.size.height - margin - size.height;
    let (x, y) = match corner {
        OverlayCorner::TopLeft => (left, top),
        OverlayCorner::TopRight => (right, top),
        OverlayCorner::BottomLeft => (left, bottom),
        OverlayCorner::BottomRight => (right, bottom),
    };
    gpui::Bounds::new(gpui::Point { x, y }, size)
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    /// A system that grants or refuses each request, and notes what it was asked.
    struct Fake {
        border: bool,
        frame: bool,
        capture: bool,
        asked: Vec<&'static str>,
    }

    impl CaptureHiding for Fake {
        fn drop_border(&mut self) -> bool {
            self.asked.push("border");
            self.border
        }

        fn drop_frame_rendering(&mut self) -> bool {
            self.asked.push("frame");
            self.frame
        }

        fn exclude_from_capture(&mut self) -> bool {
            self.asked.push("capture");
            self.capture
        }
    }

    /// Jonas 2026-12-18: the overlay's border and rows were in a Windows sharer's screen share; 2026-12-19: a frame line
    /// and DWM's drop shadow around the empty overlay. Every request is made on every open, each even where the ones
    /// before were refused (Windows 10), and each answer is kept.
    #[test]
    fn the_overlay_asks_for_no_border_no_frame_and_no_capture_whatever_is_refused() {
        for bits in 0..8u8 {
            let (border, frame, capture) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let mut sys = Fake {
                border,
                frame,
                capture,
                asked: Vec::new(),
            };
            let got = hide_from_capture(&mut sys);
            assert_eq!(sys.asked, ["border", "frame", "capture"], "{bits}");
            assert_eq!(
                got,
                Hidden {
                    border_dropped: border,
                    frame_dropped: frame,
                    excluded: capture
                }
            );
        }
    }

    /// The Win32 values the overlay passes: `DWMWA_BORDER_COLOR` (34) set to `DWMWA_COLOR_NONE`, and
    /// `WDA_EXCLUDEFROMCAPTURE` (0x11; `WDA_MONITOR`'s 0x1 would show a black box in captures).
    #[cfg(target_os = "windows")]
    #[test]
    fn the_win32_values_are_the_documented_ones() {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE};
        use windows_sys::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE;
        assert_eq!(DWMWA_BORDER_COLOR, 34);
        assert_eq!(DWMWA_COLOR_NONE, 0xFFFF_FFFE);
        assert_eq!(WDA_EXCLUDEFROMCAPTURE, 0x11);
    }

    /// Jonas 2026-12-19 ("a small white line on windows overlay when no one is speaking"): a window made as GPUI makes
    /// the overlay (style 0, `WS_OVERLAPPED`, a topmost tool window) has a non-client frame; [`borderless_popup`] leaves
    /// it none: its window rect is its client rect, and its style has no caption, border, sizing or dialog frame.
    #[cfg(target_os = "windows")]
    #[test]
    #[allow(unsafe_code)] // user32 calls on the test's own window; the SAFETY note is at the block.
    fn the_overlay_window_has_no_frame_line() {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_NCRENDERING_ENABLED, DwmGetWindowAttribute};
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_STYLE, GetClientRect, GetWindowLongPtrW,
            GetWindowRect, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPED, WS_POPUP,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let size = |hwnd| {
            let (mut outer, mut inner) = (RECT::default(), RECT::default());
            // SAFETY: `hwnd` is the test's live window; both rects outlive the calls.
            unsafe {
                assert_ne!(GetWindowRect(hwnd, &mut outer), 0);
                assert_ne!(GetClientRect(hwnd, &mut inner), 0);
            }
            (
                (outer.right - outer.left, outer.bottom - outer.top),
                (inner.right - inner.left, inner.bottom - inner.top),
            )
        };
        // SAFETY: the predefined STATIC class needs no registration; the class name is NUL-terminated and outlives the
        // call; the window is this thread's and is destroyed below.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                320,
                200,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "the test window opens");
        let (outer, inner) = size(hwnd);
        assert_ne!(
            outer, inner,
            "GPUI's PopUp style has a frame, so this test can fail"
        );
        // The client rect GPUI placed (its intended bounds), in screen pixels.
        let placed = {
            let (mut client, mut origin) = (RECT::default(), POINT::default());
            // SAFETY: the test's live window; the rect and point outlive the calls.
            unsafe {
                assert_ne!(GetClientRect(hwnd, &mut client), 0);
                assert_ne!(ClientToScreen(hwnd, &mut origin), 0);
            }
            (origin.x, origin.y, client.right, client.bottom)
        };
        assert!(borderless_popup(hwnd), "the style takes");
        let mut whole = RECT::default();
        // SAFETY: as above.
        unsafe { assert_ne!(GetWindowRect(hwnd, &mut whole), 0) };
        assert_eq!(
            (
                whole.left,
                whole.top,
                whole.right - whole.left,
                whole.bottom - whole.top
            ),
            placed,
            "the window is now exactly the client rect GPUI placed"
        );
        // GPUI measures its frame offset again on this message; with no frame left, that offset is 0, so its
        // reported bounds are the window rect (GPUI adds the offset to the client rect).
        remeasure_frame(hwnd);
        let (outer, inner) = size(hwnd);
        assert_eq!(outer, inner, "no non-client pixels");
        // SAFETY: as above.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        assert_ne!(style & WS_POPUP, 0, "style {style:#x} is a popup");
        for bit in FRAME_BITS {
            assert_eq!(style & bit, 0, "style {style:#x} has {bit:#x}");
        }
        // DWM's non-client rendering (the frame edge and the drop shadow) is off once it is asked to be.
        assert!(Win32Hiding(hwnd).drop_frame_rendering(), "the policy takes");
        let mut enabled: i32 = 1;
        // SAFETY: the test's live window; the out value is an `i32` (a BOOL) that outlives the call, its size passed.
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_ENABLED as u32,
                (&raw mut enabled).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };
        assert!(hr >= 0, "the attribute reads");
        assert_eq!(enabled, 0, "no non-client rendering");
        // SAFETY: the test's own window, destroyed once on the thread that made it.
        unsafe { DestroyWindow(hwnd) };
    }
}

#[cfg(test)]
mod corner_tests {
    use super::*;
    use gpui::{Bounds, Pixels, Point, Size};

    fn p(v: f32) -> Pixels {
        Pixels::from(v)
    }

    #[test]
    fn corner_bounds_inside_visible_area() {
        // A work area that does not start at the origin (a taskbar on the left, a menu bar on top).
        let visible = Bounds::new(
            Point {
                x: p(48.0),
                y: p(25.0),
            },
            Size {
                width: p(1872.0),
                height: p(1015.0),
            },
        );
        let size = overlay_size();
        let m = p(16.0);
        let right = visible.origin.x + visible.size.width;
        let bottom = visible.origin.y + visible.size.height;
        for corner in [
            OverlayCorner::TopLeft,
            OverlayCorner::TopRight,
            OverlayCorner::BottomLeft,
            OverlayCorner::BottomRight,
        ] {
            let b = corner_bounds(visible, size, corner, m);
            assert_eq!(b.size, size, "{corner:?}");
            let (left_edge, top_edge) = match corner {
                OverlayCorner::TopLeft => (true, true),
                OverlayCorner::TopRight => (false, true),
                OverlayCorner::BottomLeft => (true, false),
                OverlayCorner::BottomRight => (false, false),
            };
            if left_edge {
                assert_eq!(b.origin.x, visible.origin.x + m, "{corner:?} left");
            } else {
                assert_eq!(b.origin.x + b.size.width, right - m, "{corner:?} right");
            }
            if top_edge {
                assert_eq!(b.origin.y, visible.origin.y + m, "{corner:?} top");
            } else {
                assert_eq!(b.origin.y + b.size.height, bottom - m, "{corner:?} bottom");
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use dilla_desktop_ui::tokens::layout::OVERLAY_MARGIN as M;
    use gpui::layer_shell::Anchor;

    #[test]
    fn each_corner_anchors_and_margins_its_two_edges() {
        let zero = gpui::Pixels::ZERO;
        assert_eq!(anchor(OverlayCorner::TopLeft), Anchor::TOP | Anchor::LEFT);
        assert_eq!(margin(OverlayCorner::TopLeft), (M, zero, zero, M));
        assert_eq!(
            anchor(OverlayCorner::BottomRight),
            Anchor::BOTTOM | Anchor::RIGHT
        );
        assert_eq!(margin(OverlayCorner::BottomRight), (zero, M, M, zero));
        assert_eq!(anchor(OverlayCorner::TopRight), Anchor::TOP | Anchor::RIGHT);
        assert_eq!(margin(OverlayCorner::TopRight), (M, M, zero, zero));
        assert_eq!(
            anchor(OverlayCorner::BottomLeft),
            Anchor::BOTTOM | Anchor::LEFT
        );
        assert_eq!(margin(OverlayCorner::BottomLeft), (zero, zero, M, M));
    }
}
