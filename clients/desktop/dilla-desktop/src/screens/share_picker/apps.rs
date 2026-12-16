//! The application chooser of the share's sound section (parity plan Package 3; beta.5 main.ts `dilla:app-audio`'s
//! message box): "Share application sound", "Choose the application others will hear", one button per application
//! that plays (Dilla's own process tree left out), Cancel; with none, beta.5's "No playback applications are
//! available…". It opens only from a press on the focused window; the list is read off the UI thread.
//!
//! #37: on a portal desktop the same chooser is the pre-step before the system's share dialog, drawn as the picker's
//! sound row with Continue ([`open_before_share`]).

use std::collections::HashMap;

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::components::share_picker::{SoundRow, sound_choices};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, text};
use dilla_media::ShareOptions;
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
/// The pre-step body's gap between its note and the sound row (the share picker's section gap).
const PRE_STEP_GAP: f32 = 12.0;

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
    /// #37: the open choosers that are the portal's pre-step (the sound is chosen before the system's share dialog).
    before_share: HashMap<WindowId, PreStep>,
    lister: Option<AppLister>,
    window_sound: Option<WindowSound>,
    /// The tests' sound of a whole screen (`Some(None)`: none).
    screen_sound: Option<Option<AppSource>>,
}

impl Global for AppChoosers {}

/// One window's portal pre-step: the stream quality its share starts at, and the choice made so far (`None`: nothing
/// yet; `Some(None)`: No sound).
struct PreStep {
    options: ShareOptions,
    chosen: Option<Option<AppSource>>,
}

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

/// The tests' sound of a whole screen (`None`: the screen brings none).
pub fn set_screen_sound(sound: Option<AppSource>, cx: &mut App) {
    cx.default_global::<AppChoosers>().screen_sound = Some(sound);
}

