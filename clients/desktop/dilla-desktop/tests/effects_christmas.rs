//! Seasonal effects, slice C1: Christmas (24-26 December) in the real app. Santa hats on the avatars and a string of
//! lights under the top bar, over winter's snow.
#![cfg(feature = "automation")]

mod effects_support;

use effects_support::*;

use dilla_desktop::screens::effects::sim::holidays::DecorProbe;
use dilla_desktop::screens::effects::sim::rules::PauseReason;
use dilla_desktop::screens::effects::sim::{MAX_PIECES, Scene};
use dilla_desktop::screens::effects::{self, layer};
use dilla_desktop::seasonal::DateOverride;
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::ledge::{self, LedgeKind, LedgeRect, LedgeShape};
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowId, px};
use jiff::civil::{Date, date};

fn dec(day: i8) -> Option<Date> {
    Some(date(2026, 12, day))
}

fn visible(vcx: &mut VisualTestContext, id: WindowId) -> Vec<LedgeRect> {
    let mut out = Vec::new();
    vcx.update(|_, cx| ledge::visible(id, cx, &mut out));
    out
}

fn decor(vcx: &mut VisualTestContext, id: WindowId, what: &str) -> Vec<DecorProbe> {
    vcx.update(|_, cx| layer::decor(id, cx))
        .into_iter()
        .filter(|d| d.what == what)
        .collect()
}

fn scene(vcx: &mut VisualTestContext, id: WindowId) -> Option<Scene> {
    vcx.update(|_, cx| layer::scene(id, cx))
}

fn piled(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    heights(vcx, id)
        .iter()
        .flat_map(|(_, h)| h.iter())
        .sum::<f32>()
}

/// Frames until a pile is over 4 px, then no new flakes.
fn pile_up(vcx: &mut VisualTestContext, id: WindowId) {
    for _ in 0..40 {
        frames(vcx, 16, 100);
        if piled(vcx, id) > 4.0 {
            break;
        }
    }
    assert!(piled(vcx, id) > 4.0, "snow is piled");
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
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

/// The keys of the round avatars of `kind` that wear a hat (26 px and up).
fn wearers(vcx: &mut VisualTestContext, id: WindowId, kind: LedgeKind) -> Vec<u64> {
    let mut keys: Vec<u64> = visible(vcx, id)
        .into_iter()
        .filter(|l| {
            l.kind == kind
                && l.shape == LedgeShape::Circle
                && l.bounds.size.width >= px(26.0)
                && l.layer == 0
        })
        .map(|l| l.key)
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Review focus 1: 23 to 24 December keeps every pile, and the hats appear on the avatars at once.
#[gpui::test]
fn midnight_into_christmas_keeps_the_snow_and_adds_hats(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(23), true);
    pile_up(vcx, id);
    assert_eq!(scene(vcx, id), Some(Scene::Winter));
    assert!(decor(vcx, id, "hat").is_empty());
    let before = vcx.update(|_, cx| layer::snow_total(id, cx));
    midnight(vcx, dec(24));
    frames(vcx, 16, 1);
    assert_eq!(scene(vcx, id), Some(Scene::Christmas));
    let after = vcx.update(|_, cx| layer::snow_total(id, cx));
    assert!(
        after >= before - 0.01,
        "no pile was thrown: {before} -> {after}"
    );
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0, "nothing falls");
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(140));
    let avatars = wearers(vcx, id, LedgeKind::MessageAvatar);
    assert!(!avatars.is_empty(), "the fixture has message avatars");
    let hats = decor(vcx, id, "hat");
    for key in &avatars {
        assert_eq!(
            hats.iter().filter(|h| h.key == *key && h.on).count(),
            1,
            "a hat on each message avatar: {hats:?}"
        );
    }
    assert!(!decor(vcx, id, "bulb").is_empty(), "the lights are up");
}

/// Review focus 1: 26 to 27 December takes the hats and lights away quietly; the snow goes on.
#[gpui::test]
fn midnight_after_christmas_takes_hats_and_lights_away(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(26), true);
    frames(vcx, 16, 3);
    assert_eq!(scene(vcx, id), Some(Scene::Christmas));
    assert!(!decor(vcx, id, "hat").is_empty());
    assert!(!decor(vcx, id, "bulb").is_empty());
    pile_up(vcx, id);
    let before = vcx.update(|_, cx| layer::snow_total(id, cx));
    midnight(vcx, dec(27));
    frames(vcx, 16, 2);
    assert_eq!(scene(vcx, id), Some(Scene::Winter));
    assert!(
        vcx.update(|_, cx| layer::decor(id, cx)).is_empty(),
        "no hats and no bulbs"
    );
    assert_eq!(
        vcx.update(|_, cx| layer::parts(id, cx))[3],
        0,
        "no hat falls"
    );
    let after = vcx.update(|_, cx| layer::snow_total(id, cx));
    assert!(
        after >= before - 0.01,
        "the piles stay: {before} -> {after}"
    );
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(130));
    assert!(count(vcx, id).is_some(), "the snow goes on");
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    vcx.simulate_click(at, gpui::Modifiers::default());
    vcx.run_until_parked();
}

