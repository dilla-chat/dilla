//! The overlay's controller: opens the platform's overlay window while it should show (the switch on, the platform able,
//! this device in a call, no window of the app focused) and closes it the moment one of those stops. It is told of every
//! change that matters ([`OverlayController::sync`]): a window's focus, a new voice state (the call's phase, who speaks)
//! and the setting.

use std::collections::BTreeSet;

use dilla_client::prefs::{OverlayCorner, OverlayPrefs};
use dilla_client::state::DeviceId;
use gpui::{App, Context, Global, Window, WindowHandle, WindowId};

use super::OverlaySupport;
use super::platform::{self, OverlayOpenError};
use super::view::OverlayView;
use crate::screens::voice;

/// Settings › Voice's reason where the compositor has no layer shell.
pub const NO_LAYER_SHELL: &str = "signalSettings.voice.overlayNoLayerShell";
/// Settings › Voice's reason in an X11 session.
pub const NO_X11: &str = "signalSettings.voice.overlayNoX11";

/// Whether the overlay shows: the switch is on, the platform can draw it, this device is in a call and no window of the
/// app has the focus (the voice panel shows the same there).
pub fn should_show(
    enabled: bool,
    support: &OverlaySupport,
    in_call: bool,
    main_active: bool,
) -> bool {
    enabled && *support == OverlaySupport::Available && in_call && !main_active
}

/// The overlay window open now.
struct Shown {
    handle: WindowHandle<OverlayView>,
    /// The window whose call it shows.
    main: WindowId,
    corner: OverlayCorner,
    /// Who was heard speaking when it last drew: a change draws it again at once (a fade starts when someone stops).
    speaking: BTreeSet<DeviceId>,
}

#[derive(Default)]
pub struct OverlayController {
    shown: Option<Shown>,
    /// The overlay window being closed by the controller, while its close runs (the close hook asks [`is_overlay`]).
    closing: Option<WindowId>,
    /// A [`OverlayController::sync`] is deferred already.
    queued: bool,
    /// An open waits for the next tick already ([`OverlayController::open_later`]).
    open_queued: bool,
    /// The window failed to open for a reason the platform did not name: not tried again until the app restarts.
    failed: bool,
    /// Tests: how many times an overlay window was asked for.
    #[cfg(feature = "test-hooks")]
    attempts: usize,
    /// Tests: how many times closing the overlay left the app with no window at all (GPUI's quit-on-empty then ends
    /// the app on Linux and Windows, from inside the close).
    #[cfg(feature = "test-hooks")]
    emptied: usize,
}

impl Global for OverlayController {}

/// Tests (feature `test-hooks`): the overlay window opens as this says instead of the platform's.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOverlayWindow {
    /// The overlay's view in a plain PopUp window (so a headless test runs it).
    PopUp,
    /// The platform says it has no layer shell.
    NoLayerShell,
}

#[cfg(feature = "test-hooks")]
impl Global for TestOverlayWindow {}

/// Who is heard speaking in `main`'s call.
fn speaking(main: WindowId, cx: &App) -> BTreeSet<DeviceId> {
    voice::ui_of(main, cx).map_or_else(BTreeSet::new, |u| u.state.voice.speaking.clone())
}

/// Whether a window of the app has the focus (the platform's active window, the overlay never counted).
fn app_in_front(cx: &App) -> bool {
    cx.active_window()
        .is_some_and(|w| !is_overlay(w.window_id(), cx))
}

/// Tells the controller each time `window` (any window of the app) gains or loses the focus: the overlay hides while one
/// of them has it. Lives as long as the view of `cx`.
pub fn follow_activation<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    cx.observe_window_activation(window, |_, _, cx| OverlayController::sync(cx))
        .detach();
}

/// Whether `id` is the overlay window (open, or being closed by the controller).
pub fn is_overlay(id: WindowId, cx: &App) -> bool {
    cx.try_global::<OverlayController>().is_some_and(|c| {
        c.closing == Some(id) || c.shown.as_ref().is_some_and(|s| s.handle.window_id() == id)
    })
}

impl OverlayController {
    /// Brings the overlay up to date, once the current update is over: the window opens and closes outside any other
    /// window's update (a window's activation and its frames tell from inside one). Repeats within one update are one.
    pub fn sync(cx: &mut App) {
        let c = cx.default_global::<Self>();
        if c.queued {
            return;
        }
        c.queued = true;
        cx.defer(|cx| {
            cx.default_global::<Self>().queued = false;
            Self::apply(cx);
        });
    }

