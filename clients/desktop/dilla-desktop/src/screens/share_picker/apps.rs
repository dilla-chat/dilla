//! Application audio for the share (parity plan Package 3, share flow): which applications play ([`lister`], Dilla's own
//! process tree left out), the application a shared window plays ([`window_sound`]), and whether "All apps" exists. The
//! share dialog and "Your share" offer these as sound pills; the lists are read off the UI thread.

use dilla_media::app_audio::{AppAudioError, AppSource, NoWindowSound};
use dilla_media::sources::desktop::DesktopSource;
use gpui::{App, Global};

/// Lists the applications (the real `dilla_media::app_audio::sources`; the tests' fake).
pub type AppLister =
    std::sync::Arc<dyn Fn() -> Result<Vec<AppSource>, AppAudioError> + Send + Sync>;

/// Finds the application a shared window plays, or why there is none (the real `dilla_media::app_audio::window_sound`;
/// the tests' fake).
pub type WindowSound =
    std::sync::Arc<dyn Fn(&DesktopSource) -> Result<AppSource, NoWindowSound> + Send + Sync>;

/// The tests' stand-ins for the system's application audio.
#[derive(Default)]
pub struct AppChoosers {
    lister: Option<AppLister>,
    window_sound: Option<WindowSound>,
    /// The tests' answer to whether "All apps" exists.
    all_apps: Option<bool>,
    /// The tests' system that cannot share a window's own sound.
    no_window_sound: bool,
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

/// A drawn fixture's system: one application plays (Firefox, which "Your share"'s golden shows) and no shared window has
/// a known owner, whatever the host runs. The
/// automation build installs it before a fixture's first frame, so a golden never lists the machine's own applications
/// (a game's sound on a developer's PipeWire). "All apps" exists, as on Linux, where the goldens are made (macOS CI
/// compares with them and has no such capture yet), unless the fixture already answered.
pub fn set_fixture_system(cx: &mut App) {
    set_lister(
        std::sync::Arc::new(|| {
            Ok(vec![AppSource {
                serial: 4020,
                pid: 402,
                label: "Firefox".to_owned(),
            }])
        }),
        cx,
    );
    set_window_sound(
        std::sync::Arc::new(|_| Err(NoWindowSound::OwnerUnknown)),
        cx,
    );
    cx.default_global::<AppChoosers>()
        .all_apps
        .get_or_insert(true);
}

/// The lookup of a shared window's application (Task 44): the tests' fake when one is set, else the real one; `None`
/// where application audio does not exist.
pub fn window_sound(cx: &App) -> Option<WindowSound> {
    let tests = cx.try_global::<AppChoosers>();
    if tests.is_some_and(|c| c.no_window_sound) {
        return None;
    }
    if let Some(f) = tests.and_then(|c| c.window_sound.clone()) {
        return Some(f);
    }
    available_now().then(|| {
        std::sync::Arc::new(|source: &DesktopSource| dilla_media::app_audio::window_sound(source))
            as WindowSound
    })
}

/// Tests: this system cannot share a window's own sound ([`window_sound`] is `None`).
pub fn set_no_window_sound(cx: &mut App) {
    cx.default_global::<AppChoosers>().no_window_sound = true;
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
            log::warn!("voice: no application list ({})", e.kind());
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_fixture_never_lists_the_hosts_applications(cx: &mut TestAppContext) {
        cx.update(|cx| {
            // The host's own list, as a game's sound would make it.
            set_lister(
                std::sync::Arc::new(|| {
                    Ok(vec![AppSource {
                        serial: 10,
                        pid: 1,
                        label: "PathOfExileSteam.exe".to_owned(),
                    }])
                }),
                cx,
            );
            assert_eq!(lister(cx)().len(), 1);
            set_fixture_system(cx);
            let found = lister(cx)();
            let names: Vec<_> = found.iter().map(|a| a.label.as_str()).collect();
            assert_eq!(names, ["Firefox"], "the fixture lists its own application");
            assert!(available(cx));
        });
    }
}
