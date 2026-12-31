//! The app-test helpers of the seasonal effects, shared by `tests/effects.rs` and each holiday's `tests/effects_<holiday>.rs`
//! (`mod effects_support;`). Not every test file uses every helper.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::screens::effects::sim::Scene;
use dilla_desktop::screens::effects::sim::rules::PauseReason;
use dilla_desktop::screens::effects::{self, layer};
use dilla_desktop_ui::ledge::{self, LedgeKind};
use gpui::{Entity, TestAppContext, VisualTestContext, WindowId, px};
use jiff::civil::Date;

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

/// A window drawing the real app from `name`'s fixture, with the ledge store open.
pub fn app<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    cx.update(dilla_desktop::install);
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture(name), None)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let size = gpui::size(px(loaded.window.0), px(loaded.window.1));
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.simulate_resize(size);
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.update(|_, cx| ledge::open(id, cx));
    redraw(vcx, &app);
    (app, vcx, id)
}

/// Every view of the window draws again, so each leaves its ledges anew.
pub fn redraw(vcx: &mut VisualTestContext, app: &Entity<AppView>) {
    vcx.update(|window, cx| {
        cx.notify(app.entity_id());
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

/// A main window drawing `name`'s fixture, with the seasonal `date` set before it opens, the window active and the layer's flakes
/// seeded. The ledge store is the layer's own.
pub fn snow<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    date: Option<Date>,
    active: bool,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    snow_with(cx, name, date, active, false)
}

/// [`snow`] with the reduced-motion setting `reduce` (a fixture window turns it on, so it is set after the window opens).
pub fn snow_with<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    date: Option<Date>,
    active: bool,
    reduce: bool,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    open(cx, name, date, None, active, reduce)
}

/// A main window as [`snow`] opens it, with `scene` forced (`effects::force_scene`): the holiday's own effect whether or
/// not its slice has shipped, on the seasonal `date`.
pub fn holiday<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    scene: Scene,
    date: Option<Date>,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    open(cx, name, date, Some(scene), true, false)
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    date: Option<Date>,
    scene: Option<Scene>,
    active: bool,
    reduce: bool,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| effects::set_date(date, cx));
    cx.update(|cx| effects::force_scene(scene, cx));
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture(name), None)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let size = gpui::size(px(loaded.window.0), px(loaded.window.1));
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    // A fixture window draws still; the setting is the test's.
    vcx.update(|_, cx| cx.set_reduce_motion(reduce));
    if active {
        vcx.update(|window, _| window.activate_window());
    }
    vcx.simulate_resize(size);
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    redraw(vcx, &app);
    vcx.update(|_, cx| layer::seed(id, 7, cx));
    (app, vcx, id)
}

/// `n` frames of the layer, `ms` apart on the test clock.
pub fn frames(vcx: &mut VisualTestContext, ms: u64, n: usize) {
    for _ in 0..n {
        vcx.executor().advance_clock(Duration::from_millis(ms));
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
    }
}

/// How many frame callbacks are waiting (this runs them): 0 means nothing asked for a frame.
pub fn pending(vcx: &mut VisualTestContext) -> usize {
    let n = vcx.update(|window, cx| window.simulate_next_frame(cx));
    vcx.run_until_parked();
    n
}

pub fn count(vcx: &mut VisualTestContext, id: WindowId) -> Option<u64> {
    vcx.update(|_, cx| layer::frames(id, cx))
}

pub fn heights(vcx: &mut VisualTestContext, id: WindowId) -> Vec<(LedgeKind, Vec<f32>)> {
    vcx.update(|_, cx| layer::heights(id, cx))
}

pub fn paused(vcx: &mut VisualTestContext, id: WindowId) -> Option<PauseReason> {
    vcx.update(|_, cx| layer::paused(id, cx)).flatten()
}

/// A picture is large over the open conversation. It has to be one of that conversation: the large view of another closes.
pub fn open_viewer(vcx: &mut VisualTestContext) {
    use dilla_desktop::screens::{attachments, messages, voice};
    vcx.update(|window, cx| {
        let log = messages::ui::handle(window, cx);
        let text = log.and_then(|log| log.read(cx).ctx.as_ref()?.channel);
        // A voice channel's page draws no log.
        let call = |cx| {
            let voice = voice::ui_of(window.window_handle().window_id(), cx)?;
            voice.state.voice.call.channel
        };
        let channel = text.or_else(|| call(cx)).expect("an open conversation");
        let images = vec![(0, "picture.png".to_owned(), 1000)];
        // No message there has this place, so nothing says that its picture went.
        attachments::ui::open_lightbox(None, channel, u64::MAX, images, 0, window, cx);
    });
}