fn contains(b: &Bounds<Pixels>, (x, y): (f32, f32)) -> bool {
    b.contains(&gpui::point(px(x), px(y)))
}

/// Review focus 2: a hat over a member's avatar and a bulb over the header's Members button take no press.
#[gpui::test]
fn a_click_under_a_hat_and_a_bulb_presses(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    assert_eq!(scene(vcx, id), Some(Scene::Christmas));
    // A hat on a member's avatar: the press opens the member's profile card under it.
    let members = wearers(vcx, id, LedgeKind::MemberAvatar);
    let hat = decor(vcx, id, "hat")
        .into_iter()
        .find(|h| members.contains(&h.key) && h.on)
        .expect("a hat on a member's avatar");
    let row = visible(vcx, id)
        .into_iter()
        .find(|l| l.key == hat.key)
        .expect("its avatar")
        .bounds;
    assert!(
        contains(&row, hat.at),
        "the hat sits on the avatar: {row:?} {hat:?}"
    );
    assert!(vcx.debug_bounds("members-profile-card").is_none());
    click(vcx, gpui::point(px(hat.at.0), px(hat.at.1)));
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert!(
        vcx.debug_bounds("members-profile-card").is_some(),
        "the click went through the hat to the member"
    );
    vcx.simulate_keystrokes("escape");
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert!(
        vcx.debug_bounds("members-profile-card").is_none(),
        "the card closed"
    );
    // A bulb over the Members button: the press closes the member list.
    let button =
        dilla_desktop::automation::probed(id, "header-members").expect("the Members button");
    let bulb = decor(vcx, id, "bulb")
        .into_iter()
        .find(|b| b.on && contains(&button, b.at))
        .unwrap_or_else(|| panic!("a bulb hangs over the Members button {button:?}"));
    click(vcx, gpui::point(px(bulb.at.0), px(bulb.at.1)));
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert!(
        wearers(vcx, id, LedgeKind::MemberAvatar).is_empty(),
        "the click went through the bulb: the member list closed"
    );
}

/// Spec §8: "Shake it off" sends some hats, one by one, and never all of them.
#[gpui::test]
fn shake_it_off_sends_some_hats_not_all(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    let hats = decor(vcx, id, "hat");
    assert!(hats.len() >= 2 && hats.iter().all(|h| h.on), "{hats:?}");
    vcx.update(|_, cx| effects::shake_off(id, cx));
    // The last of the command's knocks is at 350 ms and a hat goes up to 620 ms after its knock; none is back before
    // 2.6 s.
    frames(vcx, 16, 62);
    let hats = decor(vcx, id, "hat");
    let off = hats.iter().filter(|h| !h.on).count();
    assert!(off > 0, "some hats flew: {hats:?}");
    assert!(off < hats.len(), "at least one stays: {hats:?}");
}

/// Jonas answer 1: the title-bar button shows the tree on 24-26 December, winter's snowflake either side. At midnight
/// nothing else redraws the window: the layer's own frame sees the new glyph and draws the cached top bar again (Copilot,
/// PR #296), and only then.
#[gpui::test]
fn the_seasonal_button_shows_the_tree_on_christmas(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(23), true);
    frames(vcx, 16, 3);
    let renders = |vcx: &mut VisualTestContext| vcx.update(|_, cx| app.read(cx).render_counts(cx));
    let quiet = renders(vcx).1;
    frames(vcx, 16, 3);
    assert_eq!(
        renders(vcx).1,
        quiet,
        "a frame of snow leaves the screen part cached"
    );
    for (day, icon, redrawn) in [
        (24, IconName::TreePine, true),
        (25, IconName::TreePine, false),
        (26, IconName::TreePine, false),
        (27, IconName::Snowflake, true),
    ] {
        let before = renders(vcx);
        midnight(vcx, dec(day));
        frames(vcx, 16, 3);
        let shown = vcx
            .update(|_, cx| effects::button(cx))
            .map(|(s, _)| effects::icon_of(s));
        assert_eq!(shown, Some(icon), "{day} December");
        let after = renders(vcx);
        assert_eq!(
            after.1 > before.1,
            redrawn,
            "the top bar draws again on {day} December only for a new glyph: {before:?} -> {after:?}"
        );
        assert!(
            dilla_desktop::automation::probed(id, "topbar-seasonal").is_some(),
            "drawn on {day} December"
        );
    }
}