    /// Brings the overlay up to date now: closes it, moves it to another corner (closed, and opened again at the new
    /// anchor) or draws it again when who speaks changed. An open waits for the next tick ([`Self::open_later`]).
    pub fn apply(cx: &mut App) {
        Self::apply_with(false, cx);
    }

    /// An open is settled on the next tick: focus moving from one window of the app to another arrives as a
    /// deactivation, then an activation, and the moment between them (no window of the app in front) must not flash
    /// the overlay up.
    fn open_later(cx: &mut App) {
        let c = cx.default_global::<Self>();
        if c.open_queued {
            return;
        }
        c.open_queued = true;
        cx.spawn(async move |cx| {
            cx.update(|cx| {
                cx.default_global::<Self>().open_queued = false;
                Self::apply_with(true, cx);
            });
        })
        .detach();
    }

    fn apply_with(may_open: bool, cx: &mut App) {
        let device = voice::keys::device(cx);
        let enabled = device.as_ref().is_some_and(OverlayPrefs::on);
        let corner = device
            .as_ref()
            .map(OverlayPrefs::corner)
            .unwrap_or_default();
        let support = OverlaySupport::of(cx);
        let call = voice::live_call_window(cx);
        let main_active = app_in_front(cx);
        let failed = cx.try_global::<Self>().is_some_and(|c| c.failed);
        let want = call.filter(|_| !failed && should_show(enabled, &support, true, main_active));
        let open = cx
            .try_global::<Self>()
            .and_then(|c| c.shown.as_ref())
            .map(|s| (s.handle, s.main, s.corner));
        match (open, want) {
            (Some((handle, main, at)), Some(want)) if main == want && at == corner => {
                let now = speaking(main, cx);
                let changed = match cx.default_global::<Self>().shown.as_mut() {
                    Some(s) if s.speaking != now => {
                        s.speaking = now;
                        true
                    }
                    _ => false,
                };
                // A dead window (one the compositor closed) is forgotten.
                if changed && handle.update(cx, |_, _, cx| cx.notify()).is_err() {
                    cx.default_global::<Self>().shown = None;
                }
            }
            (open, want) => {
                if open.is_some() {
                    Self::close(cx);
                }
                match want {
                    Some(main) if may_open => Self::open(main, corner, cx),
                    Some(_) => Self::open_later(cx),
                    None => {}
                }
            }
        }
    }

    /// Opens the overlay of `main`'s call in `corner`. A platform that cannot draw it is marked unavailable, once, and
    /// never asked again until the app restarts.
    fn open(main: WindowId, corner: OverlayCorner, cx: &mut App) {
        let opened = Self::open_window(main, corner, cx);
        match opened {
            Ok(handle) => {
                let speaking = speaking(main, cx);
                cx.default_global::<Self>().shown = Some(Shown {
                    handle,
                    main,
                    corner,
                    speaking,
                });
            }
            Err(OverlayOpenError::NoLayerShell) => {
                log::info!("overlay unavailable: no layer shell");
                Self::unavailable(NO_LAYER_SHELL, cx);
            }
            Err(OverlayOpenError::X11) => {
                log::info!("overlay unavailable: X11 session");
                Self::unavailable(NO_X11, cx);
            }
            // Linux, Windows and macOS alike: not tried again until the app restarts.
            Err(OverlayOpenError::Other(e)) => {
                log::warn!("overlay: the window did not open: {e:#}");
                cx.default_global::<Self>().failed = true;
            }
        }
    }

    fn open_window(
        main: WindowId,
        corner: OverlayCorner,
        cx: &mut App,
    ) -> Result<WindowHandle<OverlayView>, OverlayOpenError> {
        #[cfg(feature = "test-hooks")]
        if let Some(test) = cx.try_global::<TestOverlayWindow>().copied() {
            cx.default_global::<Self>().attempts += 1;
            return match test {
                TestOverlayWindow::NoLayerShell => Err(OverlayOpenError::NoLayerShell),
                TestOverlayWindow::PopUp => cx
                    .open_window(
                        gpui::WindowOptions {
                            kind: gpui::WindowKind::PopUp,
                            focus: false,
                            ..Default::default()
                        },
                        |_, cx| gpui::AppContext::new(cx, |_| OverlayView::new(main, corner)),
                    )
                    .map_err(OverlayOpenError::Other),
            };
        }
        platform::open_overlay(main, corner, cx)
    }

