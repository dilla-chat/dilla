//! The platform's overlay window: on Linux a wlr-layer-shell surface on the overlay layer that takes no keyboard and no
//! pointer, so the game underneath keeps both. Windows and macOS follow in the overlay's Task 4.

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
#[cfg(target_os = "linux")]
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

/// Windows and macOS: not yet (the overlay's Task 4); the controller takes the overlay as unavailable there.
#[cfg(not(target_os = "linux"))]
pub fn open_overlay(
    _main: WindowId,
    _corner: OverlayCorner,
    _cx: &mut App,
) -> Result<WindowHandle<OverlayView>, OverlayOpenError> {
    Err(OverlayOpenError::Other(anyhow::anyhow!("not yet")))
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