/// What a whole screen's share brings without asking (Jonas 2026-12-16): every application's sound but Dilla's own
/// (`AppSource::all_but_own`) where that capture exists (Linux), else none; the tests' when one is set.
pub fn screen_sound(cx: &App) -> Option<AppSource> {
    if let Some(sound) = cx
        .try_global::<AppChoosers>()
        .and_then(|c| c.screen_sound.clone())
    {
        return sound;
    }
    (available_now() && dilla_media::app_audio::all_but_own_supported())
        .then(AppSource::all_but_own)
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

/// #37 (Jonas 2026-12-04): on a portal desktop the sound is chosen before the system's share dialog. Opens the chooser
/// as that pre-step over `window` (the focused window only): the picker's sound row (No sound, then each application
/// that plays) and Continue, which starts the share at `options` with the choice; Cancel shares nothing. False when it
/// did not open.
pub fn open_before_share(options: ShareOptions, window: &mut Window, cx: &mut App) -> bool {
    let id = window.window_handle().window_id();
    if is_open(id, cx) && !before_share(id, cx) {
        return false;
    }
    if !open(window, cx) {
        return false;
    }
    cx.default_global::<AppChoosers>()
        .before_share
        .entry(id)
        .or_insert(PreStep {
            options,
            chosen: None,
        });
    true
}

/// Automation ([`super::simulate`]): `window` shows the portal's pre-step with `list` (`None`: still being read) and the
/// choice `chosen` made, with no listing behind it.
#[cfg(feature = "test-hooks")]
pub fn show_before_share(
    window: WindowId,
    list: Option<Vec<AppSource>>,
    chosen: Option<Option<AppSource>>,
    cx: &mut App,
) {
    let choosers = cx.default_global::<AppChoosers>();
    choosers.open.insert(window, list);
    choosers.before_share.insert(
        window,
        PreStep {
            options: ShareOptions::default(),
            chosen,
        },
    );
}

/// Whether `window`'s open chooser is the portal's pre-step ([`open_before_share`]).
pub fn before_share(window: WindowId, cx: &App) -> bool {
    cx.try_global::<AppChoosers>()
        .is_some_and(|c| c.before_share.contains_key(&window))
}

/// The pre-step's choice so far: `None` while nothing is chosen, `Some(None)` for No sound.
pub fn pre_step_choice(window: WindowId, cx: &App) -> Option<Option<AppSource>> {
    cx.try_global::<AppChoosers>()?
        .before_share
        .get(&window)?
        .chosen
        .clone()
}

/// A press on one of the pre-step's toggles: `chosen` (an application, or `None`: No sound) becomes its choice.
pub fn choose_in_pre_step(window: WindowId, chosen: Option<AppSource>, cx: &mut App) {
    if let Some(step) = cx
        .default_global::<AppChoosers>()
        .before_share
        .get_mut(&window)
    {
        step.chosen = Some(chosen);
    }
    super::refresh(window, cx);
}

/// The pre-step's Continue: with a choice made, the chooser closes and the share starts with it
/// ([`choose_before_share`]); with none, nothing happens (Continue is disabled then).
pub fn continue_pre_step(window: WindowId, cx: &mut App) {
    if let Some(chosen) = pre_step_choice(window, cx) {
        choose_before_share(window, chosen, cx);
    }
}

/// Starts the pre-step's share with `chosen` (an application, or `None`: No sound): the chooser closes and the system's
/// dialog chooses what is shared.
pub fn choose_before_share(window: WindowId, chosen: Option<AppSource>, cx: &mut App) {
    let step = if cx.has_global::<AppChoosers>() {
        let choosers = cx.global_mut::<AppChoosers>();
        choosers.open.remove(&window);
        choosers.before_share.remove(&window)
    } else {
        None
    };
    if let Some(step) = step {
        crate::screens::voice::share_portal(window, step.options, chosen, cx);
    }
    super::refresh(window, cx);
}

/// Closes the chooser; `chosen` is the application (`None`: Cancel). The choice becomes the share's sound; in the
/// portal's pre-step it starts the share with it, and Cancel shares nothing.
pub fn close(window: WindowId, chosen: Option<AppSource>, cx: &mut App) {
    if chosen.is_some() && before_share(window, cx) {
        choose_before_share(window, chosen, cx);
        return;
    }
    if cx.has_global::<AppChoosers>() {
        let choosers = cx.global_mut::<AppChoosers>();
        choosers.open.remove(&window);
        choosers.before_share.remove(&window);
    }
    if let Some(source) = chosen {
        crate::screens::voice::set_share_app(window, Some(source), cx);
    }
    super::refresh(window, cx);
}

/// What `window`'s open chooser offers now, in order: `None` is No sound (the portal pre-step's alone, offered at once,
/// even while its list is read), then each application that plays. `None` overall: no chooser is open, or the live
/// chooser's list is still being read.
pub fn offered(window: WindowId, cx: &App) -> Option<Vec<Option<AppSource>>> {
    let list = cx.try_global::<AppChoosers>()?.open.get(&window)?.clone();
    if before_share(window, cx) {
        let apps = list.unwrap_or_default().into_iter().map(Some);
        return Some(std::iter::once(None).chain(apps).collect());
    }
    list.map(|apps| apps.into_iter().map(Some).collect())
}

/// The open chooser of `window`, drawn over it: the portal's pre-step ([`pre_step_overlay`]) or the live share's
/// application chooser.
pub fn overlay(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id = window.window_handle().window_id();
    let list = cx.try_global::<AppChoosers>()?.open.get(&id)?.clone();
    if before_share(id, cx) {
        return Some(pre_step_overlay(id, list, cx));
    }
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

/// #37 (Jonas 2026-12-04): the portal's pre-step: what it is for, then the picker's own sound row (No sound at once,
/// the applications once listed; one chosen at most), and Continue (disabled until a choice is made) beside Cancel.
fn pre_step_overlay(id: WindowId, list: Option<Vec<AppSource>>, cx: &App) -> AnyElement {
    // What [`offered`] says the pre-step offers: No sound (the row's first toggle, always), then each application.
    let apps: Vec<AppSource> = offered(id, cx)
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect();
    let chosen = pre_step_choice(id, cx).map(|c| match c {
        None => gpui::SharedString::from(super::view::NO_SOUND),
        Some(app) => super::view::app_key(&app),
    });
    let ready = chosen.is_some();
    let row = SoundRow {
        label: t("callStage.share.sound").into(),
        note: Some(
            t(if list.as_ref().is_some_and(Vec::is_empty) {
                "callStage.share.soundNoApps"
            } else {
                "callStage.share.audioAppNote"
            })
            .into(),
        ),
        none: (
            super::view::NO_SOUND.into(),
            t("callStage.share.soundNone").into(),
        ),
        apps: apps
            .iter()
            .map(|a| {
                (
                    super::view::app_key(a),
                    super::view::short_label(&a.label).into(),
                )
            })
            .collect(),
        chosen,
        required: true,
    };
    let body = div()
        .flex()
        .flex_col()
        .gap(px(PRE_STEP_GAP))
        .child(line(
            t("callStage.share.soundStepNote"),
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color::FG,
        ))
        .child(sound_choices("share-pre-step", row, move |key, _, cx| {
            if key.as_ref() == super::view::NO_SOUND {
                choose_in_pre_step(id, None, cx);
            } else if let Some(app) = apps.iter().find(|a| super::view::app_key(a) == key) {
                choose_in_pre_step(id, Some(app.clone()), cx);
            }
        }));
    Dialog::new(
        "share-app-chooser",
        t("callStage.share.soundStepTitle"),
        t("callStage.share.appCancel"),
    )
    .body(body)
    .footer(
        Button::new(
            "share-pre-step-continue",
            t("callStage.share.soundContinue"),
        )
        .variant(ButtonVariant::Accent)
        .size(ButtonSize::Dialog)
        .disabled(!ready)
        .on_click(move |_, _, cx| continue_pre_step(id, cx)),
    )
    .on_close(move |_, cx| close(id, None, cx))
    .into_any_element()
}