/// Final review: a paused layer asks no card to draw again for its hats. Under battery saver nothing steps, so a hat
/// knocked just before the pause stays where it was and the card has nothing new to draw.
#[gpui::test]
fn paused_hats_on_a_card_ask_for_no_redraws(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    let member = wearers(vcx, id, LedgeKind::MemberAvatar)[0];
    let row = visible(vcx, id)
        .into_iter()
        .find(|l| l.key == member)
        .expect("a member's avatar")
        .bounds;
    click(vcx, row.center());
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert!(
        vcx.debug_bounds("members-profile-card").is_some(),
        "the card is open"
    );
    assert!(
        visible(vcx, id).iter().any(|l| l.layer > 0),
        "the card has ledges of its own"
    );
    vcx.update(|_, cx| effects::shake_off(id, cx));
    frames(vcx, 16, 4);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    // The snow the shake threw still falls under battery saver, and asks for frames until it lands.
    for _ in 0..600 {
        if vcx.update(|_, cx| layer::loose(id, cx)) == 0 {
            break;
        }
        frames(vcx, 16, 1);
    }
    assert_eq!(
        vcx.update(|_, cx| layer::loose(id, cx)),
        0,
        "the thrown snow landed"
    );
    frames(vcx, 16, 2);
    let asks = vcx.update(|_, cx| layer::overlay_asks(id, cx));
    // (The card itself may still draw, a caret in its message field: only the layer's own asks are counted.)
    for _ in 0..20 {
        frames(vcx, 16, 1);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(
        vcx.update(|_, cx| layer::overlay_asks(id, cx)),
        asks,
        "the card is not asked to draw again"
    );
}

/// Copilot (PR #296): a brush right after a hat flew counts that hat in the room, so the snow it throws never takes the
/// budget past `MAX_PIECES`.
#[gpui::test]
fn a_brush_right_after_a_hat_flies_keeps_the_budget(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    pile_up(vcx, id);
    let hat = decor(vcx, id, "hat")
        .into_iter()
        .find(|h| h.on)
        .expect("a hat");
    // The tallest column of snow away from the hat's avatar.
    let (x, top) = vcx
        .update(|_, cx| layer::piles(id, cx))
        .into_iter()
        .filter(|(r, _)| !contains(&r.bounds, hat.at) && r.layer == 0)
        .flat_map(|(r, h)| {
            let (x0, w, n) = (
                f32::from(r.bounds.origin.x),
                f32::from(r.bounds.size.width),
                h.len() as f32,
            );
            let top = f32::from(r.bounds.origin.y);
            h.into_iter()
                .enumerate()
                .map(move |(i, v)| (x0 + (i as f32 + 0.5) * w / n, top, v))
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(x, top, _)| (x, top))
        .expect("a pile");
    let bodies = vcx.update(|_, cx| layer::parts(id, cx))[3];
    // Two moves within one frame (no frame runs in between to share the room out again): the first knocks the hat off;
    // the field is then filled to the budget but for what the hat took, and the second lands on the pile.
    let air = (400.0, 200.0);
    let thrown = vcx.update(|_, cx| {
        layer::brush_at(id, hat.at, cx);
        let parts = layer::parts(id, cx);
        let others: usize = parts[1..].iter().sum();
        layer::fill_to(id, MAX_PIECES - others, air, cx);
        let full = layer::parts(id, cx).iter().sum::<usize>();
        layer::brush_at(id, (x, top + 2.0), cx);
        let after = layer::parts(id, cx).iter().sum::<usize>();
        (parts[3], full, after)
    });
    assert_eq!(
        (thrown.0, thrown.1),
        (bodies + 1, MAX_PIECES),
        "the hat flew; the budget is full"
    );
    assert!(thrown.2 <= MAX_PIECES, "within the budget: {}", thrown.2);
}

/// Copilot (PR #296): the hats are clipped right of the server rail, as the snow keeps out of it, so a hat knocked
/// leftwards goes under the rail.
#[gpui::test]
fn no_hat_is_drawn_over_the_server_rail(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    let (ceiling, wall) = vcx.update(|_, cx| ledge::exclusions(id, cx));
    let wall = wall.expect("a server rail");
    assert!(wall > 0.0);
    vcx.update(|_, cx| effects::shake_off(id, cx));
    for _ in 0..60 {
        frames(vcx, 16, 1);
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

/// Review focus 5 (C0 review): under battery saver the hats keep still and keep their return timers; they come back on time
/// after the pause, not during it and not all at once when it ends.
#[gpui::test]
fn paused_hats_keep_still_and_keep_their_return_timers(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    vcx.update(|_, cx| effects::shake_off(id, cx));
    // Every knock has sent its hats (350 + 620 ms), none is back (2.6 s).
    frames(vcx, 16, 62);
    let off = |vcx: &mut VisualTestContext| -> Vec<u64> {
        decor(vcx, id, "hat")
            .into_iter()
            .filter(|h| !h.on)
            .map(|h| h.key)
            .collect()
    };
    let gone = off(vcx);
    assert!(!gone.is_empty(), "some hats flew");
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let held = vcx.update(|_, cx| layer::decor(id, cx));
    // Longer than any return (6.2 s): nothing moves, nothing comes back.
    frames(vcx, 100, 80);
    assert_eq!(vcx.update(|_, cx| layer::decor(id, cx)), held, "still");
    vcx.update(|_, cx| {
        effects::set_low_power(false, cx);
        effects::wake(id, cx);
    });
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), None);
    assert_eq!(off(vcx), gone, "their timers held: none is back at once");
    // About 1 s had passed of a return of 2.6 to 6.2 s: they come back within the rest of it.
    let mut ms = 0;
    while !off(vcx).is_empty() {
        frames(vcx, 16, 1);
        ms += 16;
        assert!(ms <= 5400, "back on their own timers");
    }
    assert!(ms >= 1000, "not before their time: {ms} ms");
}

/// Jonas answer 6 under a pause that stays visible (battery saver): the hats follow their avatars when the layout moves,
/// and an avatar that goes takes its hat with it, though no step runs.
#[gpui::test]
fn under_battery_saver_hats_follow_their_avatars_and_go_with_them(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    let members = wearers(vcx, id, LedgeKind::MemberAvatar);
    assert!(!members.is_empty(), "the fixture has member avatars");
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    // The window grows: the member list (on the right) moves with it.
    let before = decor(vcx, id, "hat");
    let size = vcx.update(|window, _| window.viewport_size());
    vcx.simulate_resize(gpui::size(size.width + px(120.0), size.height));
    redraw(vcx, &app);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let rows = visible(vcx, id);
    let after = decor(vcx, id, "hat");
    for key in &members {
        let row = rows
            .iter()
            .find(|l| l.key == *key)
            .expect("the avatar")
            .bounds;
        let was = before.iter().find(|h| h.key == *key).expect("its hat");
        let hat = after.iter().find(|h| h.key == *key).expect("its hat still");
        assert!(
            (hat.at.0 - was.at.0 - 120.0).abs() < 1.0,
            "it moved with the list: {was:?} -> {hat:?}"
        );
        assert!(contains(&row, hat.at), "on its avatar: {row:?} {hat:?}");
    }
    // The member list closes: its avatars go, and their hats with them.
    let button =
        dilla_desktop::automation::probed(id, "header-members").expect("the Members button");
    click(vcx, button.center());
    redraw(vcx, &app);
    assert!(
        wearers(vcx, id, LedgeKind::MemberAvatar).is_empty(),
        "the list closed"
    );
    let left = decor(vcx, id, "hat");
    assert!(
        left.iter().all(|h| !members.contains(&h.key)),
        "no hat is left where a member's avatar was: {left:?}"
    );
}

/// The Ctrl+K palette's scrim is see-through: the top bar and the rail stay where they are, so the lights still hang
/// under the bar and from the rail's edge (and the snow keeps out of them).
#[gpui::test]
fn the_palette_leaves_the_lights_under_the_top_bar(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 5);
    let edges = vcx.update(|_, cx| ledge::exclusions(id, cx));
    assert!(
        edges.0 > 0.0 && edges.1.is_some(),
        "a top bar and a rail: {edges:?}"
    );
    let first = decor(vcx, id, "bulb")[0];
    vcx.update(|_, cx| dilla_desktop::screens::search::request_open_in(id, cx));
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    vcx.update(|_, cx| ledge::paint_order_clear(id, cx));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let order = vcx.update(|_, cx| ledge::paint_order(id, cx));
    assert!(
        order
            .iter()
            .any(|p| matches!(p, ledge::Painted::Occluder { layer: 10, .. })),
        "the palette is open: {order:?}"
    );
    assert_eq!(
        vcx.update(|_, cx| ledge::exclusions(id, cx)),
        edges,
        "the bar and the rail stay"
    );
    let now = decor(vcx, id, "bulb")[0];
    assert_eq!(
        (now.i, now.at),
        (first.i, first.at),
        "the first bulb hangs where it did"
    );
}
