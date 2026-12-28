//! The season changes in a running app at local midnight (Jonas 2026-12-23: "if someone has dilla open from one season
//! to another, will it change then?" → "yes i want it covered"). One window stays open while the test clock
//! (`seasonal::set_clock`, moved by the executor's `advance_clock`) runs through midnight; nothing else redraws it.
#![cfg(feature = "automation")]

mod effects_support;

use std::time::Duration;

use effects_support::*;

use dilla_desktop::app::AppView;
use dilla_desktop::screens::effects::sim::Scene;
use dilla_desktop::screens::effects::{self, layer};
use dilla_desktop::seasonal::{self, midnight};
use dilla_desktop_ui::IconName;
use gpui::{Entity, TestAppContext, VisualTestContext, WindowId};

const FIXTURE: &str = "messages/link-preview";

/// `at`, a Europe/Stockholm wall time.
fn local(at: &str) -> jiff::ZonedDateTime {
    format!("{at}[Europe/Stockholm]")
        .parse()
        .expect("a zoned time")
}

/// The test clock at `at`, set before the app installs so the wake-up's first wait is read from it.
fn clock(cx: &mut TestAppContext, at: &str) {
    cx.update(|cx| seasonal::set_clock(local(at), cx));
}

/// Sleeps until the test clock reads `at`.
fn sleep_to(vcx: &mut VisualTestContext, at: &str) {
    let now = vcx.update(|_, cx| seasonal::clock_now(cx).expect("the test clock"));
    let span = local(at).timestamp().duration_since(now.timestamp());
    sleep(vcx, Duration::try_from(span).expect("a time ahead"));
}

/// The window open on the clock's day, with no date override (the clock's date is the seasonal date).
fn open<'a>(
    cx: &'a mut TestAppContext,
    at: &str,
) -> (Entity<AppView>, &'a mut VisualTestContext, WindowId) {
    clock(cx, at);
    snow(cx, FIXTURE, None, true)
}

/// Time passes with nothing drawing the window: the clock moves and only the timers that came due run. No frame is
/// simulated, so a window only draws if something refreshed it.
fn sleep(vcx: &mut VisualTestContext, d: Duration) {
    vcx.executor().advance_clock(d);
    vcx.run_until_parked();
}

fn scene(vcx: &mut VisualTestContext, id: WindowId) -> Option<Scene> {
    vcx.update(|_, cx| layer::scene(id, cx))
}

fn shown(vcx: &mut VisualTestContext) -> Option<IconName> {
    vcx.update(|_, cx| effects::button(cx))
        .map(|(s, _)| effects::icon_of(s))
}

/// Whether the drawn top bar painted the season button since the last [`forget`].
fn drawn(id: WindowId) -> bool {
    dilla_desktop::automation::probed(id, "topbar-seasonal").is_some()
}

fn forget(id: WindowId) {
    dilla_desktop::automation::forget_probes(id);
}

fn top_renders(vcx: &mut VisualTestContext, app: &Entity<AppView>) -> u64 {
    vcx.update(|_, cx| app.read(cx).render_counts(cx)).2
}

/// 30 November → 1 December with the window idle (no scene, no layer, no frame asked for): the midnight wake-up's
/// redraw starts winter's snow and shows the season button, with no other input.
#[gpui::test]
fn an_idle_window_starts_the_season_at_midnight(cx: &mut TestAppContext) {
    let (app, vcx, id) = open(cx, "2026-11-30T23:59:30");
    assert_eq!(count(vcx, id), None, "30 November has no layer");
    assert_eq!(pending(vcx), 0, "the window is idle");
    assert_eq!(shown(vcx), None, "no season button");
    assert!(dilla_desktop::automation::probed(id, "topbar-seasonal").is_none());
    let top = top_renders(vcx, &app);
    sleep(vcx, Duration::from_secs(29));
    assert_eq!(count(vcx, id), None, "still 30 November");
    assert_eq!(
        top_renders(vcx, &app),
        top,
        "nothing redrew before midnight"
    );
    // Midnight, and the wake-up a second after it.
    sleep(vcx, Duration::from_secs(2));
    assert_eq!(shown(vcx), Some(IconName::Snowflake));
    assert!(
        top_renders(vcx, &app) > top,
        "the wake-up redrew the cached top bar"
    );
    assert!(
        dilla_desktop::automation::probed(id, "topbar-seasonal").is_some(),
        "the season button is drawn"
    );
    assert!(count(vcx, id).is_some(), "the layer exists");
    frames(vcx, 16, 3);
    assert_eq!(scene(vcx, id), Some(Scene::Winter), "winter snows");
}

