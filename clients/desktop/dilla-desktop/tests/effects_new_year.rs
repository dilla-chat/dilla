//! Seasonal effects, slice C2: New Year (31 December and 1 January) in the real app. Confetti and silent fireworks
//! instead of snow; the piles of 30 December are thrown at midnight.
#![cfg(feature = "automation")]

mod effects_support;

use effects_support::*;

use dilla_client::state::ChannelId;
use dilla_desktop::screens::effects::sim::rules::PauseReason;
use dilla_desktop::screens::effects::sim::{MAX_PIECES, Scene};
use dilla_desktop::screens::effects::{self, layer};
use dilla_desktop::seasonal::DateOverride;
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::ledge;
use gpui::{TestAppContext, VisualTestContext, WindowId};
use jiff::civil::{Date, date};

fn dec(day: i8) -> Option<Date> {
    Some(date(2026, 12, day))
}

fn scene(vcx: &mut VisualTestContext, id: WindowId) -> Option<Scene> {
    vcx.update(|_, cx| layer::scene(id, cx))
}

fn snow_total(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    vcx.update(|_, cx| layer::snow_total(id, cx))
}

/// Frames until a pile is over 4 px, then no new flakes.
fn pile_up(vcx: &mut VisualTestContext, id: WindowId) {
    for _ in 0..40 {
        frames(vcx, 16, 100);
        if snow_total(vcx, id) > 4.0 {
            break;
        }
    }
    assert!(snow_total(vcx, id) > 4.0, "snow is piled");
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
}

/// Opens the lightbox on one image of the window's conversation (a drawn fixture has no client).
fn open_viewer(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| {
        dilla_desktop::screens::attachments::ui::open_lightbox(
            None,
            ChannelId([3; 16]),
            1,
            vec![(0, "picture.png".to_owned(), 1000)],
            0,
            window,
            cx,
        );
    });
}

/// C0 minor M-b: a midnight into a scene without snow while a viewer is open keeps the piles under it, and throws them
/// (knocks them off) once it closes; they are not cleared silently.
#[gpui::test]
fn piles_kept_under_a_viewer_are_thrown_when_it_closes(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(30), true);
    pile_up(vcx, id);
    let piled = snow_total(vcx, id);
    open_viewer(vcx);
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::ViewerOpen));
    // Midnight into a scene with no snow.
    vcx.update(|_, cx| effects::force_scene(Some(Scene::NewYear), cx));
    frames(vcx, 16, 3);
    assert_eq!(scene(vcx, id), Some(Scene::NewYear));
    assert!(
        snow_total(vcx, id) >= piled - 0.01,
        "the piles stay under the viewer: {piled} -> {}",
        snow_total(vcx, id)
    );
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0);
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    vcx.run_until_parked();
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), None);
    assert!(
        vcx.update(|_, cx| layer::loose(id, cx)) > 0,
        "the piles were knocked off, as a midnight does"
    );
    frames(vcx, 16, 500);
    assert_eq!(snow_total(vcx, id), 0.0, "no film is left");
}

/// Midnight: the date moves on with nothing redrawing the window; the running layer's own frame sees it.
fn midnight(vcx: &mut VisualTestContext, day: Option<Date>) {
    vcx.update(|_, cx| {
        cx.set_global(DateOverride {
            date: day,
            from_env: false,
        })
    });
}

/// Review focus 1: 30 to 31 December throws every pile (New Year has no snow), starts no flake, and the confetti starts.
#[gpui::test]
fn midnight_into_new_year_throws_every_pile(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(30), true);
    pile_up(vcx, id);
    assert_eq!(scene(vcx, id), Some(Scene::Winter));
    assert!(vcx.update(|_, cx| layer::bits(id, cx)).is_empty());
    midnight(vcx, dec(31));
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::NewYear));
    assert_eq!(
        vcx.update(|_, cx| layer::flake_target(id, cx)),
        Some(0),
        "no flake is spawned"
    );
    assert!(
        vcx.update(|_, cx| layer::loose(id, cx)) > 0,
        "the piles were thrown"
    );
    // Within 8 s every flake has left and no pile is left.
    frames(vcx, 16, 500);
    assert_eq!(snow_total(vcx, id), 0.0, "no snow is left");
    assert_eq!(vcx.update(|_, cx| layer::parts(id, cx))[0], 0, "no flake");
    let bits = vcx.update(|_, cx| layer::bits(id, cx));
    assert!(bits.len() >= 20, "confetti is in the air: {}", bits.len());
    assert!(bits.iter().any(|b| b.2 == 0), "confetti");
}

