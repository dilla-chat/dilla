//! The application chooser of the share's sound section (parity plan Package 3; beta.5 main.ts `dilla:app-audio`'s
//! message box): "Share application sound", "Choose the application others will hear", one button per application
//! that plays (Dilla's own process tree left out), Cancel; with none, beta.5's "No playback applications are
//! available…". It opens only from a press on the focused window; the list is read off the UI thread. The share dialog
//! reads the same list ([`lister`]) for a screen's sound choices.

use std::collections::HashMap;

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, text};
use dilla_media::app_audio::{AppAudioError, AppSource, NoWindowSound};
use dilla_media::sources::desktop::DesktopSource;
use gpui::{
    AnyElement, App, Global, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    WindowId, div, px,
};

use crate::strings::t;

/// The chooser body's gap between its sections (the web share picker's app list).
const BODY_GAP: f32 = 8.0;
/// The gap inside an application row (icon, name, state).
const ROW_GAP: f32 = 6.0;

/// Lists the applications (the real `dilla_media::app_audio::sources`; the tests' fake).
pub type AppLister =
    std::sync::Arc<dyn Fn() -> Result<Vec<AppSource>, AppAudioError> + Send + Sync>;

/// Finds the application a shared window plays, or why there is none (the real `dilla_media::app_audio::window_sound`;
/// the tests' fake).
pub type WindowSound =
    std::sync::Arc<dyn Fn(&DesktopSource) -> Result<AppSource, NoWindowSound> + Send + Sync>;

/// Every window's open chooser: `None` while its list is read.
#[derive(Default)]
pub struct AppChoosers {
    open: HashMap<WindowId, Option<Vec<AppSource>>>,
    lister: Option<AppLister>,
    window_sound: Option<WindowSound>,
    /// The tests' answer to whether "All apps" exists.
    all_apps: Option<bool>,
}

impl Global for AppChoosers {}

/// The tests' application list.
pub fn set_lister(lister: AppLister, cx: &mut App) {
    cx.default_global::<AppChoosers>().lister = Some(lister);
}

/// The tests' lookup of a shared window's application.
pub fn set_window_sound(f: WindowSound, cx: &mut App) {
    cx.default_global::<AppChoosers>().window_sound = Some(f);
}

/// The lookup of a shared window's application (Task 44): the tests' fake when one is set, else the real one; `None`
/// where application audio does not exist.
pub fn window_sound(cx: &App) -> Option<WindowSound> {
    if let Some(f) = cx
        .try_global::<AppChoosers>()
        .and_then(|c| c.window_sound.clone())
    {
        return Some(f);
    }
    available_now().then(|| {
        std::sync::Arc::new(|source: &DesktopSource| dilla_media::app_audio::window_sound(source))
            as WindowSound
    })
}

/// Tests: whether "All apps" exists ([`all_apps`]).
pub fn set_all_apps(on: bool, cx: &mut App) {
    cx.default_global::<AppChoosers>().all_apps = Some(on);
}

/// Whether the share dialog offers "All apps" for a screen (share flow, Answers): every application's sound but
/// Dilla's own (`AppSource::all_but_own`), where that capture exists (Linux for now); the tests' answer when set.
pub fn all_apps(cx: &App) -> bool {
    if let Some(on) = cx.try_global::<AppChoosers>().and_then(|c| c.all_apps) {
        return on;
    }
    available_now() && dilla_media::app_audio::all_but_own_supported()
}

/// The applications that play now, Dilla's own process tree left out (the tests' list when one is set, else
/// `dilla_media::app_audio::sources`). Blocking: off the UI thread. A list that cannot be read is logged and empty.
pub fn lister(cx: &App) -> impl FnOnce() -> Vec<AppSource> + Send + 'static + use<> {
    let lister = cx
        .try_global::<AppChoosers>()
        .and_then(|c| c.lister.clone());
    move || {
        let found = match lister {
            Some(l) => l(),
            None => dilla_media::app_audio::sources(),
        };
        found.unwrap_or_else(|e| {
            log::warn!("voice: no application list: {e}");
            Vec::new()
        })
    }
}