/// The gap the wake-up closes: the date moving on by itself does not draw an idle window (here the test clock jumps a
/// day, a proxy for a suspend over midnight: a real suspend also stalls the monotonic timer, and either way the wait left
/// after the wake is at most `midnight::POLL`). The next wake-up sees the new date and redraws.
#[gpui::test]
fn a_midnight_slept_through_is_drawn_by_the_next_poll(cx: &mut TestAppContext) {
    let (app, vcx, id) = open(cx, "2026-11-30T12:00:00");
    let top = top_renders(vcx, &app);
    vcx.update(|_, cx| seasonal::set_clock(local("2026-12-01T12:00:00"), cx));
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None, "the new date alone draws nothing");
    assert_eq!(top_renders(vcx, &app), top);
    assert_eq!(shown(vcx), Some(IconName::Snowflake), "though it is winter");
    sleep(vcx, midnight::POLL);
    assert!(top_renders(vcx, &app) > top, "the poll redrew");
    assert!(count(vcx, id).is_some(), "winter's layer exists");
    assert!(dilla_desktop::automation::probed(id, "topbar-seasonal").is_some());
}

/// One window open from 30 December 2026 to 7 January 2027: winter → New Year (the piles are thrown, as
/// `keeps_piles(Winter, NewYear)` is false) → winter on 2 January → nothing on 7 January, each at its midnight with
/// no restart; the season button follows.
#[gpui::test]
fn one_window_runs_from_winter_through_new_year_to_the_end(cx: &mut TestAppContext) {
    let (app, vcx, id) = open(cx, "2026-12-30T23:50:00");
    // Snow piles up on 30 December (the layer's own frames, as a running scene draws every frame).
    for _ in 0..40 {
        frames(vcx, 16, 100);
        if heights(vcx, id)
            .iter()
            .flat_map(|(_, h)| h.iter())
            .sum::<f32>()
            > 4.0
        {
            break;
        }
    }
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
    assert_eq!(scene(vcx, id), Some(Scene::Winter));
    assert_eq!(shown(vcx), Some(IconName::Snowflake));
    sleep_to(vcx, "2026-12-30T23:59:59");
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::Winter), "still 30 December");
    // The cached top bar renders again for the new glyph and paints the button: the sparkles it read at that render.
    let top = top_renders(vcx, &app);
    forget(id);
    sleep_to(vcx, "2026-12-31T00:00:01");
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::NewYear), "31 December");
    assert_eq!(shown(vcx), Some(IconName::Sparkles));
    assert!(
        top_renders(vcx, &app) > top,
        "the top bar drew the sparkles"
    );
    assert!(drawn(id), "the button is painted on 31 December");
    assert!(
        vcx.update(|_, cx| layer::loose(id, cx)) > 0,
        "winter's piles were thrown"
    );
    assert_eq!(
        vcx.update(|_, cx| layer::flake_target(id, cx)),
        Some(0),
        "New Year spawns no flake"
    );
    // 1 January is New Year's last day; 2 January snows as winter again.
    sleep_to(vcx, "2027-01-01T23:59:59");
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::NewYear), "still 1 January");
    let top = top_renders(vcx, &app);
    forget(id);
    sleep_to(vcx, "2027-01-02T00:00:01");
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::Winter), "2 January snows");
    assert_eq!(shown(vcx), Some(IconName::Snowflake));
    assert!(
        top_renders(vcx, &app) > top,
        "the top bar drew the snowflake"
    );
    assert!(drawn(id), "the button is painted on 2 January");
    // The last day of winter is 6 January: past its midnight the layer and the button go.
    sleep_to(vcx, "2027-01-06T23:59:59");
    frames(vcx, 16, 2);
    assert!(count(vcx, id).is_some(), "6 January still snows");
    let top = top_renders(vcx, &app);
    forget(id);
    sleep_to(vcx, "2027-01-07T00:00:01");
    frames(vcx, 16, 3);
    assert_eq!(count(vcx, id), None, "7 January has no layer");
    assert_eq!(shown(vcx), None, "and no season button");
    assert!(top_renders(vcx, &app) > top, "the top bar drew again");
    assert!(!drawn(id), "without the button: no stale glyph is left");
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0);
    assert_eq!(pending(vcx), 0, "no frame is asked for");
}