/// The fireworks go up from the bottom edge and are clipped under the top bar and right of the rail.
#[gpui::test]
fn fireworks_draw_nothing_in_the_top_bar(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(31), true);
    let (ceiling, wall) = vcx.update(|_, cx| ledge::exclusions(id, cx));
    let wall = wall.expect("a server rail");
    let mut seen = 0;
    for _ in 0..400 {
        frames(vcx, 16, 1);
        if vcx.update(|_, cx| layer::parts(id, cx))[2] > 0 {
            seen += 1;
            let clip = vcx
                .update(|_, cx| layer::holiday_clip(id, cx))
                .expect("the holiday paints");
            assert_eq!(
                (f32::from(clip.origin.x), f32::from(clip.origin.y)),
                (wall, ceiling),
                "right of the rail, under the bar"
            );
        }
    }
    assert!(seen > 100, "rockets and sparks were in the air: {seen}");
}

/// The title-bar button shows the sparkles on 31 December and 1 January, winter's snowflake either side. At midnight the
/// layer's own frame sees the new glyph and draws the cached top bar again, and only then.
#[gpui::test]
fn the_seasonal_button_shows_sparkles(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(30), true);
    frames(vcx, 16, 3);
    let renders = |vcx: &mut VisualTestContext| vcx.update(|_, cx| app.read(cx).render_counts(cx));
    for (day, icon, redrawn) in [
        (date(2026, 12, 31), IconName::Sparkles, true),
        (date(2027, 1, 1), IconName::Sparkles, false),
        (date(2027, 1, 2), IconName::Snowflake, true),
    ] {
        let before = renders(vcx);
        midnight(vcx, Some(day));
        frames(vcx, 16, 3);
        let shown = vcx
            .update(|_, cx| effects::button(cx))
            .map(|(s, _)| effects::icon_of(s));
        assert_eq!(shown, Some(icon), "{day}");
        let after = renders(vcx);
        assert_eq!(
            after.1 > before.1,
            redrawn,
            "the top bar draws again on {day} only for a new glyph: {before:?} -> {after:?}"
        );
        assert!(
            dilla_desktop::automation::probed(id, "topbar-seasonal").is_some(),
            "drawn on {day}"
        );
    }
}

/// The tallest column of any pile, px.
fn tallest(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    heights(vcx, id)
        .iter()
        .flat_map(|(_, h)| h.iter().copied())
        .fold(0.0_f32, f32::max)
}

/// Review C2 (Copilot, PR #298): with the room nearly full a midnight into New Year throws the snow over a few frames; a
/// thick column is not deleted at once, and every pile is gone in the end, within the budget.
#[gpui::test]
fn a_full_budget_throws_the_piles_over_a_few_frames(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(30), true);
    pile_up(vcx, id);
    // The flakes still falling land first (new ones were stopped), so the room is not freed by midnight's own clearing.
    frames(vcx, 16, 400);
    assert!(tallest(vcx, id) >= 0.4, "there is a column a knock takes");
    // The room: all but one of the 900 pieces are in the air already.
    vcx.update(|_, cx| layer::fill_to(id, MAX_PIECES - 1, (900.0, 120.0), cx));
    midnight(vcx, dec(31));
    frames(vcx, 16, 1);
    assert_eq!(scene(vcx, id), Some(Scene::NewYear));
    assert!(
        tallest(vcx, id) >= 0.4,
        "the thick snow waits for room, it is not deleted: {}",
        snow_total(vcx, id)
    );
    let mut last = snow_total(vcx, id);
    for _ in 0..500 {
        frames(vcx, 16, 1);
        let now = snow_total(vcx, id);
        assert!(now <= last + 0.01, "no snow is added: {last} -> {now}");
        last = now;
        let parts: usize = vcx.update(|_, cx| layer::parts(id, cx)).iter().sum();
        assert!(parts <= MAX_PIECES, "within the budget: {parts}");
    }
    assert_eq!(snow_total(vcx, id), 0.0, "every pile was thrown");
}
