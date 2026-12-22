//! Seasonal effects, slice C2: New Year (31 December and 1 January) in the real app. Confetti and silent fireworks
//! instead of snow; the piles of 30 December are thrown at midnight.
#![cfg(feature = "automation")]

mod effects_support;

use effects_support::*;

use dilla_client::state::ChannelId;
use dilla_desktop::screens::effects::sim::Scene;
use dilla_desktop::screens::effects::sim::rules::PauseReason;
use dilla_desktop::screens::effects::{self, layer};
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
}
