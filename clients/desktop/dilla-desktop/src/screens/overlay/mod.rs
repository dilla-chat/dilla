//! The voice overlay: a watch-only panel over other apps showing who is speaking (spec
//! `docs/superpowers/specs/2026-12-15-voice-overlay-design.md`).

use gpui::Global;

pub mod rows;
pub mod view;

/// Whether this session can draw over other windows. Settings › Voice reads it: `Unavailable` carries the strings key of the
/// reason, and the switch is then off and disabled. Where no one set it, the overlay is taken to be available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlaySupport {
    #[default]
    Available,
    Unavailable(&'static str),
}

impl Global for OverlaySupport {}

impl OverlaySupport {
    /// The app's value, `Available` while nothing set one.
    pub fn of(cx: &gpui::App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

/// The automation build's `overlay-sim <what>` (feature `test-hooks`): opens the overlay's view in a plain test window
/// of its own (not the platform's overlay window), with rows scripted: `two` (two speakers), `long` (a 60-character
/// name), `ten` (ten speakers), `fade` (one row half faded), `empty` (nobody), `two-bottom-right` (two speakers, the
/// overlay in the bottom-right corner). Returns the window, for the session to follow.
#[cfg(feature = "test-hooks")]
pub fn simulate(what: &str, cx: &mut gpui::App) -> Result<gpui::AnyWindowHandle, String> {
    use dilla_client::prefs::OverlayCorner;
    use dilla_client::state::{DeviceId, UserId};
    use dilla_desktop_ui::tokens::layout;
    use gpui::{Bounds, WindowBounds, WindowOptions, size};

    let row = |n: u8, name: &str, fading: Option<f32>| rows::OverlayRow {
        device: DeviceId([n; 16]),
        user: UserId([n; 16]),
        name: name.to_owned().into(),
        fading,
    };
    let mut corner = OverlayCorner::TopLeft;
    let rows: Vec<rows::OverlayRow> = match what {
        "two" => vec![row(1, "Ada", None), row(2, "Mira", None)],
        "two-bottom-right" => {
            corner = OverlayCorner::BottomRight;
            vec![row(1, "Ada", None), row(2, "Mira", None)]
        }
        "long" => vec![
            row(1, "Ada", None),
            row(
                2,
                "Alla ska lyda pa mig nu och aldrig mer sluta prata om det",
                None,
            ),
        ],
        "ten" => (1..=10)
            .map(|n| row(n, &format!("Speaker {n}"), None))
            .collect(),
        "fade" => vec![row(1, "Ada", None), row(2, "Mira", Some(0.5))],
        "empty" => Vec::new(),
        other => return Err(format!("`{other}` is no overlay state")),
    };
    let bounds = Bounds::centered(
        None,
        size(layout::OVERLAY_ROW_W * 2.0, layout::OVERLAY_ROW_W * 2.0),
        cx,
    );
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| gpui::AppContext::new(cx, |_| view::OverlayView::fixed(rows, corner)),
        )
        .map_err(|e| e.to_string())?;
    Ok(handle.into())
}