    /// The platform cannot draw the overlay: Settings › Voice says why, and the switch is off and disabled there.
    fn unavailable(reason: &'static str, cx: &mut App) {
        cx.set_global(OverlaySupport::Unavailable(reason));
        cx.refresh_windows();
    }

    /// Closes the overlay window now, its rows (a fade included) with it.
    fn close(cx: &mut App) {
        let Some(shown) = cx.default_global::<Self>().shown.take() else {
            return;
        };
        Self::remove(shown.handle, cx);
    }

    /// A platform window that opened but could not be set up (Windows and macOS: not made click-through) is closed at
    /// once, as the overlay's own close, so the close hook takes it for no window of the app.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub(super) fn discard(handle: WindowHandle<OverlayView>, cx: &mut App) {
        Self::remove(handle, cx);
    }

    fn remove(handle: WindowHandle<OverlayView>, cx: &mut App) {
        cx.default_global::<Self>().closing = Some(handle.window_id());
        handle
            .update(cx, |_, window, _| window.remove_window())
            .ok();
        #[cfg(feature = "test-hooks")]
        if cx.windows().is_empty() {
            cx.default_global::<Self>().emptied += 1;
        }
        cx.default_global::<Self>().closing = None;
    }

    /// The close hook: the overlay window closed (the compositor may close a layer surface). Says whether `id` was it,
    /// and forgets it then.
    pub fn closed(id: WindowId, cx: &mut App) -> bool {
        if !is_overlay(id, cx) {
            return false;
        }
        let c = cx.default_global::<Self>();
        if c.shown.as_ref().is_some_and(|s| s.handle.window_id() == id) {
            c.shown = None;
        }
        true
    }

    /// The close hook, last: the overlay follows the window that closed (its call went with it), and an overlay left
    /// as the only window is closed, so it never keeps the app open. Runs after the hook's fallback (the manager, the
    /// tray or the quit) so closing it never leaves the app with no window before that fallback opened one: GPUI quits
    /// on the last window's close on Linux and Windows.
    pub fn after_window_closed(cx: &mut App) {
        Self::apply(cx);
        let alone = cx
            .try_global::<Self>()
            .and_then(|c| c.shown.as_ref())
            .is_some_and(|s| {
                let windows = cx.windows();
                windows.len() == 1 && windows[0].window_id() == s.handle.window_id()
            });
        if alone {
            Self::close(cx);
        }
    }

    /// Whether the app has no window left, the overlay not counted (the close hook's "empty").
    pub fn app_windows_empty(cx: &App) -> bool {
        cx.windows().iter().all(|w| is_overlay(w.window_id(), cx))
    }

    /// Tests: how many times an overlay window was asked for.
    #[cfg(feature = "test-hooks")]
    pub fn attempts(cx: &App) -> usize {
        cx.try_global::<Self>().map_or(0, |c| c.attempts)
    }

    /// Tests: how many times closing the overlay left the app with no window at all.
    #[cfg(feature = "test-hooks")]
    pub fn emptied(cx: &App) -> usize {
        cx.try_global::<Self>().map_or(0, |c| c.emptied)
    }

    /// Tests: the overlay window open now.
    #[cfg(feature = "test-hooks")]
    pub fn window(cx: &App) -> Option<WindowHandle<OverlayView>> {
        cx.try_global::<Self>()?.shown.as_ref().map(|s| s.handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: OverlaySupport = OverlaySupport::Unavailable(NO_LAYER_SHELL);

    #[test]
    fn shows_only_in_call_unfocused_enabled_and_supported() {
        for enabled in [false, true] {
            for support in [OverlaySupport::Available, NO] {
                for in_call in [false, true] {
                    for main_active in [false, true] {
                        let want = (enabled, support, in_call, main_active)
                            == (true, OverlaySupport::Available, true, false);
                        assert_eq!(
                            should_show(enabled, &support, in_call, main_active),
                            want,
                            "{enabled} {support:?} {in_call} {main_active}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_never_shows() {
        assert!(!should_show(true, &NO, true, false));
        assert!(!should_show(
            true,
            &OverlaySupport::Unavailable(NO_X11),
            true,
            false
        ));
    }
}