/// Whether this system has application audio ([`available_now`]), or a test list stands in.
pub fn available(cx: &App) -> bool {
    available_now()
        || cx
            .try_global::<AppChoosers>()
            .is_some_and(|c| c.lister.is_some())
}

/// Whether this system has application audio: Linux, macOS 14.2 and later, Windows 10 2004 (build 19041) and later
/// (`dilla_media::app_audio::supported`, a version check read once: no permission is asked, nothing is listed).
pub fn available_now() -> bool {
    dilla_media::app_audio::supported()
}

pub fn is_open(window: WindowId, cx: &App) -> bool {
    cx.try_global::<AppChoosers>()
        .is_some_and(|c| c.open.contains_key(&window))
}

/// The applications the open chooser of `window` offers (`None`: not open or not read yet).
pub fn listed(window: WindowId, cx: &App) -> Option<Vec<AppSource>> {
    cx.try_global::<AppChoosers>()?.open.get(&window)?.clone()
}

/// Opens the chooser over `window` after a press on it (the focused window only). False when it did not open.
pub fn open(window: &mut Window, cx: &mut App) -> bool {
    if !window.is_window_active() {
        return false;
    }
    let id = window.window_handle().window_id();
    if cx.default_global::<AppChoosers>().open.contains_key(&id) {
        return true;
    }
    cx.default_global::<AppChoosers>().open.insert(id, None);
    let list = lister(cx);
    cx.spawn(async move |cx| {
        let found = cx.background_executor().spawn(async move { list() }).await;
        cx.update(|cx| {
            if let Some(slot) = cx.default_global::<AppChoosers>().open.get_mut(&id) {
                *slot = Some(found);
            }
            super::refresh(id, cx);
        });
    })
    .detach();
    window.refresh();
    true
}

/// Closes the chooser; `chosen` is the application (`None`: Cancel). The choice becomes the share's sound.
pub fn close(window: WindowId, chosen: Option<AppSource>, cx: &mut App) {
    if cx.has_global::<AppChoosers>() {
        cx.global_mut::<AppChoosers>().open.remove(&window);
    }
    if let Some(source) = chosen {
        crate::screens::voice::set_share_app(window, Some(source), cx);
    }
    super::refresh(window, cx);
}

/// The live share's application chooser of `window`, drawn over it.
pub fn overlay(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id = window.window_handle().window_id();
    let list = cx.try_global::<AppChoosers>()?.open.get(&id)?.clone();
    let say = |key: &str, color| {
        line(
            t(key),
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color,
        )
    };
    let mut body = div().flex().flex_col().gap(px(BODY_GAP));
    match &list {
        Some(apps) if apps.is_empty() => {
            body = body.child(say("callStage.share.appNone", color::FG_2));
        }
        Some(apps) => {
            body = body
                .child(say("callStage.share.appChoose", color::FG))
                .child(line(
                    t("callStage.share.audioAppNote"),
                    text::META,
                    line_height(text::META, 1.35),
                    color::FG_3,
                ));
            let mut rows = div()
                .id("share-app-list")
                .a11y(Role::List, t("callStage.share.appChoose"))
                .flex()
                .flex_col()
                .gap(px(ROW_GAP));
            for app in apps {
                let chosen = app.clone();
                rows = rows.child(
                    Button::new(
                        format!("share-app-{}-{}", app.pid, app.serial),
                        super::view::short_label(&app.label),
                    )
                    .variant(ButtonVariant::Default)
                    .size(ButtonSize::Dialog)
                    .on_click(move |_, _, cx| close(id, Some(chosen.clone()), cx)),
                );
            }
            body = body.child(rows);
        }
        None => {}
    }
    Dialog::new(
        "share-app-chooser",
        t("callStage.share.appTitle"),
        t("callStage.share.appCancel"),
    )
    .body(body)
    .on_close(move |_, cx| close(id, None, cx))
    .into_any_element()
    .into()
}
