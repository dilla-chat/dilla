//! The settings redesign's per-row save status (README §4, plan 2026-12-17 Task 5): a choice saves at once and says
//! "Saved" in its row; one that did not save goes back, says so in the row's hint and offers "Try again".
//!
//! The store is window-global, keyed by the section and the row ([`RowKey`]), so a row drawn again shows the same
//! status. Every immediate control sends through [`track`]: it marks the row [`mark_saved`] when the client's answer is
//! `Ok`, else [`mark_failed`] with what the control is back to and the retry. The control itself is drawn from the
//! client's state, which a failed send never changed, so it is back as soon as the row draws again. Nothing here logs: a
//! row's id is a fixed name, never a value.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{App, Global, SharedString, Window, WindowId};

use dilla_desktop_ui::components::settings::row::RowStatus;

use crate::slots::SectionId;
use crate::strings::{t, tf};

/// A row of a settings section: its section and the row's own fixed id (`"call-sounds"`, `"channel-<hex>-up"`).
pub type RowKey = (SectionId, SharedString);

/// What sends a row's change again ("Try again").
pub type Retry = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a row's last change came to.
#[derive(Clone)]
enum Stored {
    Saved(Instant),
    Failed {
        /// What the control is back to ("off", "Compact"), for "Couldn’t save that. It is back to {previous}."
        previous: SharedString,
        retry: Retry,
    },
}

#[derive(Default)]
struct Store(HashMap<(WindowId, RowKey), Stored>);

impl Global for Store {}

/// The row's change was kept: "Saved" shows in its status slot for about 1.8 s and is said once.
pub fn mark_saved(w: WindowId, row: RowKey, cx: &mut App) {
    cx.default_global::<Store>()
        .0
        .insert((w, row), Stored::Saved(Instant::now()));
}

/// The row's change was not kept: the control is back to `previous`, the hint says so and "Try again" runs `retry`.
pub fn mark_failed(w: WindowId, row: RowKey, previous: SharedString, retry: Retry, cx: &mut App) {
    cx.default_global::<Store>()
        .0
        .insert((w, row), Stored::Failed { previous, retry });
}

/// The row's change went nowhere (its subject is gone): the row is idle again.
pub fn clear(w: WindowId, row: RowKey, cx: &mut App) {
    if let Some(store) = cx.try_global::<Store>()
        && !store.0.contains_key(&(w, row.clone()))
    {
        return;
    }
    cx.default_global::<Store>().0.remove(&(w, row));
}

/// The row's status as a [`SettingsRow`](dilla_desktop_ui::components::settings::row::SettingsRow) draws it.
pub fn status(w: WindowId, row: RowKey, cx: &App) -> RowStatus {
    let stored = cx
        .try_global::<Store>()
        .and_then(|s| s.0.get(&(w, row)))
        .cloned();
    match stored {
        None => RowStatus::Idle,
        Some(Stored::Saved(since)) => RowStatus::Saved {
            since,
            label: t("settingsRedesign.row.saved").into(),
        },
        Some(Stored::Failed { previous, retry }) => RowStatus::Failed {
            message: tf("settingsRedesign.row.failed", &[("previous", &previous)]).into(),
            retry_label: t("settingsRedesign.row.retry").into(),
            on_retry: retry,
        },
    }
}

/// Follows one immediate change, the one helper every immediate control uses: `rx` is the client's answer. `Ok` marks the
/// row saved; an error, or an answer that never comes, marks it failed with `previous` (what the control is back to) and
/// `retry` (which sends the change again). The window draws again either way.
pub fn track<T: 'static, E: 'static>(
    rx: tokio::sync::oneshot::Receiver<Result<T, E>>,
    row: RowKey,
    previous: SharedString,
    retry: Retry,
    window: &mut Window,
    cx: &mut App,
) {
    let handle = window.window_handle();
    let w = handle.window_id();
    cx.spawn(async move |cx| {
        let ok = matches!(rx.await, Ok(Ok(_)));
        cx.update(|cx| {
            if ok {
                mark_saved(w, row, cx);
            } else {
                mark_failed(w, row, previous, retry, cx);
            }
            let _ = handle.update(cx, |_, window, _| window.refresh());
        });
    })
    .detach();
}
