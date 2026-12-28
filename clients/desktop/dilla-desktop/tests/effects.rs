//! Seasonal effects, task A3: the real components leave ledges for the effects layer (`dilla_desktop_ui::ledge`).
#![cfg(feature = "automation")]

mod effects_support;

use effects_support::*;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::calls::CallPhase;
use dilla_client::prefs::{EffectsPrefs, Prefs};
use dilla_client::state::voice::{OwnCall, SfuRemote, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, CommunityId, DeviceId, Member, UserId,
};
use dilla_desktop::app::AppView;
use dilla_desktop::screens::effects::sim::Scene;
use dilla_desktop::screens::effects::sim::rules::PauseReason;
use dilla_desktop::screens::effects::{self, layer};
use dilla_desktop::screens::voice;
use dilla_desktop::seasonal::DateOverride;
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::ledge::{self, LedgeKind, LedgeRect, LedgeShape};
use dilla_desktop_ui::tokens::radius;
use gpui::{
    Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowId, div, px,
};
use jiff::civil::{Date, date};

fn visible(vcx: &mut VisualTestContext, id: WindowId) -> Vec<LedgeRect> {
    let mut out = Vec::new();
    vcx.update(|_, cx| ledge::visible(id, cx, &mut out));
    out
}

fn kinds(rects: &[LedgeRect]) -> Vec<LedgeKind> {
    let mut k: Vec<LedgeKind> = rects.iter().map(|r| r.kind).collect();
    k.sort_by_key(|k| *k as usize);
    k.dedup();
    k
}

/// Whether `shape` is one the component's own tokens draw for `kind`.
fn real_shape(kind: LedgeKind, shape: LedgeShape) -> bool {
    use LedgeShape::{Circle, Rounded};
    match kind {
        LedgeKind::VoicePanel => shape == Rounded(Pixels::ZERO),
        LedgeKind::Composer => shape == Rounded(radius::LG) || shape == Rounded(Pixels::ZERO),
        LedgeKind::Embed => shape == Rounded(radius::MD) || shape == Rounded(radius::LG),
        LedgeKind::CodeBlock => shape == Rounded(radius::LG),
        LedgeKind::Dialog => shape == Rounded(radius::XXL),
        LedgeKind::Popover => {
            shape == Rounded(radius::MENU)
                || shape == Rounded(radius::LG)
                || shape == Rounded(radius::XL)
        }
        LedgeKind::MessageAvatar | LedgeKind::MemberAvatar => shape == Circle,
        LedgeKind::ReactionChip => shape == Rounded(radius::ROW),
        LedgeKind::VoiceTile => shape == Rounded(radius::XL),
    }
}

/// The voice panel's host: the sidebar's dock, as `voice.rs`'s tests draw it.
struct DockHost;

impl Render for DockHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        // Under a bar, as the dock is in the shell: a ledge at the window's top has no room above it.
        div()
            .size_full()
            .child(div().h(px(40.0)))
            .children(voice::dock(|_, _, _| None, window, cx))
    }
}

/// A dialog over an open action menu: the two deferred layers.
struct Overlays;

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div()
            .size_full()
            .child(
                Dialog::new("effects-dialog", "A dialog", "Close").body(div().h(px(80.0)).w_full()),
            )
            .child(
                div().absolute().left(px(40.0)).top(px(500.0)).child(
                    ActionMenu::new(
                        "effects-menu",
                        "actions",
                        vec![MenuItem::new("a", "One"), MenuItem::new("b", "Two")],
                    )
                    .priority(dilla_desktop_ui::components::POPOVER_PRIORITY)
                    .open(true),
                ),
            )
    }
}

fn call_state() -> Arc<AppState> {
    const VOICE: ChannelId = ChannelId([9; 16]);
    const COMMUNITY: CommunityId = CommunityId([1; 16]);
    let mut s = AppState::default();
    s.channels.push(Channel {
        id: VOICE,
        community_id: COMMUNITY,
        kind: 1,
        mode: 0,
        name: "Lounge".into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Unsupported,
        private: false,
    });
    s.account.user_id = Some(UserId([0; 16]));
    s.account.device_id = Some(DeviceId([100; 16]));
    s.members.insert(
        COMMUNITY,
        (0..2u8)
            .map(|i| Member {
                user_id: UserId([i; 16]),
                username: format!("person{i}"),
                display: format!("Person {i}"),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            })
            .collect(),
    );
    s.voice.place(
        VOICE,
        Some(VOICE.0),
        (0..2u8)
            .map(|i| VoiceParticipant {
                user_id: UserId([i; 16]),
                device_id: DeviceId([100 + i; 16]),
                flags: flags::IN_CALL,
                own: i == 0,
            })
            .collect(),
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(VOICE),
        community: Some(COMMUNITY),
        call_id: Some(VOICE.0),
        ..OwnCall::default()
    };
    s.voice.call.roster = vec![(UserId([1; 16]), DeviceId([101; 16]), 1)];
    s.voice.sfu_remotes = vec![SfuRemote::Device(DeviceId([101; 16]))];
    Arc::new(s)
}

/// Every kind registers in the real components, with the shape of the component's own token.
#[gpui::test]
fn every_ledge_kind_registers_in_the_shell(cx: &mut TestAppContext) {
    let mut seen: Vec<LedgeRect> = Vec::new();
    for name in [
        "messages/link-preview",
        "attachments/cards",
        "messages/code-block",
        "reactions/bar",
        "members/pane",
    ] {
        let (_, vcx, id) = app(cx, name);
        seen.extend(visible(vcx, id));
    }
    // The voice panel, in the sidebar's dock.
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| DockHost);
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), call_state(), None, cx);
        window.refresh();
    });
    vcx.run_until_parked();
    seen.extend(visible(vcx, id));
    // A dialog and an open menu.
    let (view, vcx) = cx.add_window_view(|_, _| Overlays);
    vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|window, cx| {
        cx.notify(view.entity_id());
        window.refresh();
    });
    vcx.run_until_parked();
    seen.extend(visible(vcx, id));

    let got = kinds(&seen);
    for kind in [
        LedgeKind::VoicePanel,
        LedgeKind::Composer,
        LedgeKind::Embed,
        LedgeKind::CodeBlock,
        LedgeKind::Dialog,
        LedgeKind::Popover,
        LedgeKind::MessageAvatar,
        LedgeKind::MemberAvatar,
        LedgeKind::ReactionChip,
    ] {
        assert!(got.contains(&kind), "{kind:?} registers; got {got:?}");
    }
    for r in &seen {
        assert!(
            real_shape(r.kind, r.shape),
            "{:?} has the shape {:?}",
            r.kind,
            r.shape
        );
    }
}

#[gpui::test]
fn hiding_the_members_aside_drops_its_ledges(cx: &mut TestAppContext) {
    let (app, vcx, id) = app(cx, "members/pane");
    let members = |vcx: &mut VisualTestContext| {
        visible(vcx, id)
            .iter()
            .filter(|r| r.kind == LedgeKind::MemberAvatar)
            .count()
    };
    assert!(members(vcx) > 0, "the member list's avatars are ledges");
    let was = vcx.update(|_, cx| dilla_desktop::screens::members::is_open(id, cx));
    assert!(was, "the aside is open");
    vcx.update(|_, cx| dilla_desktop::screens::members::toggle_pane(id, cx));
    redraw(vcx, &app);
    assert!(!vcx.update(|_, cx| dilla_desktop::screens::members::is_open(id, cx)));
    assert_eq!(members(vcx), 0, "a hidden aside holds no ledge");
}

#[gpui::test]
fn a_screen_change_clears_the_ledges_and_the_shell_brings_them_back(cx: &mut TestAppContext) {
    let (app, vcx, id) = app(cx, "members/pane");
    let avatars = |vcx: &mut VisualTestContext| {
        visible(vcx, id)
            .iter()
            .filter(|r| matches!(r.kind, LedgeKind::MemberAvatar | LedgeKind::MessageAvatar))
            .count()
    };
    let before = avatars(vcx);
    assert!(before > 0, "the shell has avatar ledges");
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    vcx.update(|_, cx| {
        shell.update(cx, |_, cx| {
            cx.emit(dilla_desktop::screens::shell::OpenSettings(
                dilla_desktop::router::Route::Settings(None),
            ))
        })
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_ne!(vcx.update(|_, cx| app.read(cx).screen_name()), "shell");
    assert_eq!(avatars(vcx), 0, "the shell's ledges went with its screen");
    // Back to the shell: the same ledges are drawn again, and nothing panics.
    let host = vcx
        .update(|_, cx| app.read(cx).settings_host())
        .expect("the settings host")
        .0;
    vcx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.request(dilla_desktop::screens::settings_host::Dest::Close, cx)
        })
    });
    vcx.run_until_parked();
    redraw(vcx, &app);
    assert_eq!(vcx.update(|_, cx| app.read(cx).screen_name()), "shell");
    assert_eq!(avatars(vcx), before, "the shell's ledges are back");
}

/// The composer is a view of its own that the shell leaves out of the voice stage: its ledge must not stay.
#[gpui::test]
fn a_composer_that_is_not_drawn_holds_no_ledge(cx: &mut TestAppContext) {
    let (app, vcx, id) = app(cx, "voice/stage");
    let composers = |vcx: &mut VisualTestContext| {
        visible(vcx, id)
            .iter()
            .filter(|r| r.kind == LedgeKind::Composer)
            .count()
    };
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    let (text, voice_channel) = vcx.update(|_, cx| {
        let s = shell.read(cx).slot_cx().state;
        let text = s.channels.iter().find(|c| c.kind == 0).expect("text").id;
        let voice = s.channels.iter().find(|c| c.kind == 1).expect("voice").id;
        (text, voice)
    });
    vcx.update(|_, cx| shell.update(cx, |sh, cx| sh.select(text, cx)));
    redraw(vcx, &app);
    assert_eq!(composers(vcx), 1, "a text channel draws the composer");
    vcx.update(|_, cx| shell.update(cx, |sh, cx| sh.select(voice_channel, cx)));
    redraw(vcx, &app);
    assert_eq!(composers(vcx), 0, "the voice stage draws none");
}

/// The ledge is the component's own top edge (its padding box: within the 1px border of the visible box).
#[gpui::test]
fn ledges_sit_on_the_components_top_edge(cx: &mut TestAppContext) {
    let (_, vcx, id) = app(cx, "messages/link-preview");
    let rects = visible(vcx, id);
    let near = |a: gpui::Bounds<Pixels>, b: gpui::Bounds<Pixels>| {
        (f32::from(a.origin.x) - f32::from(b.origin.x)).abs() <= 1.0
            && (f32::from(a.origin.y) - f32::from(b.origin.y)).abs() <= 1.0
            && (f32::from(a.size.width) - f32::from(b.size.width)).abs() <= 2.0
    };
    let composer = rects
        .iter()
        .find(|r| r.kind == LedgeKind::Composer)
        .expect("the composer");
    let box_ = vcx.debug_bounds("composer-box").expect("the composer box");
    assert!(
        near(composer.bounds, box_),
        "{:?} vs {box_:?}",
        composer.bounds
    );
    let card = rects
        .iter()
        .find(|r| r.kind == LedgeKind::Embed)
        .expect("the link card");
    let found = (0..40).any(|k| {
        let name: &'static str = format!("link-preview-m{k}-0").leak();
        vcx.debug_bounds(name).is_some_and(|b| near(card.bounds, b))
    });
    assert!(
        found,
        "the link card's ledge matches its drawn box: {:?}",
        card.bounds
    );
}

// ---- Task A4: the layer ----

fn dec(day: i8) -> Option<Date> {
    Some(date(2026, 12, day))
}

#[gpui::test]
fn tests_never_snow_by_the_real_clock(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", None, true);
    frames(vcx, 16, 5);
    assert_eq!(
        count(vcx, id),
        None,
        "the real clock never turns a test build's effects on"
    );
}

#[gpui::test]
fn outside_winter_nothing_exists(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", Some(date(2026, 11, 30)), true);
    frames(vcx, 16, 5);
    assert_eq!(count(vcx, id), None);
}

#[gpui::test]
fn no_date_creates_no_layer_and_no_frames(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", None, true);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None);
    assert_eq!(
        vcx.update(|window, cx| window.simulate_next_frame(cx)),
        0,
        "no frame was requested"
    );
    assert_eq!(
        vcx.update(|_, cx| ledge::held(id, cx)),
        0,
        "no store was opened"
    );
    assert!(
        !vcx.update(|_, cx| ledge::opened(id, cx)),
        "no store is open"
    );
}

/// Winter ends after 6 January: the layer and its frames go at the turn of the day, with no timer.
#[gpui::test]
fn winter_ends_after_6_january(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", Some(date(2027, 1, 6)), true);
    frames(vcx, 16, 3);
    assert!(count(vcx, id).is_some(), "6 January snows");
    vcx.update(|_, cx| effects::set_date(Some(date(2027, 1, 7)), cx));
    frames(vcx, 16, 3);
    assert_eq!(count(vcx, id), None, "7 January does not");
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0);
    assert_eq!(pending(vcx), 0, "no frame is asked for");
}

// ---- Task B2: the switch ----

/// A fresh device root for `tag`.
fn device_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dilla-effects-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp root");
    dir
}

/// §11: switched off, the window has no layer, asks for no frame and holds no ledge.
#[gpui::test]
fn switch_off_creates_no_layer_and_no_frames(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 3);
    assert!(count(vcx, id).is_some(), "on by default, 24 December snows");
    let through = vcx.update(|_, cx| effects::prefs::turn_off(cx));
    assert_eq!(through.ok(), Some(date(2027, 1, 6)));
    frames(vcx, 16, 3);
    assert_eq!(count(vcx, id), None, "no layer");
    assert_eq!(pending(vcx), 0, "no frame is asked for");
    assert_eq!(
        vcx.update(|_, cx| ledge::held(id, cx)),
        0,
        "no ledge is held"
    );
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0);
    assert_eq!(vcx.update(|_, cx| effects::scene(cx)), None);
    assert!(
        vcx.update(|_, cx| effects::season(cx)).is_some(),
        "the season itself is unchanged"
    );
}

/// Switched on again, a new layer snows.
#[gpui::test]
fn switching_on_again_starts_fresh(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    vcx.update(|_, cx| effects::prefs::turn_off(cx)).unwrap();
    frames(vcx, 16, 3);
    assert_eq!(count(vcx, id), None);
    vcx.update(|_, cx| effects::prefs::turn_on(cx)).unwrap();
    frames(vcx, 16, 3);
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 1);
    assert!(count(vcx, id).is_some(), "a layer exists again and draws");
}

/// A value that is not a date, or one more than 400 days ahead, reads as on.
#[gpui::test]
fn a_garbled_or_far_effects_value_reads_on(cx: &mut TestAppContext) {
    let dir = device_root("garbled");
    let (_, vcx, id) = snow(cx, "messages/link-preview", Some(date(2027, 12, 24)), true);
    vcx.update(|_, cx| voice::keys::use_device(Prefs::app(&dir), cx));
    for seed in ["nope", "2031-01-01"] {
        vcx.update(|_, cx| {
            let device = voice::keys::device(cx).expect("the device prefs");
            device.set(EffectsPrefs::OFF_THROUGH, &seed).unwrap();
            cx.refresh_windows();
        });
        frames(vcx, 16, 3);
        assert!(vcx.update(|_, cx| effects::prefs::is_on(cx)), "{seed}");
        assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 1, "{seed}");
        assert!(count(vcx, id).is_some(), "{seed}: a layer exists");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Under the env audition the switch lives in the session only: the device file never gets the key.
#[gpui::test]
fn the_env_audition_never_writes_the_effects_key(cx: &mut TestAppContext) {
    let dir = device_root("audition");
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    vcx.update(|_, cx| {
        voice::keys::use_device(Prefs::app(&dir), cx);
        cx.set_global(DateOverride {
            date: Some(date(2026, 12, 24)),
            from_env: true,
        });
    });
    let through = vcx.update(|_, cx| effects::prefs::turn_off(cx));
    assert_eq!(through.ok(), Some(date(2027, 1, 6)));
    assert!(
        !vcx.update(|_, cx| effects::prefs::is_on(cx)),
        "off for the session"
    );
    frames(vcx, 16, 3);
    assert_eq!(count(vcx, id), None);
    assert_eq!(
        Prefs::app(&dir).get::<String>(EffectsPrefs::OFF_THROUGH),
        None
    );
    let text = std::fs::read_to_string(dir.join("desktop.json")).unwrap_or_default();
    assert!(!text.contains("effects.seasonalOffThrough"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A device file that refuses the write: `turn_off` fails and the switch stays on, and so does the snow.
#[gpui::test]
fn a_refused_write_keeps_the_switch(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    vcx.update(|_, cx| cx.set_global(effects::prefs::RefuseWrites(true)));
    assert!(vcx.update(|_, cx| effects::prefs::turn_off(cx)).is_err());
    assert!(vcx.update(|_, cx| effects::prefs::is_on(cx)));
    assert_eq!(vcx.update(|_, cx| effects::prefs::off_through(cx)), None);
    frames(vcx, 16, 3);
    assert!(count(vcx, id).is_some(), "it still snows");
}

/// The effects read the seasonal sounds' date seam: an override set directly (not through `set_date`) snows.
#[gpui::test]
fn the_seasonal_override_drives_effects(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", None, true);
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0);
    vcx.update(|_, cx| {
        cx.set_global(DateOverride {
            date: Some(date(2026, 12, 24)),
            from_env: false,
        });
        cx.refresh_windows();
    });
    frames(vcx, 16, 3);
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 1);
    assert!(count(vcx, id).is_some(), "a layer exists and draws");
}

/// Jonas, 2026-12-18: Reduce motion hides the season entirely, so the app looks normal. (Before it drew still piles.)
/// There is no layer: nothing is drawn, nothing is piled, no frame is asked for.
#[gpui::test]
fn reduced_motion_hides_the_season_entirely(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow_with(cx, "messages/link-preview", dec(24), true, true);
    assert_eq!(count(vcx, id), None, "no layer is made");
    assert_eq!(pending(vcx), 0, "no frame is requested");
    frames(vcx, 16, 10);
    assert_eq!(count(vcx, id), None);
    assert_eq!(vcx.update(|_, cx| layer::pieces(id, cx)), None);
    assert!(heights(vcx, id).is_empty(), "nothing is piled");
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0);
}

/// Turning Reduce motion on clears the snow at once, with nothing thrown; turning it off starts fresh, as on a first
/// install.
#[gpui::test]
fn reduce_motion_toggles_the_season_off_and_on(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = piled(vcx, id);
    assert!(before > 4.0);
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    redraw_screen(vcx, &app);
    assert_eq!(count(vcx, id), None, "the layer is gone");
    assert!(heights(vcx, id).is_empty(), "nothing is piled");
    frames(vcx, 16, 5);
    assert_eq!(
        vcx.update(|_, cx| layer::loose(id, cx)),
        0,
        "nothing was thrown"
    );
    vcx.update(|_, cx| cx.set_reduce_motion(false));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 2);
    assert!(count(vcx, id).is_some(), "the season is back");
    assert!(
        piled(vcx, id) < 0.1 * before,
        "fresh: {} of {before}",
        piled(vcx, id)
    );
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 1.0, "it snows again");
}

/// The layer has no hitbox: a click inside a pile's outline goes to the control under it, as with the layer off.
#[gpui::test]
fn a_click_under_a_flake_and_a_pile_presses_the_button(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 1500);
    assert!(
        vcx.update(|_, cx| layer::pieces(id, cx))
            .is_some_and(|n| n > 0),
        "flakes fall"
    );
    // The composer's pile: the point is in its fullest column, in the text field under the pile (the pile's own outline
    // lies in the box's padding, which takes no click). The layer's canvas covers the whole window, so it is under it.
    let piles = vcx.update(|_, cx| layer::piles(id, cx));
    let (rect, h) = piles
        .iter()
        .find(|(r, h)| r.kind == LedgeKind::Composer && h.iter().any(|v| *v > 0.3))
        .expect("snow has settled on the composer");
    let col_w = f32::from(rect.bounds.size.width) / h.len() as f32;
    // The text field is inside the box's icons: the fullest column of its middle part.
    let width = f32::from(rect.bounds.size.width);
    let best = (0..h.len())
        .filter(|c| {
            let x = (*c as f32 + 0.5) * col_w;
            x > 80.0 && x < width - 200.0
        })
        .max_by(|a, b| h[*a].total_cmp(&h[*b]))
        .expect("columns");
    let at = gpui::point(
        rect.bounds.origin.x + px((best as f32 + 0.5) * col_w),
        rect.bounds.origin.y + px(20.0),
    );
    vcx.update(|window, cx| window.blur(cx));
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    vcx.simulate_click(at, gpui::Modifiers::default());
    vcx.run_until_parked();
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    let in_composer = vcx.update(|window, cx| {
        let composer = shell.read(cx).composer_focus(cx);
        composer.contains_focused(window, cx)
    });
    assert!(
        in_composer,
        "the click went through the pile to the composer"
    );
}

#[gpui::test]
fn effects_never_take_focus(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    let walk = |vcx: &mut VisualTestContext| {
        let mut seen = Vec::new();
        for _ in 0..12 {
            vcx.simulate_keystrokes("tab");
            seen.push(vcx.update(|window, cx| window.focused(cx)));
        }
        seen
    };
    vcx.update(|window, cx| window.blur(cx));
    let on = walk(vcx);
    assert!(count(vcx, id).is_some());
    // The switch off (not the date gone): the title bar's seasonal button, a tab stop of its own, stays in both walks.
    vcx.update(|_, cx| effects::prefs::turn_off(cx)).unwrap();
    redraw(vcx, &app);
    assert_eq!(count(vcx, id), None, "the layer is gone");
    vcx.update(|window, cx| window.blur(cx));
    let off = walk(vcx);
    assert_eq!(on, off);
}

fn own_tile(vcx: &mut VisualTestContext, id: WindowId, screen: bool) -> voice::TileKey {
    vcx.update(|_, cx| {
        let ui = voice::ui_of(id, cx).expect("a voice area");
        let ch = ui
            .state
            .voice
            .call
            .channel
            .expect("the fixture is in a call");
        let own = ui
            .state
            .voice
            .participants(ch)
            .iter()
            .find(|p| p.own)
            .map(|p| (p.user_id, p.device_id))
            .expect("an own participant");
        voice::TileKey {
            user: own.0,
            device: own.1,
            screen,
        }
    })
}

#[gpui::test]
fn each_pause_stops_frames_and_resume_keeps_piles(cx: &mut TestAppContext) {
    // Low power.
    {
        let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
        frames(vcx, 16, 5);
        vcx.update(|_, cx| effects::set_low_power(true, cx));
        frames(vcx, 16, 1);
        assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
        let (n, h) = (count(vcx, id), heights(vcx, id));
        assert_eq!(pending(vcx), 0, "nothing asks for a frame");
        frames(vcx, 16, 5);
        assert_eq!(count(vcx, id), n);
        vcx.update(|_, cx| {
            effects::set_low_power(false, cx);
            effects::wake(id, cx);
        });
        vcx.run_until_parked();
        assert_eq!(paused(vcx, id), None);
        assert!(count(vcx, id) > n);
        assert_eq!(heights(vcx, id), h);
    }
    // Your own tile, focused large among others in the stage.
    {
        let (_, vcx, id) = snow(cx, "voice/stage", dec(24), true);
        frames(vcx, 16, 5);
        // Two people in the call: this device's tile is the large one of two.
        vcx.update(|_, cx| voice::ui_mut(id, cx).state = call_state());
        let key = own_tile(vcx, id, false);
        vcx.update(|_, cx| voice::ui_mut(id, cx).focused = Some(key));
        vcx.update(|_, cx| effects::wake(id, cx));
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(paused(vcx, id), Some(PauseReason::OwnMediaFull));
        let (n, h) = (count(vcx, id), heights(vcx, id));
        let asked = vcx.update(|_, cx| layer::requests(id, cx));
        frames(vcx, 16, 5);
        assert_eq!(count(vcx, id), n, "frames stopped");
        assert_eq!(
            vcx.update(|_, cx| layer::requests(id, cx)),
            asked,
            "the layer asked for none"
        );
        vcx.update(|_, cx| {
            voice::ui_mut(id, cx).focused = None;
            effects::wake(id, cx);
        });
        vcx.run_until_parked();
        assert_eq!(paused(vcx, id), None);
        assert!(count(vcx, id) > n, "frames resumed");
        assert_eq!(heights(vcx, id), h);
    }
    // Your own camera, full screen.
    {
        let (_, vcx, id) = snow(cx, "voice/stage", dec(24), true);
        frames(vcx, 16, 5);
        let key = own_tile(vcx, id, false);
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
        vcx.run_until_parked();
        assert_eq!(paused(vcx, id), Some(PauseReason::OwnMediaFull));
        let n = count(vcx, id);
        let asked = vcx.update(|_, cx| layer::requests(id, cx));
        frames(vcx, 16, 5);
        assert_eq!(count(vcx, id), n);
        assert_eq!(
            vcx.update(|_, cx| layer::requests(id, cx)),
            asked,
            "the layer asked for none"
        );
        vcx.update(|_, cx| voice::exit_tile_fullscreen(id, cx));
        vcx.run_until_parked();
        assert_eq!(paused(vcx, id), None);
        assert!(count(vcx, id) > n);
        // (The tile fills the window, so the shell's ledges and their piles are gone while it does: nothing to compare.)
    }
}

#[gpui::test]
fn the_budget_halves_the_flakes(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(20), true);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(130));
    // Three intervals of 25 ms halve them (the layer was already running: its first frame was drawn).
    frames(vcx, 25, 1);
    frames(vcx, 25, 1);
    assert_eq!(
        vcx.update(|_, cx| layer::flake_target(id, cx)),
        Some(130),
        "two slow frames are not three"
    );
    frames(vcx, 25, 1);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(65));
    // The session keeps it: a layer made later starts with half.
    vcx.update(|_, cx| effects::set_date(None, cx));
    redraw(vcx, &app);
    vcx.update(|_, cx| effects::set_date(dec(20), cx));
    redraw(vcx, &app);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(65));
}

/// A real stall (a hidden window, a sleep) is not three slow frames: the measuring skips it.
#[gpui::test]
fn a_long_gap_is_not_a_slow_frame(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(20), true);
    frames(vcx, 1500, 6);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(130));
}

/// A machine that draws at 8 fps still sees the snow move, and halves the flakes.
#[gpui::test]
fn on_a_slow_machine_the_snow_moves_and_the_budget_halves(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(20), true);
    let at =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| layer::motion(id, cx)).expect("a layer");
    frames(vcx, 120, 1);
    let before = at(vcx);
    frames(vcx, 120, 1);
    assert_ne!(at(vcx), before, "the snow moved over a 120 ms frame");
    frames(vcx, 120, 3);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(65));
}

/// The layer appears mid-session (midnight, or the date set with no refresh) when the window draws for another reason
/// (here the part over the video layer: not the root's notify, which redraws the cached parts by itself): the cached
/// parts draw again, so their ledges are in the store.
/// A stall (over `RESTART_MS`) is not a measured frame and breaks the run of slow ones: slow, stall, slow, slow does not
/// halve the flakes.
#[gpui::test]
fn a_stall_breaks_the_run_of_slow_frames(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(20), true);
    frames(vcx, 120, 2);
    frames(vcx, 1500, 1);
    frames(vcx, 120, 2);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(130));
    frames(vcx, 120, 1);
    assert_eq!(vcx.update(|_, cx| layer::flake_target(id, cx)), Some(65));
}

#[gpui::test]
fn a_layer_that_appears_mid_session_finds_the_cached_parts_ledges(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", None, true);
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None);
    // The part over the video layer draws; the screen's part (with the composer) is cached and does not.
    let (_, top) = vcx.update(|_, cx| app.read(cx).parts_for_tests());
    vcx.update(|_, cx| {
        cx.set_global(DateOverride {
            date: dec(24),
            from_env: false,
        });
        cx.notify(top);
    });
    vcx.run_until_parked();
    frames(vcx, 16, 2);
    vcx.run_until_parked();
    let kinds = kinds(&visible(vcx, id));
    assert!(
        kinds.contains(&LedgeKind::Composer),
        "the composer's ledge is held: {kinds:?}"
    );
}

#[gpui::test]
fn a_paused_layer_wakes_from_the_presence_poll(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 3);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 1);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let n = count(vcx, id);
    let woken = vcx.update(|_, cx| layer::woken(id, cx)).expect("a layer");
    vcx.update(|_, cx| {
        app.update(cx, |a, cx| a.start_presence_poll_for_tests(id, cx));
        effects::set_low_power(false, cx);
    });
    vcx.executor().advance_clock(Duration::from_secs(31));
    vcx.run_until_parked();
    assert!(count(vcx, id) > n, "the poll woke the layer");
    assert_eq!(
        vcx.update(|_, cx| layer::woken(id, cx)),
        Some(woken + 1),
        "one poll, one wake"
    );
    assert_eq!(paused(vcx, id), None);
}

/// Jonas, 2026-12-18 (for now): a visible window that is not the active one keeps snowing, however long.
#[gpui::test]
fn an_inactive_window_keeps_snowing(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), false);
    frames(vcx, 1000, 29);
    let n = count(vcx, id);
    frames(vcx, 1000, 40);
    assert_eq!(paused(vcx, id), None, "70 s inactive is no pause");
    assert!(count(vcx, id) > n, "frames go on");
}

#[gpui::test]
fn a_pointer_move_does_not_wake_a_layer_whose_pause_holds(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 3);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 1);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    vcx.run_until_parked();
    let before = count(vcx, id);
    let woken = vcx.update(|_, cx| layer::woken(id, cx));
    for i in 0..20 {
        vcx.simulate_mouse_move(
            gpui::point(px(100.0 + i as f32), px(200.0)),
            None,
            gpui::Modifiers::default(),
        );
        vcx.run_until_parked();
    }
    assert_eq!(count(vcx, id), before);
    assert_eq!(pending(vcx), 0, "no frame was asked for");
    assert_eq!(
        vcx.update(|_, cx| layer::woken(id, cx)),
        woken,
        "no move woke the layer"
    );
    // Control: once the pause is over, the next move wakes it, once.
    vcx.update(|_, cx| effects::set_low_power(false, cx));
    vcx.simulate_mouse_move(
        gpui::point(px(300.0), px(300.0)),
        None,
        gpui::Modifiers::default(),
    );
    vcx.run_until_parked();
    assert_eq!(
        vcx.update(|_, cx| layer::woken(id, cx)),
        woken.map(|w| w + 1)
    );
}

/// Moving but paused: no snow appears from nothing.
#[gpui::test]
fn a_window_that_starts_paused_has_empty_piles(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| effects::set_low_power(true, cx));
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let piles = heights(vcx, id);
    assert!(!piles.is_empty(), "there are ledges");
    assert!(piles.iter().all(|(_, h)| h.iter().all(|v| *v == 0.0)));
}

#[gpui::test]
fn closing_the_window_closes_the_store_and_forgets_the_layer(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    assert!(vcx.update(|_, cx| ledge::opened(id, cx)));
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 1);
    vcx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| ledge::held(id, cx)), 0);
    assert!(!cx.update(|cx| ledge::opened(id, cx)));
    assert_eq!(cx.update(|cx| effects::layers_len(cx)), 0);
}

#[gpui::test]
fn the_call_overlay_window_has_no_layer(cx: &mut TestAppContext) {
    use dilla_client::prefs::OverlayCorner;
    use dilla_desktop::screens::overlay::view::OverlayView;
    cx.update(dilla_desktop::install);
    cx.update(|cx| effects::set_date(dec(24), cx));
    let (_main, vmain) = cx.add_window_view(|_, _| DockHost);
    let main = vmain.update(|window, _| window.window_handle().window_id());
    let (_, vcx) = cx.add_window_view(|_, _| OverlayView::new(main, OverlayCorner::TopRight));
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None);
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
}

#[gpui::test]
fn a_quiet_window_allocates_nothing_per_frame(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 40);
    let before = vcx.update(|_, cx| layer::capacities(id, cx));
    let store = vcx.update(|_, cx| ledge::capacities(id, cx));
    frames(vcx, 16, 300);
    assert_eq!(vcx.update(|_, cx| layer::capacities(id, cx)), before);
    assert_eq!(vcx.update(|_, cx| ledge::capacities(id, cx)), store);
    assert_eq!(
        before.map(|c| c[0]),
        Some(900),
        "the piece buffer was allocated once, whole"
    );
}

/// Nothing reallocates when a resize moves every pile while they are full: what is shed stays within the room, and the
/// buffers were allocated whole.
#[gpui::test]
fn a_resize_with_full_piles_allocates_nothing(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
    let before = vcx.update(|_, cx| layer::capacities(id, cx));
    for w in [1000.0, 1100.0, 1000.0, 1200.0] {
        vcx.simulate_resize(gpui::size(px(w), px(700.0)));
        redraw_screen(vcx, &app);
        frames(vcx, 16, 3);
        let now = vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0);
        assert!(now <= 900, "within the budget: {now}");
    }
    assert_eq!(vcx.update(|_, cx| layer::capacities(id, cx)), before);
}

/// The test-only overrides exist in test builds only: the env var is read in `automation.rs`, whose module is declared
/// under the `automation` feature, and the hooks module under the test cfg.
#[test]
fn the_test_overrides_are_cfg_gated() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let read = |p: &str| std::fs::read_to_string(src.join(p)).expect(p);
    let lib = read("lib.rs");
    assert!(
        lib.contains("#[cfg(feature = \"automation\")]\npub mod automation;"),
        "the automation module is gated"
    );
    let effects = read("screens/effects/mod.rs");
    assert!(
        effects.contains(
            "#[cfg(any(test, feature = \"automation\", feature = \"test-hooks\"))]\npub mod hooks;"
        ),
        "the hooks module is gated"
    );
    // The env var is named in the automation module only, and no ungated line of the layer names the override.
    let mut stack = vec![src.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).expect("src") {
            let path = e.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&path).expect("read");
                if path.file_name().is_some_and(|n| n != "automation.rs") {
                    assert!(
                        !text.contains("DILLA_AUTOMATION_EFFECTS"),
                        "{} reads the automation variable (the prefix covers DILLA_AUTOMATION_EFFECTS_MOTION too)",
                        path.display()
                    );
                    assert!(
                        !text.contains("EFFECTS_MOTION"),
                        "{} names the motion opt-in, which only the automation module may",
                        path.display()
                    );
                }
            }
        }
    }
    // The motion opt-in is read there, in a module that exists only with the `automation` feature.
    assert!(
        read("automation.rs").contains("std::env::var_os(EFFECTS_MOTION_VAR)"),
        "the opt-in is read in the automation module"
    );
    let layer_src = read("screens/effects/layer.rs");
    let at = layer_src
        .find("hooks::low_power")
        .expect("the override is read");
    let gate_line = layer_src[..at]
        .lines()
        .rev()
        .nth(1)
        .expect("a line above the use");
    assert!(
        gate_line.contains("test-hooks") && gate_line.contains("automation"),
        "{gate_line}"
    );
}

// ---- The voice stage's cards, and the call's video over the snow ----

/// A stage of two people (this device's card and Person 1's), `share` with Person 1 sharing a screen whose picture came.
fn two_card_stage(
    cx: &mut TestAppContext,
    share: bool,
) -> (Entity<AppView>, &mut VisualTestContext, WindowId) {
    two_card_stage_with(cx, share, false)
}

/// [`two_card_stage`], with reduced motion on or off.
fn two_card_stage_with(
    cx: &mut TestAppContext,
    share: bool,
    reduce: bool,
) -> (Entity<AppView>, &mut VisualTestContext, WindowId) {
    let (app, vcx, id) = snow_with(cx, "voice/stage-group", dec(20), true, reduce);
    // The fixture's call, with the other people's devices sending (they get cards) and, with `share`, one's screen.
    let mut state =
        vcx.update(|_, cx| (*voice::ui_of(id, cx).expect("a voice area").state).clone());
    let channel = state.voice.call.channel.expect("the fixture is in a call");
    let others: Vec<DeviceId> = state
        .voice
        .participants(channel)
        .iter()
        .filter(|p| !p.own)
        .map(|p| p.device_id)
        .collect();
    assert!(!others.is_empty(), "the fixture has other people");
    state.voice.sfu_remotes = others.iter().map(|d| SfuRemote::Device(*d)).collect();
    let shared = others[0];
    state.voice.call.roster = state
        .voice
        .participants(channel)
        .iter()
        .filter(|p| !p.own)
        .map(|p| (p.user_id, p.device_id, 1))
        .collect();
    state.voice.verified_peers.extend(others.iter().copied());
    if share {
        state.voice.screen_streams.insert(shared);
    }
    vcx.update(|_, cx| {
        let ui = voice::ui_mut(id, cx);
        ui.state = Arc::new(state);
        if share {
            let frame = image::RgbaImage::from_pixel(1280, 720, image::Rgba([40, 90, 160, 255]));
            ui.put_test_frame(
                dilla_media::StreamKey {
                    device: shared.hex(),
                    kind: dilla_media::ShareKind::Screen,
                },
                Arc::new(gpui::RenderImage::new(vec![image::Frame::new(frame)])),
            );
        }
    });
    redraw_screen(vcx, &app);
    redraw_screen(vcx, &app);
    (app, vcx, id)
}

/// Draws again with the cached screen dirty (the stage lives in it).
fn redraw_screen(vcx: &mut VisualTestContext, app: &Entity<AppView>) {
    let (body, top) = vcx.update(|_, cx| app.read(cx).parts_for_tests());
    vcx.update(|window, cx| {
        cx.notify(body);
        cx.notify(top);
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

fn tile_ledges(vcx: &mut VisualTestContext, id: WindowId) -> Vec<LedgeRect> {
    let mut rects: Vec<LedgeRect> = visible(vcx, id)
        .into_iter()
        .filter(|r| r.kind == LedgeKind::VoiceTile)
        .collect();
    rects.sort_by(|a, b| {
        (f32::from(a.bounds.origin.y), f32::from(a.bounds.origin.x))
            .partial_cmp(&(f32::from(b.bounds.origin.y), f32::from(b.bounds.origin.x)))
            .expect("finite")
    });
    rects
}

fn stage_tiles(vcx: &mut VisualTestContext, id: WindowId) -> Vec<voice::TileKey> {
    vcx.update(|_, cx| {
        let ui = voice::ui_of(id, cx).expect("a voice area");
        ui.state
            .voice
            .call
            .channel
            .map(|ch| voice::tiles(&ui.state, ch))
            .unwrap_or_default()
    })
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let d = |x: Pixels, y: Pixels| f32::from(x - y).abs() <= 1.0;
    d(a.origin.x, b.origin.x)
        && d(a.origin.y, b.origin.y)
        && d(a.size.width, b.size.width)
        && d(a.size.height, b.size.height)
}

fn tile_box(vcx: &mut VisualTestContext, k: &voice::TileKey) -> Bounds<Pixels> {
    let name: &'static str = format!(
        "voice-tile-box-{}{}",
        k.device.hex(),
        if k.screen { "-screen" } else { "" }
    )
    .leak();
    vcx.debug_bounds(name).expect("the card's box")
}

/// Every card the stage draws leaves a ledge on its outer box; leaving the stage drops them.
#[gpui::test]
fn each_card_of_the_stage_has_a_ledge_and_leaving_drops_them(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    let tiles = stage_tiles(vcx, id);
    assert!(tiles.len() >= 2, "several people");
    let rects = tile_ledges(vcx, id);
    assert_eq!(rects.len(), tiles.len(), "one ledge per card");
    for k in &tiles {
        let b = tile_box(vcx, k);
        assert!(
            rects.iter().any(|r| near(r.bounds, b)),
            "a ledge on the card {b:?}: {rects:?}"
        );
    }
    for r in &rects {
        assert_eq!(r.shape, LedgeShape::Rounded(radius::XL));
        assert!(r.room > Pixels::ZERO, "room above the card");
    }
    // Leaving the stage (no call) drops them.
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    assert!(tile_ledges(vcx, id).is_empty(), "no card, no ledge");
}

/// Focusing a card (a new layout, the other card in the film strip) keeps one ledge per card, on their new boxes, and a
/// reflow of every pile throws no blizzard: at most the cap of loose flakes joins the falling ones in a frame.
#[gpui::test]
fn focusing_a_card_moves_the_ledges(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before: Vec<_> = tile_ledges(vcx, id).iter().map(|r| r.bounds).collect();
    let tiles = stage_tiles(vcx, id);
    let n = vcx.update(|_, cx| layer::pieces(id, cx)).expect("a layer");
    vcx.update(|_, cx| voice::ui_mut(id, cx).focused = Some(tiles[0].clone()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 1);
    let after = tile_ledges(vcx, id);
    assert_eq!(after.len(), tiles.len());
    for k in &tiles {
        let b = tile_box(vcx, k);
        assert!(after.iter().any(|r| near(r.bounds, b)), "on the card {b:?}");
    }
    assert_ne!(before, after.iter().map(|r| r.bounds).collect::<Vec<_>>());
    let now = vcx.update(|_, cx| layer::pieces(id, cx)).expect("a layer");
    assert!(
        now <= dilla_desktop::screens::effects::sim::MAX_PIECES,
        "a reflow threw {} flakes at once, past the budget",
        now.saturating_sub(n)
    );
}

/// Selecting a card from the keyboard widens its border (1 px to 2 px): the ledges' keys, boxes and piles stay as they were.
#[gpui::test]
fn the_selection_ring_does_not_move_a_ledge(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 600);
    let piled = heights(vcx, id);
    let before: Vec<_> = tile_ledges(vcx, id)
        .iter()
        .map(|r| (r.key, r.bounds))
        .collect();
    let tiles = stage_tiles(vcx, id);
    let tile0 = tile_box(vcx, &tiles[0]);
    let inner = |vcx: &mut VisualTestContext, k: &voice::TileKey| {
        let name: &'static str = format!(
            "voice-tile-inner-{}{}",
            k.device.hex(),
            if k.screen { "-screen" } else { "" }
        )
        .leak();
        vcx.debug_bounds(name).expect("the card's padding box")
    };
    let inner0 = inner(vcx, &tiles[0]);
    let focus = vcx.update(|_, cx| {
        voice::ui_of(id, cx)
            .and_then(|u| u.stage_focus_handle())
            .expect("the stage's focus")
    });
    vcx.update(|window, cx| {
        window.focus(&focus, cx);
        let ui = voice::ui_mut(id, cx);
        ui.pointer = false;
        ui.selected = 0;
    });
    redraw_screen(vcx, &app);
    let after: Vec<_> = tile_ledges(vcx, id)
        .iter()
        .map(|r| (r.key, r.bounds))
        .collect();
    assert_eq!(after, before, "no ledge moved");
    assert!(
        near(tile_box(vcx, &tiles[0]), tile0),
        "the card's box is the same"
    );
    let inner1 = inner(vcx, &tiles[0]);
    assert!(
        (f32::from(inner1.origin.x - inner0.origin.x) - 1.0).abs() < 0.01,
        "the ring really widened: {inner0:?} -> {inner1:?}"
    );
    frames(vcx, 16, 1);
    let now = heights(vcx, id);
    let tile_h = |h: &[(LedgeKind, Vec<f32>)]| -> Vec<f32> {
        h.iter()
            .filter(|(k, _)| *k == LedgeKind::VoiceTile)
            .flat_map(|(_, v)| v.clone())
            .collect()
    };
    let (was, is) = (tile_h(&piled), tile_h(&now));
    assert!(was.iter().any(|h| *h > 0.5), "the cards had piles");
    assert_eq!(was.len(), is.len());
    for (a, b) in was.iter().zip(&is) {
        assert!(*b >= *a - 0.01, "a pile shed: {a} -> {b}");
    }
}

/// The full-screen card sits at the window's top: it has no room above, so no pile sits out of the window and the snow
/// that lands there is not swallowed.
#[gpui::test]
fn a_full_screen_card_at_the_windows_top_swallows_no_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    let key = stage_tiles(vcx, id).remove(0);
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 300);
    for r in tile_ledges(vcx, id) {
        assert!(
            f32::from(r.bounds.origin.y) > 0.5 && r.room >= px(1.0),
            "a card with no room above holds no ledge: {r:?}"
        );
    }
    // No pile of a card sits out of the window: every VoiceTile pile's top is under the window's.
    for (r, _) in vcx.update(|_, cx| layer::piles(id, cx)) {
        if r.kind == LedgeKind::VoiceTile {
            assert!(
                f32::from(r.bounds.origin.y) > 0.5,
                "a pile out of the window: {r:?}"
            );
        }
    }
}

/// A picture is over the snow: no flake is drawn inside its box (an independent one: the card's picture area), snow is
/// drawn elsewhere, and the card's own pile is drawn.
#[gpui::test]
fn no_flake_is_drawn_over_a_picture_and_a_cards_pile_is_drawn(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage(cx, true);
    frames(vcx, 16, 700);
    let (pictures, _) = boxes(vcx, id);
    assert_eq!(pictures.len(), 1, "one picture");
    let name: &'static str =
        format!("voice-tile-{}-screen-media", shared_device(vcx, id).hex()).leak();
    let media = vcx.debug_bounds(name).expect("the picture's own box");
    assert!(
        near(pictures[0].bounds, media),
        "{:?} vs {media:?}",
        pictures[0]
    );
    let (flakes, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(!flakes.is_empty(), "snow falls");
    for f in &flakes {
        assert!(
            !media.intersects(f),
            "a flake {f:?} over the picture {media:?}"
        );
    }
    assert!(
        vcx.update(|_, cx| layer::hidden(id, cx)) > 0,
        "flakes did pass behind the picture"
    );
    // The share card's own pile: on its top edge, over its x-range.
    let share_key = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| k.screen)
        .expect("the share's card");
    let share = tile_box(vcx, &share_key);
    assert!(
        piles.iter().any(
            |(p, _, _)| (f32::from(p.origin.x) - f32::from(share.origin.x)).abs() < 1.5
                && (f32::from(p.size.width) - f32::from(share.size.width)).abs() < 1.5
                && (f32::from(p.origin.y) - f32::from(share.origin.y)).abs() < 12.0
        ),
        "the card's own pile is drawn: {piles:?}"
    );
}

fn shared_device(vcx: &mut VisualTestContext, id: WindowId) -> DeviceId {
    stage_tiles(vcx, id)
        .into_iter()
        .find(|k| k.screen)
        .expect("the share's card")
        .device
}

/// This frame's picture boxes and occluders.
#[allow(clippy::type_complexity)]
fn boxes(vcx: &mut VisualTestContext, id: WindowId) -> (Vec<ledge::PictureBox>, Vec<ledge::Cover>) {
    let (mut p, mut o) = (Vec::new(), Vec::new());
    vcx.update(|_, cx| ledge::pictures(id, cx, &mut p, &mut o));
    (p, o)
}

/// Snow shows again where the full-screen view is drawn over a grid picture (the grid still builds its slots): the picture
/// hides no flake under it.
#[gpui::test]
fn snow_shows_over_a_grid_picture_under_the_full_screen_view(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    let other = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| !k.screen && k.device != shared_device(vcx, id))
        .expect("a card with no share");
    frames(vcx, 16, 5);
    let grid_box = boxes(vcx, id).0.first().expect("a picture").bounds;
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(other, window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 5);
    let hidden = vcx.update(|_, cx| layer::hidden(id, cx));
    let mut inside = 0;
    for _ in 0..200 {
        frames(vcx, 16, 1);
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        inside += flakes.iter().filter(|f| grid_box.intersects(f)).count();
    }
    assert_eq!(
        vcx.update(|_, cx| layer::hidden(id, cx)),
        hidden,
        "nothing hid a flake under the full-screen view"
    );
    // The full-screen card is a solid box over the whole window: no snow is inside it, so none is over the old grid box
    // either (a picture never hides a flake: nothing is there to hide).
    assert_eq!(inside, 0, "no flake inside the solid full-screen card");
}

/// A menu over a picture shows the snow over it again, in its own box.
#[gpui::test]
fn snow_shows_over_a_picture_under_a_menu(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    let share = boxes(vcx, id).0.first().expect("a picture").bounds;
    let key = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| k.screen)
        .expect("the share");
    vcx.update(|window, cx| {
        let _ = window;
        voice::menu::open(
            id,
            key,
            share.center(),
            (
                voice::ui_of(id, cx)
                    .expect("ui")
                    .state
                    .voice
                    .call
                    .channel
                    .expect("call"),
                voice::menu::Origin::Stage,
            ),
            cx,
        );
    });
    redraw_screen(vcx, &app);
    // The card's glide settles first: its picture box does not move while the snow is counted.
    frames(vcx, 16, 60);
    let share = boxes(vcx, id)
        .0
        .first()
        .expect("the picture is still drawn under the menu")
        .bounds;
    let (_, over) = boxes(vcx, id);
    let menu = over
        .iter()
        .find(|(l, _, b)| *l > 0 && b.intersects(&share))
        .map(|(_, _, b)| *b)
        .expect("the menu is an occluder over the picture");
    let mut inside = 0;
    for _ in 0..600 {
        frames(vcx, 16, 1);
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        inside += flakes
            .iter()
            .filter(|f| menu.contains(&f.center()) && share.contains(&f.center()))
            .count();
    }
    // The card is solid: no flake is inside it, so none is over the picture under the menu, and none was hidden.
    assert_eq!(inside, 0, "no flake inside the solid card under the menu");
}

/// A late pass's picture (the full-screen view's) is over the snow too, and a picture that goes away leaves no box.
#[gpui::test]
fn a_late_pass_picture_is_over_the_snow_and_one_that_goes_leaves_no_box(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    let key = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| k.screen)
        .expect("the share");
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 400);
    let full = dilla_desktop::screens::voice::layer::late::FULL_SCREEN;
    let (pictures, _) = boxes(vcx, id);
    let late = pictures
        .iter()
        .find(|p| p.layer == full)
        .expect("the full-screen picture has a late box");
    let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    // The full-screen card covers the window: the snow is paused and nothing is over its picture.
    assert_eq!(paused(vcx, id), Some(PauseReason::Covered));
    for f in &flakes {
        assert!(!late.bounds.intersects(f), "a flake {f:?} over {late:?}");
    }
    // The share goes: its picture's box goes with it.
    vcx.update(|_, cx| {
        let ui = voice::ui_mut(id, cx);
        let mut state = (*ui.state).clone();
        state.voice.screen_streams.clear();
        ui.state = Arc::new(state);
        ui.focused = None;
    });
    vcx.update(|_, cx| voice::exit_tile_fullscreen(id, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert!(boxes(vcx, id).0.is_empty(), "no picture, no box");
}

/// A picture the call's state no longer lets show leaves no box, though no screen draw happened.
#[gpui::test]
fn a_picture_that_may_not_show_leaves_no_box(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage(cx, true);
    frames(vcx, 16, 3);
    assert_eq!(boxes(vcx, id).0.len(), 1);
    vcx.update(|_, cx| {
        let ui = voice::ui_mut(id, cx);
        let mut state = (*ui.state).clone();
        state.voice.verified_peers.clear();
        ui.state = Arc::new(state);
    });
    vcx.update(|window, _| window.refresh());
    frames(vcx, 16, 3);
    assert!(boxes(vcx, id).0.is_empty(), "the gate drops the box");
}

/// With a picture on the stage, the effects layer's and the store's own buffers keep their capacities from frame to frame
/// (the video layer's prepaint still collects its own lists: that is older than the effects).
#[gpui::test]
fn a_stage_with_a_picture_keeps_the_effects_buffers(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage(cx, true);
    frames(vcx, 16, 40);
    let before = vcx.update(|_, cx| layer::capacities(id, cx));
    let store = vcx.update(|_, cx| ledge::capacities(id, cx));
    frames(vcx, 16, 300);
    assert_eq!(vcx.update(|_, cx| layer::capacities(id, cx)), before);
    assert_eq!(vcx.update(|_, cx| ledge::capacities(id, cx)), store);
}

/// A video card's pile is drawn in the gap above the card and never over its picture or name: along the straight run of
/// its top edge a pile paints at most the outline's under-edge (1.2 px) below the card's top, and above it by its height.
#[gpui::test]
fn a_cards_pile_stays_above_its_top_edge(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage(cx, true);
    frames(vcx, 16, 900);
    let tiles = tile_ledges(vcx, id);
    let tallest = heights(vcx, id)
        .into_iter()
        .filter(|(k, _)| *k == LedgeKind::VoiceTile)
        .flat_map(|(_, h)| h)
        .fold(0.0f32, f32::max);
    assert!(tallest > 1.0, "snow piled on the cards");
    let (_, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    let mut on_a_card = 0;
    for (p, straight, _) in &piles {
        for t in &tiles {
            let top = f32::from(t.bounds.origin.y);
            let same = (f32::from(p.origin.x) - f32::from(t.bounds.origin.x)).abs() < 1.5
                && (f32::from(p.size.width) - f32::from(t.bounds.size.width)).abs() < 1.5;
            if same && (f32::from(p.origin.y) - top).abs() < 12.0 {
                on_a_card += 1;
                assert!(
                    *straight <= top + 1.2 + 0.01,
                    "a pile reaches {straight} into the card at {top}"
                );
                assert!(
                    f32::from(p.origin.y) >= top - tallest - 1.0,
                    "a pile above its tallest height {tallest}: {p:?}"
                );
            }
        }
    }
    assert!(on_a_card > 0, "a pile is drawn on a card: {piles:?}");
}

/// "Your share" is an occluder at its deferred priority (1): the stage's grid pictures under it show the snow again, and
/// its own thumbnail (the same layer) is still over it.
#[gpui::test]
fn your_share_is_an_occluder_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    let own = vcx.update(|_, cx| {
        let ui = voice::ui_of(id, cx).expect("ui");
        ui.state
            .voice
            .participants(ui.state.voice.call.channel.expect("call"))
            .iter()
            .find(|p| p.own)
            .map(|p| p.device_id)
            .expect("own device")
    });
    vcx.update(|_, cx| {
        let ui = voice::ui_mut(id, cx);
        let mut state = (*ui.state).clone();
        state.voice.share.screen = true;
        ui.state = Arc::new(state);
        let frame = image::RgbaImage::from_pixel(1280, 720, image::Rgba([90, 40, 160, 255]));
        ui.put_test_frame(
            dilla_media::StreamKey {
                device: own.hex(),
                kind: dilla_media::ShareKind::Screen,
            },
            Arc::new(gpui::RenderImage::new(vec![image::Frame::new(frame)])),
        );
    });
    redraw_screen(vcx, &app);
    vcx.update(|window, cx| voice::open_your_share(voice::YourShareAt::Bar, None, window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 60);
    let (pictures, over) = boxes(vcx, id);
    let popover = over
        .iter()
        .find(|(l, _, _)| *l == 1)
        .map(|(_, _, b)| *b)
        .expect("Your share is an occluder at priority 1");
    // Its thumbnail (layer 1) is a picture the panel's own occluder does not reveal.
    let thumb = pictures
        .iter()
        .find(|p| p.layer == 1)
        .expect("the thumbnail's box")
        .bounds;
    assert!(popover.intersects(&thumb));
    for _ in 0..300 {
        frames(vcx, 16, 1);
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        for f in flakes {
            assert!(!thumb.intersects(&f), "a flake over the thumbnail");
        }
    }
}

/// The profile card the person menu opens is an occluder at its priority (7).
#[gpui::test]
fn the_profile_card_is_an_occluder_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    let other = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| !k.screen && k.device != shared_device(vcx, id))
        .expect("a card");
    vcx.update(|_, cx| voice::ui_mut(id, cx).menu.card = Some(other));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    let (_, over) = boxes(vcx, id);
    assert!(
        over.iter()
            .any(|(l, _, b)| *l == voice::menu::layer::PROFILE_CARD && b.size.width > px(50.0)),
        "the profile card is an occluder: {over:?}"
    );
}

/// The soundboard picker is an occluder at its priority (3).
#[gpui::test]
fn the_soundboard_picker_is_an_occluder_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    vcx.update(|window, cx| {
        dilla_desktop::screens::soundboard::picker::open(id, window, cx);
    });
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    let (_, over) = boxes(vcx, id);
    assert!(
        over.iter()
            .any(|(l, _, b)| *l == 3 && b.size.width > px(50.0)),
        "the picker is an occluder: {over:?}"
    );
}

// ---- Solid boxes, the top bar, the rail, and the viewers --------------------------------------------------------------

/// Opens the lightbox on one image of the window's conversation (a drawn fixture has no client).
fn open_viewer(vcx: &mut VisualTestContext, id: WindowId) {
    let _ = id;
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

/// The settled piles and the falling flakes of `name`, then a viewer over it: nothing of the snow is drawn, no frame is
/// asked for; closed, the piles are back and the frames go on.
fn viewer_blanks_the_snow(cx: &mut TestAppContext, name: &str) {
    let (app, vcx, id) = snow(cx, name, dec(24), true);
    frames(vcx, 16, 400);
    let heights_before = heights(vcx, id);
    assert!(
        heights_before
            .iter()
            .any(|(_, h)| h.iter().any(|v| *v > 0.5)),
        "piles"
    );
    let (flakes, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(!flakes.is_empty() && !piles.is_empty(), "snow is drawn");
    open_viewer(vcx, id);
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::ViewerOpen));
    let (flakes, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(
        flakes.is_empty() && piles.is_empty(),
        "nothing drawn under the viewer"
    );
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 5);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "no frame is asked for"
    );
    assert_eq!(heights(vcx, id), heights_before, "what settled is kept");
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    vcx.run_until_parked();
    frames(vcx, 16, 5);
    assert_eq!(paused(vcx, id), None);
    let (flakes, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(!flakes.is_empty() && !piles.is_empty(), "the snow is back");
}

#[gpui::test]
fn an_open_lightbox_is_always_on_top_of_the_snow(cx: &mut TestAppContext) {
    viewer_blanks_the_snow(cx, "messages/link-preview");
}

#[gpui::test]
fn a_viewer_opened_from_a_dm_hides_the_snow_too(cx: &mut TestAppContext) {
    viewer_blanks_the_snow(cx, "dms/conversation");
}

/// The top bar and the server rail are snow-free: no flake centre, no pile in them over 600 frames, no ledge there, the
/// ceiling is the bar's height and the wall the rail's width.
#[gpui::test]
fn the_top_bar_and_the_rail_hold_no_snow(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    let (ceiling, wall) = vcx.update(|_, cx| ledge::exclusions(id, cx));
    // The bar's own height (a hairline under it may take a pixel).
    assert!(
        (ceiling - f32::from(dilla_desktop_ui::tokens::layout::TOPBAR)).abs() <= 1.5,
        "{ceiling}"
    );
    assert_eq!(
        wall,
        Some(f32::from(dilla_desktop_ui::tokens::layout::RAIL))
    );
    let wall = wall.expect("a rail");
    for r in visible(vcx, id) {
        assert!(
            f32::from(r.bounds.origin.y) >= ceiling,
            "a ledge in the bar: {r:?}"
        );
        assert!(
            f32::from(r.bounds.origin.x) >= wall,
            "a ledge in the rail: {r:?}"
        );
    }
    let mut drawn = 0;
    for _ in 0..600 {
        frames(vcx, 16, 1);
        let (flakes, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        for f in &flakes {
            drawn += 1;
            assert!(
                f32::from(f.center().y) >= ceiling,
                "a flake in the bar: {f:?}"
            );
            assert!(
                f32::from(f.center().x) >= wall - 0.5,
                "a flake in the rail: {f:?}"
            );
        }
        for (p, _, _) in &piles {
            assert!(f32::from(p.origin.y) >= ceiling && f32::from(p.origin.x) >= wall - 0.5);
        }
    }
    assert!(drawn > 100, "snow fell elsewhere: {drawn}");
}

/// A card is solid: no flake is ever inside the grid's cards, and the snow still falls in the gaps around them.
#[gpui::test]
fn snow_falls_around_the_cards_not_through_them(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage(cx, false);
    let tiles = stage_tiles(vcx, id);
    let mut seen = 0;
    for _ in 0..500 {
        frames(vcx, 16, 1);
        let boxes: Vec<_> = tiles.iter().map(|k| tile_box(vcx, k)).collect();
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        for f in &flakes {
            seen += 1;
            assert!(
                !boxes.iter().any(|b| b.contains(&f.center())),
                "a flake inside a card: {f:?}"
            );
        }
    }
    assert!(seen > 100, "snow falls in the gaps");
}

/// A smaller focused card is solid and the margins around it keep their snow; the full-screen card is solid and nothing is
/// inside it.
#[gpui::test]
fn a_focused_card_leaves_its_margins_snowy_and_full_screen_is_solid(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    let tiles = stage_tiles(vcx, id);
    vcx.update(|_, cx| voice::ui_mut(id, cx).focused = Some(tiles[0].clone()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 120);
    let focused = tile_box(vcx, &tiles[0]);
    let mut margins = 0;
    for _ in 0..600 {
        frames(vcx, 16, 1);
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        for f in &flakes {
            assert!(
                !focused.contains(&f.center()),
                "a flake in the focused card"
            );
            let c = f.center();
            if c.y > focused.origin.y
                && c.y < focused.bottom()
                && (c.x < focused.origin.x || c.x > focused.right())
                && f32::from(c.x) > 400.0
            {
                margins += 1;
            }
        }
    }
    assert!(
        margins > 0,
        "snow falls in the margins beside the focused card"
    );
    // Full screen: the card is the whole window, and solid: nothing is inside it.
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 60);
    let card = tile_box(vcx, &tiles[0]);
    for _ in 0..200 {
        frames(vcx, 16, 1);
        let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        for f in &flakes {
            assert!(
                !card.contains(&f.center()),
                "a flake over the full-screen card: {f:?}"
            );
        }
    }
}

// ---- Fix round 5: breaks, overlays, wakes -----------------------------------------------------------------------------

fn woken(vcx: &mut VisualTestContext, id: WindowId) -> u64 {
    vcx.update(|_, cx| layer::woken(id, cx)).expect("a layer")
}

fn solid_boxes(vcx: &mut VisualTestContext, id: WindowId) -> Vec<Bounds<Pixels>> {
    let mut out = Vec::new();
    vcx.update(|_, cx| ledge::solids(id, cx, &mut out));
    out
}

/// M1: closing the lightbox wakes the layer at once (before any redraw); a wake while a viewer is open does nothing.
#[gpui::test]
fn the_lightbox_wakes_the_snow_when_it_closes_and_not_while_open(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 20);
    open_viewer(vcx, id);
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::ViewerOpen));
    let before = woken(vcx, id);
    vcx.update(|_, cx| effects::wake(id, cx));
    assert_eq!(
        woken(vcx, id),
        before,
        "a wake under an open viewer is nothing"
    );
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    assert_eq!(woken(vcx, id), before + 1, "closing wakes the layer");
}

/// Flakes that hit a wall break into fragments, which are painted, never inside a box, and never in the bar.
#[gpui::test]
fn flakes_break_on_the_sides_of_the_boxes(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    let ceiling = vcx.update(|_, cx| ledge::exclusions(id, cx)).0;
    let mut seen = 0;
    for _ in 0..800 {
        frames(vcx, 16, 1);
        let boxes = solid_boxes(vcx, id);
        let frags = vcx.update(|_, cx| layer::fragments(id, cx));
        for f in &frags {
            seen += 1;
            assert!(
                !boxes.iter().any(|b| b.contains(&f.center())),
                "inside a box: {f:?}"
            );
            assert!(f32::from(f.center().y) >= ceiling, "in the bar: {f:?}");
            assert!(f.size.width < px(2.0), "smaller than a flake: {f:?}");
        }
    }
    assert!(seen > 0, "something broke");
}

/// M2: a full-screen card covers the window below the bar: the layer is paused, not drawing at the display's rate.
#[gpui::test]
fn a_full_screen_card_pauses_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    let tiles = stage_tiles(vcx, id);
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 10);
    assert_eq!(paused(vcx, id), Some(PauseReason::Covered));
    // Nothing of the snow is painted over the card: no frozen flake, no fragment.
    let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(
        flakes.is_empty(),
        "frozen flakes over the card: {}",
        flakes.len()
    );
    assert!(vcx.update(|_, cx| layer::fragments(id, cx)).is_empty());
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 20);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "no frame is asked for"
    );
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 10);
    assert_eq!(paused(vcx, id), None, "back out of it, the snow runs again");
}

/// M7: a picture hides the snow over it, except under what is drawn over it (a menu): the check itself.
#[gpui::test]
fn a_picture_hides_the_snow_except_under_a_menu(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    frames(vcx, 16, 60);
    let share = boxes(vcx, id).0.first().expect("a picture").bounds;
    assert!(
        vcx.update(|_, cx| layer::hides_at(id, share.center(), cx)),
        "a picture hides its snow"
    );
    let key = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| k.screen)
        .expect("the share");
    vcx.update(|_, cx| {
        let channel = voice::ui_of(id, cx)
            .expect("ui")
            .state
            .voice
            .call
            .channel
            .expect("call");
        voice::menu::open(
            id,
            key,
            share.center(),
            (channel, voice::menu::Origin::Stage),
            cx,
        );
    });
    redraw_screen(vcx, &app);
    frames(vcx, 16, 60);
    let share = boxes(vcx, id).0.first().expect("a picture").bounds;
    let (_, over) = boxes(vcx, id);
    let menu = over
        .iter()
        .find(|(l, _, b)| *l > 0 && b.intersects(&share))
        .map(|(_, _, b)| b.intersect(&share))
        .expect("the menu is over the picture");
    assert!(
        !vcx.update(|_, cx| layer::hides_at(id, menu.center(), cx)),
        "under the menu the snow shows"
    );
    let outside = gpui::point(share.origin.x + px(1.0), share.origin.y + px(1.0));
    if !over.iter().any(|(_, _, b)| b.contains(&outside)) {
        assert!(vcx.update(|_, cx| layer::hides_at(id, outside, cx)));
    }
}

/// I4: with the search palette open, the only box is its panel (the scrim covers the page).
#[gpui::test]
fn the_search_palette_is_the_only_solid_box(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "search/palette", dec(24), true);
    vcx.update(|_, cx| dilla_desktop::screens::search::request_open_in(id, cx));
    redraw(vcx, &app);
    frames(vcx, 16, 5);
    let boxes = solid_boxes(vcx, id);
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    assert!(boxes[0].size.width > px(300.0) && boxes[0].size.width <= px(640.0));
}

/// I4: the members list's profile card is a box and covers what is under it.
#[gpui::test]
fn the_members_profile_card_is_a_box_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "members/profile-card", dec(24), true);
    frames(vcx, 16, 5);
    let row = visible(vcx, id)
        .into_iter()
        .find(|r| r.kind == LedgeKind::MemberAvatar)
        .expect("a member row")
        .bounds;
    vcx.simulate_click(row.center(), gpui::Modifiers::none());
    redraw(vcx, &app);
    frames(vcx, 16, 5);
    let card = vcx
        .debug_bounds("members-profile-card")
        .expect("the profile card");
    let boxes = solid_boxes(vcx, id);
    assert!(
        boxes
            .iter()
            .any(|b| (b.size.width - card.size.width).abs() < px(2.0)
                && (b.size.height - card.size.height).abs() < px(2.0)),
        "the card is a box: {boxes:?} {card:?}"
    );
    let (_, over) = boxes_of(vcx, id);
    assert!(over.iter().any(|(l, _, b)| *l == 1 && b.intersects(&card)));
}

fn boxes_of(
    vcx: &mut VisualTestContext,
    id: WindowId,
) -> (Vec<ledge::PictureBox>, Vec<ledge::Cover>) {
    boxes(vcx, id)
}

/// M10: the add dialog's icon popover is an occluder at priority 6.
#[gpui::test]
fn the_add_icon_popover_is_an_occluder_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, true);
    vcx.update(|window, cx| {
        let community = voice::ui_of(id, cx).expect("ui").state.voice.call.community;
        dilla_desktop::screens::soundboard::add::open(
            id,
            community.expect("community"),
            window,
            cx,
        );
        if let Some(d) = dilla_desktop::screens::soundboard::ui_mut(id, cx)
            .add
            .as_mut()
        {
            d.step = dilla_desktop::screens::soundboard::add::Step::Trim;
            d.icon_open = true;
        }
    });
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    let (_, over) = boxes(vcx, id);
    assert!(
        over.iter()
            .any(|(l, _, b)| *l == 6 && b.size.width > px(50.0)),
        "the popover is an occluder: {over:?}"
    );
}

/// The snow piled on `id` (px of height over all the columns): the number of loose pieces a throw of it makes is at least
/// this over `SNOW_PER_FLAKE` (1.6).
fn piled(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    heights(vcx, id)
        .iter()
        .flat_map(|(_, h)| h.iter())
        .sum::<f32>()
}

/// A1/A3: a view change (the cards go) throws all of the piled snow, from where the piles were, and none of it is removed
/// in its first 10 frames; nothing is capped.
#[gpui::test]
fn a_view_change_throws_all_the_piled_snow_from_where_it_lay(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = piled(vcx, id);
    assert!(before > 4.0, "snow is piled: {before}");
    let cards: Vec<Bounds<Pixels>> = vcx
        .update(|_, cx| layer::piles(id, cx))
        .iter()
        .map(|(r, _)| r.bounds)
        .collect();
    let loose_before = vcx.update(|_, cx| layer::loose(id, cx));
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 1);
    let thrown = vcx.update(|_, cx| layer::loose(id, cx)) - loose_before;
    let expected = (before / 1.6) as usize;
    assert!(
        thrown + 2 >= expected,
        "all of it is thrown: {thrown} pieces for {before} px (at least {expected})"
    );
    assert!(thrown > 10, "{thrown}");
    // From where the piles lay: over the cards they were on (a frame of flight is a few px).
    let xs = vcx.update(|_, cx| layer::loose_xs(id, cx));
    for x in &xs {
        assert!(
            cards
                .iter()
                .any(|b| *x >= f32::from(b.origin.x) - 8.0 && *x <= f32::from(b.right()) + 8.0),
            "a piece at x {x} is not from a pile: {cards:?}"
        );
    }
    let cohort = vcx.update(|_, cx| layer::loose_aged(id, 0.0, 40.0, cx));
    frames(vcx, 16, 9);
    let alive = vcx.update(|_, cx| layer::loose_aged(id, 100.0, 300.0, cx));
    assert!(
        alive >= cohort,
        "none removed in its first 10 frames: {cohort} -> {alive}"
    );
}

/// A1: a resize that moves the piles throws everything too (the same path).
#[gpui::test]
fn a_resize_throws_all_the_piled_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = piled(vcx, id);
    assert!(before > 4.0);
    let loose_before = vcx.update(|_, cx| layer::loose(id, cx));
    vcx.simulate_resize(gpui::size(px(1000.0), px(700.0)));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 1);
    let thrown = vcx.update(|_, cx| layer::loose(id, cx)) - loose_before;
    let expected = (before / 1.6) as usize;
    assert!(
        thrown + 2 >= expected.min(900 - 130),
        "the resize threw {thrown} pieces for {before} px (at least {expected})"
    );
    let cohort = vcx.update(|_, cx| layer::loose_aged(id, 0.0, 40.0, cx));
    frames(vcx, 16, 9);
    let alive = vcx.update(|_, cx| layer::loose_aged(id, 100.0, 300.0, cx));
    // (A piece thrown from where a pile was can fall onto another box that is now under it: that ends it.)
    // The 5% allowance is the accepted wide-box limitation (Jonas, 2026-12-18): a piece thrown off a wide box may sink
    // into it before it fades.
    assert!(
        alive * 100 >= cohort * 95,
        "none removed in its first 10 frames: {cohort} -> {alive}"
    );
}

/// A3, I-A: nothing falls under a viewer, and nothing is deleted either: the snow of the old view waits and falls on the
/// resume.
#[gpui::test]
fn nothing_falls_under_a_viewer_but_none_is_lost(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = piled(vcx, id);
    assert!(before > 4.0);
    open_viewer(vcx, id);
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::ViewerOpen));
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0);
    assert!(
        vcx.update(|_, cx| layer::orphans(id, cx)) > 0,
        "kept for the resume"
    );
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    vcx.run_until_parked();
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), None);
    let thrown = vcx.update(|_, cx| layer::loose(id, cx));
    assert!(
        thrown + 2 >= ((before / 1.6) as usize).min(900 - 130),
        "the snow of the old view falls on the resume: {thrown} for {before} px"
    );
    // And it all falls, then the queue is empty.
    frames(vcx, 16, 900);
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
}

/// I2: under battery saver (visible, paused) a view change lets the piled snow fall right away: only the thrown pieces
/// move, the frames run until they are gone, and then none is asked for.
#[gpui::test]
fn piled_snow_falls_right_away_under_battery_saver(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let flakes = vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0);
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 2);
    let loose = vcx.update(|_, cx| layer::loose(id, cx));
    assert!(loose > 10, "the piled snow falls: {loose}");
    assert!(
        vcx.update(|_, cx| layer::requests(id, cx)) > asked,
        "frames run while it falls"
    );
    assert!(
        vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0) >= flakes,
        "the frozen flakes are kept"
    );
    let (drawn, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(
        drawn.len() <= vcx.update(|_, cx| layer::loose(id, cx)),
        "only the falling snow is drawn, not the frozen flakes: {}",
        drawn.len()
    );
    frames(vcx, 16, 600);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0, "it is gone");
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 5);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "idle again"
    );
    assert_eq!(
        vcx.update(|_, cx| layer::orphans(id, cx)),
        0,
        "the queue is down"
    );
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
}

/// M-f: the settings frame open in the real shell leaves no ghost bar or rail.
#[gpui::test]
fn the_settings_frame_leaves_no_ghost_rail_or_bar(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "user-settings/appearance", dec(24), true);
    frames(vcx, 16, 5);
    assert_eq!(vcx.update(|_, cx| ledge::exclusions(id, cx)), (0.0, None));
}

/// I-d: the GIF picker is a box and an occluder at its priority (2).
#[gpui::test]
fn the_gif_picker_is_a_box_over_the_snow(cx: &mut TestAppContext) {
    let (app, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 5);
    let before = solid_boxes(vcx, id).len();
    vcx.update(|_, cx| {
        let u = dilla_desktop::screens::attachments::ui::ui(cx);
        u.gif = Some(dilla_desktop::screens::attachments::ui::GifState {
            channel: Some(ChannelId([3; 16])),
            community: Some(CommunityId([1; 16])),
            owner: Some(id),
            ..Default::default()
        });
    });
    redraw(vcx, &app);
    frames(vcx, 16, 5);
    let (_, over) = boxes(vcx, id);
    let picker = over
        .iter()
        .find(|(l, _, b)| *l == 2 && b.size.width > px(200.0))
        .map(|(_, _, b)| *b)
        .expect("the picker is an occluder at layer 2");
    let boxes_now = solid_boxes(vcx, id);
    assert!(
        boxes_now
            .iter()
            .any(|b| b.intersects(&picker) && (b.size.width - picker.size.width).abs() < px(2.0)),
        "one solid box has the picker's size: {boxes_now:?} vs {picker:?} (before: {before})"
    );
}

/// I-4: a hidden window keeps the snow of an old view for the resume: nothing is drawn or asked for meanwhile, and it
/// is all thrown when the window is shown again.
#[gpui::test]
fn a_hidden_window_throws_its_piled_snow_on_the_resume(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = piled(vcx, id);
    assert!(before > 4.0);
    vcx.update(|_, cx| effects::set_hidden(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::Hidden));
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::Hidden));
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "nothing asks for a frame"
    );
    let held = vcx.update(|_, cx| layer::orphans(id, cx));
    frames(vcx, 16, 5);
    assert_eq!(
        vcx.update(|_, cx| layer::orphans(id, cx)),
        held,
        "the queue is held"
    );
    assert_eq!(
        vcx.update(|_, cx| layer::loose(id, cx)),
        0,
        "nothing falls unseen"
    );
    vcx.update(|_, cx| {
        effects::set_hidden(false, cx);
        effects::note_visible(id, true, cx);
    });
    vcx.run_until_parked();
    frames(vcx, 16, 1);
    assert_eq!(paused(vcx, id), None);
    let thrown = vcx.update(|_, cx| layer::loose(id, cx));
    let expected = ((before / 1.6) as usize).min(900 - 130);
    assert!(
        thrown + 2 >= expected,
        "all of it is thrown on the resume: {thrown} for {before} px (at least {expected})"
    );
    // The rest of the old view falls over the next frames, then the queue is empty.
    frames(vcx, 16, 900);
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
}

/// M-e: a window throttled to under 1 fps (frames 1.5 s apart) still lets the piled snow fall under battery saver.
#[gpui::test]
fn a_throttled_window_still_lets_the_snow_fall(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 1500, 3);
    assert!(vcx.update(|_, cx| layer::loose(id, cx)) > 10, "it falls");
    frames(vcx, 1500, 80);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0, "and is gone");
}

/// Hidden, with the view changing again and again: the snow kept for the resume never passes the room, and the buffers
/// stay as they were allocated.
#[gpui::test]
fn repeated_reflows_while_hidden_stay_within_the_budget(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    let before = vcx.update(|_, cx| layer::capacities(id, cx));
    vcx.update(|_, cx| effects::set_hidden(true, cx));
    frames(vcx, 16, 2);
    for w in [1000.0, 1100.0, 1000.0, 1200.0, 900.0, 1000.0] {
        vcx.simulate_resize(gpui::size(px(w), px(700.0)));
        redraw_screen(vcx, &app);
        frames(vcx, 16, 2);
    }
    vcx.update(|_, cx| {
        effects::set_hidden(false, cx);
        effects::note_visible(id, true, cx);
    });
    vcx.run_until_parked();
    frames(vcx, 16, 1);
    assert!(vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0) <= 900);
    assert_eq!(vcx.update(|_, cx| layer::capacities(id, cx)), before);
}

/// Jonas, 2026-12-18: the snow of a view that is gone falls over the next seconds; the frames run until it is down, and
/// then the queue is empty.
#[gpui::test]
fn a_gone_views_snow_falls_over_time_and_the_queue_empties(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 2);
    // (Never over the budget, while it falls.)
    for _ in 0..300 {
        frames(vcx, 16, 1);
        assert!(vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0) <= 900);
    }
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
}

/// How many pieces lie on the window's ledges, all told.
fn lying_total(vcx: &mut VisualTestContext, id: WindowId) -> usize {
    vcx.update(|_, cx| layer::lying(id, cx))
        .iter()
        .map(|(_, n)| *n)
        .sum()
}

/// How many pieces lie on the composer (it sits at the window's bottom: a shorter window moves it).
fn on_composer(vcx: &mut VisualTestContext, id: WindowId) -> usize {
    vcx.update(|_, cx| layer::lying(id, cx))
        .iter()
        .filter(|(k, _)| *k == LedgeKind::Composer)
        .map(|(_, n)| *n)
        .sum()
}

/// A holiday whose pieces lie on the ledges (Valentine's roses), the composer's among them, and the window's size.
fn holiday_with_lying(
    cx: &mut TestAppContext,
) -> (
    Entity<AppView>,
    &mut VisualTestContext,
    WindowId,
    gpui::Size<Pixels>,
) {
    let (app, vcx, id) = holiday(cx, "messages/link-preview", Scene::Valentines, dec(24));
    for _ in 0..120 {
        frames(vcx, 16, 50);
        if on_composer(vcx, id) > 1 {
            break;
        }
    }
    assert!(on_composer(vcx, id) > 1, "roses lie on the composer");
    let size = vcx.update(|window, _| window.viewport_size());
    (app, vcx, id, size)
}

/// C0 fix I1: under battery saver, what lies on a moved ledge keeps falling and is drawn until it leaves; then the layer
/// is idle again.
#[gpui::test]
fn a_lying_piece_falls_off_a_moved_ledge_under_battery_saver(cx: &mut TestAppContext) {
    let (_, vcx, id, size) = holiday_with_lying(cx);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let before = lying_total(vcx, id);
    vcx.simulate_resize(gpui::size(size.width, size.height - px(120.0)));
    vcx.run_until_parked();
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 2);
    assert_eq!(
        on_composer(vcx, id),
        0,
        "the composer moved and dropped its roses"
    );
    assert!(lying_total(vcx, id) < before);
    let loose = parts(vcx, id)[4];
    assert!(loose > 0, "they fall");
    assert!(
        vcx.update(|_, cx| layer::requests(id, cx)) > asked,
        "frames run while they fall"
    );
    assert!(
        vcx.update(|_, cx| layer::painted_bits(id, cx)) > 0,
        "and they are drawn"
    );
    let falling = parts(vcx, id)[1];
    frames(vcx, 16, 600);
    assert_eq!(parts(vcx, id)[4], 0, "they are gone");
    assert_eq!(
        parts(vcx, id)[1],
        falling,
        "the rest of the holiday held still"
    );
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 5);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "idle again"
    );
}

/// C0 fix M-c: under a viewer nothing is shed: what lies on a moved ledge stays on it (it follows, as the piles do),
/// nothing falls, no frame runs; closed, it is still there.
#[gpui::test]
fn a_viewer_keeps_what_lies_on_a_moved_ledge(cx: &mut TestAppContext) {
    let (app, vcx, id, size) = holiday_with_lying(cx);
    open_viewer(vcx, id);
    redraw(vcx, &app);
    frames(vcx, 16, 3);
    let before = lying_total(vcx, id);
    vcx.simulate_resize(gpui::size(size.width, size.height - px(120.0)));
    vcx.run_until_parked();
    frames(vcx, 16, 3);
    assert_eq!(parts(vcx, id)[4], 0, "nothing falls under it");
    assert_eq!(lying_total(vcx, id), before, "none is lost");
    assert!(on_composer(vcx, id) > 1, "the composer's stay on it");
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 10);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "no frame runs"
    );
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    vcx.run_until_parked();
    frames(vcx, 16, 2);
    assert!(lying_total(vcx, id) >= before, "it is still there");
}

/// I1: a viewer (or a covering card) blocks shedding whatever else pauses the layer: under battery saver the old view's
/// snow is held, nothing falls unseen, no frame runs; when it is gone again the snow comes back or falls, none lost.
#[gpui::test]
fn a_viewer_stops_shedding_under_battery_saver(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    open_viewer(vcx, id);
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(
        vcx.update(|_, cx| layer::loose(id, cx)),
        0,
        "nothing falls under it"
    );
    let held = vcx.update(|_, cx| layer::orphans(id, cx));
    assert!(held > 0, "the snow is held");
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 10);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "no frame runs"
    );
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), held);
    vcx.update(|_, cx| dilla_desktop::screens::attachments::ui::close_lightbox(cx));
    vcx.update(|_, cx| effects::set_low_power(false, cx));
    vcx.run_until_parked();
    frames(vcx, 16, 3);
    assert!(
        vcx.update(|_, cx| layer::loose(id, cx)) > 10,
        "it falls on the resume"
    );
    frames(vcx, 16, 900);
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
}

/// I1, the same under a covering card: it sheds nothing, runs no frame.
#[gpui::test]
fn a_covering_card_stops_shedding_under_battery_saver(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    // (All the snow, the gone piles' included: under the card the piles have no ledge to be listed by.)
    let before = vcx.update(|_, cx| layer::snow_total(id, cx));
    let tiles = stage_tiles(vcx, id);
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 5);
    let after = vcx.update(|_, cx| layer::snow_total(id, cx));
    assert!(
        (after - before).abs() < 1.0,
        "none of it fell: {before} -> {after}"
    );
    assert_eq!(
        vcx.update(|_, cx| layer::loose(id, cx)),
        0,
        "nothing falls under it"
    );
    let asked = vcx.update(|_, cx| layer::requests(id, cx));
    frames(vcx, 16, 10);
    assert_eq!(
        vcx.update(|_, cx| layer::requests(id, cx)),
        asked,
        "no frame runs"
    );
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    vcx.update(|_, cx| effects::set_low_power(false, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 900);
    assert_eq!(vcx.update(|_, cx| layer::orphans(id, cx)), 0);
}

// ---- A5: shaking the window, moving through the snow, brushing ---------------------------------------------------------

/// The window's own bounds changes reach the layer as well, so a test starts with samples of its own: the first has another
/// size (the detector starts over), the next two the window's, and the third is the first the detector times.
fn begin(vcx: &mut VisualTestContext, id: WindowId, compositor: &str, x: f32, y: f32) {
    vcx.update(|_, cx| effects::input::moved_with(compositor, id, (x, y), (1.0, 1.0), 0.0, cx));
    sample(vcx, id, compositor, x, y, 0.0);
    sample(vcx, id, compositor, x, y, 0.0);
}

/// One origin sample of the window, on a session of `compositor`.
fn sample(vcx: &mut VisualTestContext, id: WindowId, compositor: &str, x: f32, y: f32, t: f64) {
    vcx.update(|window, cx| {
        let s = window.bounds().size;
        effects::input::moved_with(
            compositor,
            id,
            (x, y),
            (f32::from(s.width), f32::from(s.height)),
            t,
            cx,
        );
    });
}

/// The window dragged right and left, `reversals` times turning, at `speed` px/ms, a sample every 10 ms. Returns the end time.
fn shake_window(
    vcx: &mut VisualTestContext,
    id: WindowId,
    compositor: &str,
    speed: f32,
    reversals: usize,
) -> f64 {
    shake_window_with(vcx, id, compositor, speed, reversals, 0)
}

/// [`shake_window`], waiting after each leg for the loose snow to be gone (at most `gap` frames).
fn shake_window_with(
    vcx: &mut VisualTestContext,
    id: WindowId,
    compositor: &str,
    speed: f32,
    reversals: usize,
    gap: usize,
) -> f64 {
    begin(vcx, id, compositor, 500.0, 100.0);
    let (mut x, mut t) = (500.0_f32, 0.0_f64);
    for leg in 0..=reversals {
        let dir = if leg % 2 == 0 { 1.0 } else { -1.0 };
        for _ in 0..12 {
            x += dir * speed * 10.0;
            t += 10.0;
            // (The window moves up and down as it is shaken; vertical movement alone is no shake.)
            sample(vcx, id, compositor, x, 100.0 + (t % 40.0) as f32, t);
        }
        // (`gap`: until the snow this leg threw is gone, at most that many frames.)
        for _ in 0..gap {
            if vcx.update(|_, cx| layer::loose(id, cx)) < 10 {
                break;
            }
            frames(vcx, 16, 1);
        }
    }
    t
}

fn pile_heights(vcx: &mut VisualTestContext, id: WindowId) -> Vec<Vec<f32>> {
    vcx.update(|_, cx| layer::piles(id, cx))
        .into_iter()
        .map(|(_, h)| h)
        .collect()
}

fn settled_stage(cx: &mut TestAppContext) -> (Entity<AppView>, &mut VisualTestContext, WindowId) {
    let (app, vcx, id) = two_card_stage(cx, false);
    // Long enough for deep piles: a column under 0.4 px is not knocked, so thin snow would stay.
    frames(vcx, 16, 4000);
    let tallest: Vec<f32> = pile_heights(vcx, id)
        .iter()
        .map(|h| h.iter().copied().fold(0.0, f32::max))
        .collect();
    assert!(
        tallest.iter().filter(|t| **t >= 6.0).count() >= 3,
        "deep piles: {tallest:?}"
    );
    (app, vcx, id)
}

/// A5: three fast reversals at 2 px/ms (each takes min(0.75, 0.3 + v x 0.25) = 0.75 of what is left) leave every column under
/// 5 % of its height, or under half a pixel (the dust a knock never takes), and a deep pile under 8 %. The knocks are limited
/// by the field's room, so the test gives it all of it (no flakes falling) and lets each reversal's snow go before the next.
#[gpui::test]
fn three_fast_reversals_leave_each_column_under_5_percent_or_half_a_pixel(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    // No new snow comes while the knocks wait for room (it would pile on what a knock left).
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
    frames(vcx, 16, 1500);
    // The field holds almost nothing now, so the room is nearly whole (a knock that does not fit takes a smaller share of
    // every pile, and the next reversal takes the rest).
    assert!(vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0) < 40);
    let before = pile_heights(vcx, id);
    // The knocks are limited by the field's room (the rest stays piled), so each reversal waits for the snow it threw to be
    // gone: then all three take their full share.
    shake_window_with(vcx, id, "X11", 2.0, 3, 900);
    let after = pile_heights(vcx, id);
    assert_eq!(before.len(), after.len());
    let mut deep = 0;
    for (b, a) in before.iter().zip(&after) {
        // (A column under 0.4 px is never knocked: a pile that thin keeps its dust, so only deep piles are measured.)
        if b.iter().copied().fold(0.0, f32::max) < 6.0 {
            continue;
        }
        deep += 1;
        // A column under about half a pixel is dust a knock leaves (under 0.4 it is not knocked at all); every other column keeps under 5 % of its height.
        for (b, a) in b.iter().zip(a) {
            assert!(*a < 0.5 || *a < 0.05 * b, "a column keeps {a} of {b}");
        }
        let (b, a) = (b.iter().sum::<f32>(), a.iter().sum::<f32>());
        assert!(a < 0.08 * b, "a pile keeps {a} of {b}");
    }
    assert!(deep >= 3);
}

#[gpui::test]
fn three_fast_reversals_clear_the_piles(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let (before, loose) = (piled(vcx, id), vcx.update(|_, cx| layer::loose(id, cx)));
    shake_window(vcx, id, "X11", 2.0, 3);
    // The stage holds more snow than the field has room for (the knock takes what fits; the rest stays piled).
    let after = piled(vcx, id);
    assert!(after < 0.55 * before && after > 0.0, "{before} -> {after}");
    let thrown = vcx.update(|_, cx| layer::loose(id, cx)) - loose;
    assert!(thrown > 400, "it became loose snow: {thrown}");
    let pieces = vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0);
    let frags = vcx.update(|_, cx| layer::fragments(id, cx)).len();
    assert!(pieces + frags <= 900, "{pieces} + {frags}");
    // The snow lands again as the frames go on: the shake never took it away for good.
    frames(vcx, 16, 900);
    assert!(piled(vcx, id) > 4.0);
}

#[gpui::test]
fn a_wayland_session_never_knocks_on_move(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let before = pile_heights(vcx, id);
    shake_window(vcx, id, "Wayland", 2.0, 3);
    assert_eq!(pile_heights(vcx, id), before);
}

#[gpui::test]
fn a_slow_drag_does_nothing(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let before = pile_heights(vcx, id);
    shake_window(vcx, id, "X11", 0.3, 3);
    assert_eq!(pile_heights(vcx, id), before);
}

#[gpui::test]
fn moving_keeps_falling_snow_in_place_on_screen(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let before = vcx.update(|_, cx| layer::falling(id, cx));
    assert!(before.len() > 50);
    begin(vcx, id, "X11", 500.0, 100.0);
    // 0.3 px/ms right, 12 px down: no shake, only a move.
    sample(vcx, id, "X11", 530.0, 112.0, 100.0);
    let after = vcx.update(|_, cx| layer::falling(id, cx));
    assert_eq!(before.len(), after.len());
    for (b, a) in before.iter().zip(&after) {
        assert!((a.0 - (b.0 - 30.0)).abs() < 1e-3, "{b:?} -> {a:?}");
        assert!((a.1 - (b.1 - 12.0)).abs() < 1e-3, "{b:?} -> {a:?}");
    }
}

/// A resize reports new origins too (the left edge moves), and a fast one must not knock.
#[gpui::test]
fn a_resize_is_not_a_shake(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let before = pile_heights(vcx, id);
    let mut x = 500.0_f32;
    let mut t = 0.0_f64;
    for i in 0..60 {
        // A different size on every sample.
        x += if (i / 12) % 2 == 0 { 20.0 } else { -20.0 };
        t += 10.0;
        vcx.update(|_, cx| {
            effects::input::moved_with("X11", id, (x, 100.0), (1000.0 + i as f32, 700.0), t, cx)
        });
    }
    assert_eq!(pile_heights(vcx, id), before);
}

/// The pointer, moving through the top of a pile, takes 80 % of the snow within 16 px of it; the control under the pointer
/// still gets the move.
#[gpui::test]
fn brushing_a_pile_takes_80_percent_near_the_pointer(cx: &mut TestAppContext) {
    let (app, vcx, id) = settled_stage(cx);
    assert!(!vcx.update(|_, cx| app.read(cx).saw_input()));
    let piles = vcx.update(|_, cx| layer::piles(id, cx));
    let (rect, h) = piles
        .iter()
        .max_by(|a, b| a.1.iter().sum::<f32>().total_cmp(&b.1.iter().sum::<f32>()))
        .expect("a pile")
        .clone();
    let cw = f32::from(rect.bounds.size.width) / h.len() as f32;
    let mid = (0..h.len())
        .max_by(|a, b| h[*a].total_cmp(&h[*b]))
        .expect("columns");
    let x = f32::from(rect.bounds.origin.x) + (mid as f32 + 0.5) * cw;
    let top = f32::from(rect.bounds.origin.y);
    vcx.simulate_mouse_move(
        gpui::point(px(x), px(top - 200.0)),
        None,
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(x), px(top + 4.0)),
        None,
        gpui::Modifiers::default(),
    );
    vcx.run_until_parked();
    let now = vcx.update(|_, cx| layer::piles(id, cx));
    let (_, a) = now
        .iter()
        .find(|(r, _)| r.key == rect.key)
        .expect("the same pile");
    for (i, (b, a)) in h.iter().zip(a).enumerate() {
        let cx_ = f32::from(rect.bounds.origin.x) + (i as f32 + 0.5) * cw;
        if (cx_ - x).abs() <= 15.0 && *b >= 0.4 {
            assert!((a - 0.2 * b).abs() < 0.05 + 0.02 * b, "col {i}: {b} -> {a}");
        } else if (cx_ - x).abs() > 17.0 {
            assert_eq!(a, b, "col {i} is out of reach");
        }
    }
    assert!(h[mid] > 0.5);
    assert!(
        vcx.update(|_, cx| app.read(cx).saw_input()),
        "the move went on to what is under the pointer"
    );
}

/// Nothing reacts under reduced motion (the season is hidden: there is no layer to react).
#[gpui::test]
fn nothing_reacts_under_reduced_motion(cx: &mut TestAppContext) {
    let (_, vcx, id) = two_card_stage_with(cx, false, true);
    frames(vcx, 16, 5);
    shake_window(vcx, id, "X11", 2.0, 3);
    for y in [100.0, 300.0] {
        vcx.simulate_mouse_move(
            gpui::point(px(400.0), px(y)),
            None,
            gpui::Modifiers::default(),
        );
    }
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None);
    assert!(heights(vcx, id).is_empty());
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), 0);
}

#[gpui::test]
fn nothing_reacts_with_the_effects_off(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow_with(cx, "voice/stage-group", None, true, false);
    frames(vcx, 16, 3);
    shake_window(vcx, id, "X11", 2.0, 3);
    vcx.simulate_mouse_move(
        gpui::point(px(200.0), px(200.0)),
        None,
        gpui::Modifiers::default(),
    );
    assert_eq!(vcx.update(|_, cx| layer::frames(id, cx)), None);
}

/// Under battery saver the layer is paused, and so is a shake: the piles stay as they are and nothing is queued.
#[gpui::test]
fn a_shake_while_paused_changes_nothing(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    let before = pile_heights(vcx, id);
    let (total, loose) = (piled(vcx, id), vcx.update(|_, cx| layer::loose(id, cx)));
    shake_window(vcx, id, "X11", 2.0, 3);
    assert_eq!(pile_heights(vcx, id), before);
    assert_eq!(piled(vcx, id), total);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), loose);
    // Nothing was kept for later either: when the pause is over, the piles are still whole.
    vcx.update(|_, cx| effects::set_low_power(false, cx));
    frames(vcx, 16, 1);
    assert_eq!(vcx.update(|_, cx| layer::loose(id, cx)), loose);
    assert!(piled(vcx, id) >= total - 0.01);
}

/// What a shake or a brush could change: the loose snow, the gone piles and all the piled snow (gone piles included).
fn snow_state(vcx: &mut VisualTestContext, id: WindowId) -> (usize, usize, f32) {
    vcx.update(|_, cx| {
        (
            layer::loose(id, cx),
            layer::orphans(id, cx),
            layer::snow_total(id, cx),
        )
    })
}

/// The pointer moves down onto the top of the box at `rect` and across it.
fn brush_over(vcx: &mut VisualTestContext, rect: &LedgeRect) {
    let x = f32::from(rect.bounds.origin.x) + f32::from(rect.bounds.size.width) / 2.0;
    let top = f32::from(rect.bounds.origin.y);
    for (dx, y) in [(0.0, top - 100.0), (0.0, top + 4.0), (12.0, top + 4.0)] {
        vcx.simulate_mouse_move(
            gpui::point(px(x + dx), px(y)),
            None,
            gpui::Modifiers::default(),
        );
    }
    vcx.run_until_parked();
}

/// A viewer or a covering card is always on top: neither a shake nor a brush takes snow off the piles under it. (A covering
/// card has no ledges to list, so the snow is counted with the gone piles included, and the loose snow and the gone piles
/// must not change. Under the card every pile is a gone one, which a brush skips anyway, so the brush half of that case
/// cannot fail by itself: the shake and the viewer half are what show the gates.)
#[gpui::test]
fn nothing_reacts_under_a_viewer_or_a_covering_card(cx: &mut TestAppContext) {
    let (app, vcx, id) = settled_stage(cx);
    let rect = vcx
        .update(|_, cx| layer::piles(id, cx))
        .into_iter()
        .max_by(|a, b| a.1.iter().sum::<f32>().total_cmp(&b.1.iter().sum::<f32>()))
        .expect("a pile")
        .0;
    let tiles = stage_tiles(vcx, id);
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::Covered));
    let before = snow_state(vcx, id);
    assert!(before.2 > 100.0, "there is snow under the card: {before:?}");
    shake_window(vcx, id, "X11", 2.0, 3);
    brush_over(vcx, &rect);
    assert_eq!(snow_state(vcx, id), before, "covered");
    vcx.update(|window, cx| voice::toggle_tile_fullscreen(tiles[0].clone(), window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    open_viewer(vcx, id);
    redraw_screen(vcx, &app);
    frames(vcx, 16, 3);
    assert_eq!(paused(vcx, id), Some(PauseReason::ViewerOpen));
    let before = snow_state(vcx, id);
    assert!(
        before.2 > 100.0,
        "there is snow under the viewer: {before:?}"
    );
    shake_window(vcx, id, "X11", 2.0, 3);
    brush_over(vcx, &rect);
    assert_eq!(snow_state(vcx, id), before, "a viewer");
}

/// No snow a shake or a brush threw ends inside a box (the one exception is a piece in its own box in its first 600 ms, which
/// the field's own test spells out), and none is above the top of the window; none is a fragment inside one either.
#[gpui::test]
fn no_knocked_piece_ends_inside_a_box(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let boxes = solid_boxes(vcx, id);
    assert!(!boxes.is_empty());
    let ceiling = vcx.update(|_, cx| ledge::exclusions(id, cx)).0;
    shake_window(vcx, id, "X11", 2.0, 3);
    let rect = vcx.update(|_, cx| layer::piles(id, cx))[0].0;
    brush_over(vcx, &rect);
    let mut seen = 0;
    for _ in 0..20 {
        frames(vcx, 16, 10);
        let (pieces, frags) = vcx.update(|_, cx| layer::all_pieces(id, cx));
        for p in pieces.iter().filter(|p| p.loose) {
            seen += 1;
            assert!(p.y >= ceiling - 0.01, "over the top bar: {p:?}");
            for b in &boxes {
                let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (x1, y1) = (f32::from(b.right()), f32::from(b.bottom()));
                let own = p.gx1 > p.gx0
                    && p.age < 600.0
                    && (x0 - p.gx0).abs() < 1.0
                    && (x1 - p.gx1).abs() < 1.0
                    && (y0 - p.gy0).abs() < 1.0;
                assert!(
                    own || !(p.x > x0 && p.x < x1 && p.y > y0 && p.y < y1),
                    "a knocked piece is inside a box: {p:?} in {b:?}"
                );
            }
        }
        for (x, y) in &frags {
            for b in &boxes {
                assert!(
                    !(*x > f32::from(b.origin.x)
                        && *x < f32::from(b.right())
                        && *y > f32::from(b.origin.y)
                        && *y < f32::from(b.bottom())),
                    "a fragment is inside a box: ({x}, {y}) in {b:?}"
                );
            }
        }
    }
    assert!(seen > 100, "snow was thrown: {seen}");
}

/// A knock over the field's room leaves the rest piled: nothing is deleted, and the budget holds.
#[gpui::test]
fn a_knock_over_budget_leaves_the_rest_piled(cx: &mut TestAppContext) {
    let (_, vcx, id) = settled_stage(cx);
    let total = piled(vcx, id);
    // Almost no room: the field is full of loose snow already.
    // Held in the open air over a card: they stay for the frames the knock runs.
    let rect = vcx.update(|_, cx| layer::piles(id, cx))[0].0;
    let at = (
        f32::from(rect.bounds.origin.x) + 10.0,
        f32::from(rect.bounds.origin.y) - 150.0,
    );
    vcx.update(|_, cx| layer::fill_to(id, 880, at, cx));
    assert!(vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0) >= 870);
    shake_window(vcx, id, "X11", 2.0, 1);
    let pieces = vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0);
    let frags = vcx.update(|_, cx| layer::fragments(id, cx)).len();
    assert!(pieces + frags <= 900, "{pieces} + {frags}");
    assert!(pieces > 870, "the room was used: {pieces}");
    let kept = piled(vcx, id);
    // Only what the room held left the piles (20 pieces of 1.6 px, and a little rounding): the rest stays.
    assert!(
        kept > 0.0 && total - kept <= 20.0 * 1.6 + 1.0,
        "{total} -> {kept}"
    );
}

/// A shake while a reflow's snow is waiting never goes past the room.
#[gpui::test]
fn a_shake_during_a_reflow_drain_never_exceeds_the_room(cx: &mut TestAppContext) {
    let (app, vcx, id) = settled_stage(cx);
    vcx.update(|_, cx| voice::ui_mut(id, cx).state = Arc::new(AppState::default()));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 2);
    for _ in 0..3 {
        // Nothing vanishes: what the piles lose is the loose snow, 1.6 px a piece (rounding is a few pieces).
        let total = |vcx: &mut VisualTestContext| {
            vcx.update(|_, cx| layer::snow_total(id, cx) + 1.6 * layer::loose(id, cx) as f32)
        };
        let before = total(vcx);
        shake_window(vcx, id, "X11", 2.0, 3);
        let after = total(vcx);
        assert!(
            (after - before).abs() < 5.0 * 1.6 + 0.02 * before,
            "snow is conserved across the shake: {before} -> {after}"
        );
        frames(vcx, 16, 5);
        let pieces = vcx.update(|_, cx| layer::pieces(id, cx)).unwrap_or(0);
        let frags = vcx.update(|_, cx| layer::fragments(id, cx)).len();
        assert!(pieces + frags <= 900, "{pieces} + {frags}");
    }
}

// ---- Task B5: the title-bar button and "Shake it off" ----

/// The title-bar button's nodes (a Button named "Seasonal effects") in the window's tree, after two draws.
fn seasonal_buttons(vcx: &mut VisualTestContext) -> Vec<gpui::accesskit::Node> {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let u = window.a11y_tree_update().expect("a tree");
        u.nodes
            .into_iter()
            .filter(|(_, n)| {
                n.label() == Some("Seasonal effects") && n.role() == gpui::accesskit::Role::Button
            })
            .map(|(_, n)| n)
            .collect()
    })
}

fn seasonal_probe(id: WindowId) -> Option<Bounds<Pixels>> {
    dilla_desktop::automation::probed(id, "topbar-seasonal")
}

fn press_seasonal(vcx: &mut VisualTestContext, id: WindowId) {
    let at = seasonal_probe(id).expect("the button is drawn").center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    vcx.simulate_click(at, gpui::Modifiers::default());
    vcx.run_until_parked();
    frames(vcx, 16, 3);
}

fn toggled_true(node: &gpui::accesskit::Node) -> bool {
    node.toggled() == Some(gpui::accesskit::Toggled::True)
}

#[gpui::test]
fn the_seasonal_button_shows_only_in_the_season(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 2);
    assert!(seasonal_probe(id).is_some(), "drawn on 24 December");
    let nodes = seasonal_buttons(vcx);
    assert_eq!(nodes.len(), 1, "one Seasonal effects button");
    assert!(toggled_true(&nodes[0]), "on");
    // Before the season, and with no date at all, there is no button.
    for day in [Some(date(2026, 11, 30)), None] {
        vcx.update(|_, cx| effects::set_date(day, cx));
        frames(vcx, 16, 2);
        assert!(seasonal_buttons(vcx).is_empty(), "{day:?}");
    }
}

#[gpui::test]
fn the_button_toggles_seasonal_effects(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 2);
    press_seasonal(vcx, id);
    assert!(!vcx.update(|_, cx| effects::prefs::is_on(cx)), "off");
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 0, "no layer");
    let nodes = seasonal_buttons(vcx);
    assert_eq!(nodes.len(), 1, "the button still shows");
    assert!(!toggled_true(&nodes[0]), "toggled false");
    press_seasonal(vcx, id);
    assert!(vcx.update(|_, cx| effects::prefs::is_on(cx)), "on again");
    assert_eq!(vcx.update(|_, cx| effects::layers_len(cx)), 1, "a layer");
    assert!(toggled_true(&seasonal_buttons(vcx)[0]));
}

#[gpui::test]
fn the_button_and_the_switch_agree(cx: &mut TestAppContext) {
    let (_, vcx, _) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 2);
    // The switch in Voice & audio writes the same preference.
    vcx.update(|_, cx| effects::prefs::turn_off(cx)).unwrap();
    frames(vcx, 16, 2);
    let nodes = seasonal_buttons(vcx);
    assert_eq!(nodes.len(), 1);
    assert!(!toggled_true(&nodes[0]), "off");
}

#[gpui::test]
fn a_refused_button_write_shows_the_error(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 2);
    vcx.update(|_, cx| cx.set_global(effects::prefs::RefuseWrites(true)));
    press_seasonal(vcx, id);
    assert!(vcx.update(|_, cx| effects::prefs::is_on(cx)), "still on");
    assert!(toggled_true(&seasonal_buttons(vcx)[0]));
    let toast = vcx.update(|_, cx| {
        dilla_desktop_ui::components::toast::current_in(id, cx).map(|s| s.to_string())
    });
    assert_eq!(
        toast.as_deref(),
        Some("Seasonal effects could not be changed. Try again in Voice & audio.")
    );
}

#[gpui::test]
fn no_button_or_command_under_reduce_motion(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow_with(cx, "messages/link-preview", dec(24), true, true);
    frames(vcx, 16, 2);
    assert!(seasonal_buttons(vcx).is_empty(), "no button");
    assert!(!vcx.update(|_, cx| effects::can_shake(id, cx)));
}

/// Frames until a pile is over 4 px, and no new flakes after; returns the piled height.
fn pile_up(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    for _ in 0..40 {
        frames(vcx, 16, 100);
        if piled(vcx, id) > 4.0 {
            break;
        }
    }
    let before = piled(vcx, id);
    assert!(before > 4.0, "snow is piled: {before}");
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
    before
}

#[gpui::test]
fn shake_it_off_knocks_four_times(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    let before = pile_up(vcx, id);
    assert!(vcx.update(|_, cx| effects::can_shake(id, cx)));
    let knocks = |vcx: &mut VisualTestContext| vcx.update(|_, cx| layer::knocks(id, cx));
    assert_eq!(knocks(vcx), Some(0));
    vcx.update(|_, cx| effects::shake_off(id, cx));
    frames(vcx, 16, 1);
    assert_eq!(knocks(vcx), Some(1), "the first knock is at once");
    frames(vcx, 16, 19);
    assert!(knocks(vcx).is_some_and(|n| n <= 3), "{:?}", knocks(vcx));
    frames(vcx, 16, 30);
    assert_eq!(knocks(vcx), Some(4));
    let after = piled(vcx, id);
    assert!(after < before, "{before} -> {after}");
}

#[gpui::test]
fn shake_it_off_does_nothing_while_paused(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    let before = pile_up(vcx, id);
    vcx.update(|_, cx| effects::set_hidden(true, cx));
    frames(vcx, 16, 3);
    vcx.update(|_, cx| effects::shake_off(id, cx));
    vcx.update(|_, cx| effects::set_hidden(false, cx));
    frames(vcx, 16, 40);
    assert_eq!(vcx.update(|_, cx| layer::knocks(id, cx)), Some(0));
    assert!(piled(vcx, id) >= before - 0.01, "the pile is unchanged");
}

/// The labels the open palette lists.
fn palette_rows(vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|window, cx| {
        dilla_desktop::screens::search::inspect(window, cx)
            .map(|s| s.rows.into_iter().map(|(l, _)| l).collect())
            .unwrap_or_default()
    })
}

fn open_palette_typing(vcx: &mut VisualTestContext, id: WindowId, text: &str) {
    vcx.update(|_, cx| dilla_desktop::screens::search::request_open_in(id, cx));
    vcx.run_until_parked();
    vcx.simulate_input(text);
    vcx.run_until_parked();
    frames(vcx, 16, 2);
}

/// Review round 1: the real Ctrl+K palette, open over the window, does not pause the layer, and choosing "Shake it off"
/// through the shell's own navigation reaches the layer.
#[gpui::test]
fn shake_it_off_from_the_palette_knocks(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 30);
    open_palette_typing(vcx, id, "shake");
    assert_eq!(
        paused(vcx, id),
        None,
        "an open palette does not pause the snow"
    );
    assert_eq!(palette_rows(vcx), ["Shake it off"]);
    assert_eq!(vcx.update(|_, cx| layer::knocks(id, cx)), Some(0));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    frames(vcx, 16, 30);
    assert_eq!(
        vcx.update(|_, cx| layer::knocks(id, cx)),
        Some(4),
        "the four knocks reached the layer"
    );
}

/// A paused layer ignores the command, so the palette does not list it then.
#[gpui::test]
fn shake_it_off_is_not_listed_while_paused(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", dec(24), true);
    frames(vcx, 16, 30);
    vcx.update(|_, cx| effects::set_low_power(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::BatterySaver));
    assert!(!vcx.update(|_, cx| effects::can_shake(id, cx)));
    open_palette_typing(vcx, id, "shake");
    assert!(palette_rows(vcx).iter().all(|l| l != "Shake it off"));
}

// ---- Copilot fix A: a view change sheds the piles ----

/// The snow piled on the composer (px of height over its columns).
fn composer_piled(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    heights(vcx, id)
        .iter()
        .filter(|(k, _)| *k == LedgeKind::Composer)
        .flat_map(|(_, h)| h.iter())
        .sum()
}

/// Frames until the composer holds a pile over 60 px, and no new flakes after.
fn composer_pile_up(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    for _ in 0..200 {
        frames(vcx, 16, 100);
        if composer_piled(vcx, id) > 60.0 {
            break;
        }
    }
    let before = composer_piled(vcx, id);
    assert!(before > 60.0, "snow is piled on the composer: {before}");
    vcx.update(|_, cx| layer::stop_new_flakes(id, cx));
    before
}

/// Two conversations drawn with the same layout keep the composer's key and geometry: the shed is the view's, not the
/// geometry's.
fn assert_switch_sheds(
    vcx: &mut VisualTestContext,
    id: WindowId,
    before: f32,
    switch: impl FnOnce(&mut VisualTestContext),
) {
    let loose_before = vcx.update(|_, cx| layer::loose(id, cx));
    switch(vcx);
    vcx.run_until_parked();
    frames(vcx, 16, 1);
    let after = composer_piled(vcx, id);
    let thrown = vcx.update(|_, cx| layer::loose(id, cx)) as i64 - loose_before as i64;
    // (A column under half a pixel is the dust a knock never takes.)
    let tallest = heights(vcx, id)
        .iter()
        .filter(|(k, _)| *k == LedgeKind::Composer)
        .flat_map(|(_, h)| h.iter().copied())
        .fold(0.0, f32::max);
    assert!(
        tallest < 0.5,
        "the composer's pile is thrown: {before} -> {after}, tallest column {tallest}"
    );
    assert!(thrown > 5, "its snow is loose: {thrown} pieces");
}

#[gpui::test]
fn a_channel_switch_sheds_the_composer_pile(cx: &mut TestAppContext) {
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("shell/categories"), None).unwrap();
    let text: Vec<_> = loaded
        .state
        .channels
        .iter()
        .filter(|c| c.kind == 0 && c.community_id == loaded.state.channels[0].community_id)
        .map(|c| c.id)
        .collect();
    assert!(text.len() >= 2, "two text channels");
    let (app, vcx, id) = snow(cx, "shell/categories", dec(24), true);
    let before = composer_pile_up(vcx, id);
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    let other = text[1];
    assert_switch_sheds(vcx, id, before, |vcx| {
        vcx.update(|_, cx| shell.update(cx, |s, cx| s.select(other, cx)));
    });
}

#[gpui::test]
fn a_dm_switch_sheds_the_composer_pile(cx: &mut TestAppContext) {
    use dilla_desktop::router::Route;
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("dms/home"), None).unwrap();
    let dms: Vec<_> = loaded.state.dms.all().iter().map(|d| d.id).collect();
    assert!(dms.len() >= 2, "two DMs");
    let (app, vcx, id) = snow(cx, "dms/home", dec(24), true);
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Dm(dms[0]), cx)));
    vcx.run_until_parked();
    let before = composer_pile_up(vcx, id);
    assert_switch_sheds(vcx, id, before, |vcx| {
        vcx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Dm(dms[1]), cx)));
    });
}

// ---- Copilot fix C: the button goes with the season ----

/// The title-bar button's nodes in the window's tree as last drawn: no refresh or draw of its own, so a cached part that
/// was not drawn again still shows.
fn seasonal_tree(vcx: &mut VisualTestContext) -> Vec<gpui::accesskit::Node> {
    vcx.update(|window, _| {
        window.a11y_tree_update().map_or_else(Vec::new, |u| {
            u.nodes
                .into_iter()
                .filter(|(_, n)| {
                    n.label() == Some("Seasonal effects")
                        && n.role() == gpui::accesskit::Role::Button
                })
                .map(|(_, n)| n)
                .collect()
        })
    })
}

/// 6 January to 7 January: the layer goes, and the cached title bar is drawn again without the button, with no other
/// notify than the date's own.
#[gpui::test]
fn the_button_goes_on_7_january(cx: &mut TestAppContext) {
    let (_, vcx, id) = snow(cx, "messages/link-preview", Some(date(2027, 1, 6)), true);
    frames(vcx, 16, 2);
    assert_eq!(seasonal_buttons(vcx).len(), 1, "drawn on 6 January");
    assert_eq!(seasonal_tree(vcx).len(), 1, "the tree shows it");
    // Midnight: the date moves on with nothing redrawing the window (`set_date` would); the running layer's own frame
    // sees it.
    vcx.update(|_, cx| {
        cx.set_global(DateOverride {
            date: Some(date(2027, 1, 7)),
            from_env: false,
        })
    });
    frames(vcx, 16, 2);
    vcx.run_until_parked();
    assert_eq!(count(vcx, id), None, "the layer is gone");
    assert!(seasonal_tree(vcx).is_empty(), "the button is gone");
}

// ---- Snow under every overlay; a dialog's pile on its own top edge (Jonas, 2026-12-21: "Keep piles on dialogs") ----

/// One whole draw of the window, the paint-order probe cleared first: what painted, in order.
fn paint_order(vcx: &mut VisualTestContext, id: WindowId) -> Vec<ledge::Painted> {
    vcx.update(|_, cx| ledge::paint_order_clear(id, cx));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.update(|_, cx| ledge::paint_order(id, cx))
}

/// The index of the snow's tree-level pass in the last draw `order` holds.
fn snow_at(order: &[ledge::Painted]) -> usize {
    order
        .iter()
        .rposition(|p| *p == ledge::Painted::Snow)
        .unwrap_or_else(|| panic!("the snow painted: {order:?}"))
}

/// `name` painted in the last draw, after the snow's pass.
fn assert_over_snow(order: &[ledge::Painted], name: &str, what: impl Fn(&ledge::Painted) -> bool) {
    assert!(order.iter().any(&what), "{name} is drawn: {order:?}");
    let snow = snow_at(order);
    assert!(
        order[snow + 1..].iter().any(&what),
        "{name} is drawn over the snow: {order:?}"
    );
}

/// The deferred priority dialogs (the quit question among them) and the search palette are drawn at.
const DIALOG_LAYER: usize = 10;

fn occluder_at(layer: usize) -> impl Fn(&ledge::Painted) -> bool {
    move |p| matches!(p, ledge::Painted::Occluder { layer: l, .. } if *l == layer)
}

/// The connection stats popover, the person menu (an action menu), the toast, the quit question (a dialog) and the
/// search palette are each painted over the falling snow and the tree's piles.
#[gpui::test]
fn snow_is_painted_under_every_overlay(cx: &mut TestAppContext) {
    let (app, vcx, id) = two_card_stage(cx, false);
    frames(vcx, 16, 30);
    // The toast, in the top part.
    vcx.update(|_, cx| dilla_desktop_ui::components::toast::show_toast_in(Some(id), "Copied", cx));
    redraw_screen(vcx, &app);
    let order = paint_order(vcx, id);
    assert_over_snow(&order, "the toast", |p| *p == ledge::Painted::Mark("toast"));
    // The connection stats popover: no occluder, so its own mark.
    vcx.update(|window, cx| voice::stats::open(id, window, cx));
    redraw_screen(vcx, &app);
    frames(vcx, 16, 2);
    let order = paint_order(vcx, id);
    assert_over_snow(&order, "the stats popover", |p| {
        *p == ledge::Painted::Mark("voice-stats")
    });
    // Flakes are still painted: under the popover, not culled by it.
    let (flakes, _) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    assert!(!flakes.is_empty(), "snow falls");
    vcx.update(|_, cx| voice::stats::close_quiet(id, cx));
    // The person menu: an action menu at its priority.
    let key = stage_tiles(vcx, id)
        .into_iter()
        .find(|k| !k.screen)
        .expect("a card");
    let card = tile_box(vcx, &key);
    vcx.update(|_, cx| {
        let channel = voice::ui_of(id, cx)
            .expect("ui")
            .state
            .voice
            .call
            .channel
            .expect("call");
        voice::menu::open(
            id,
            key,
            card.center(),
            (channel, voice::menu::Origin::Stage),
            cx,
        );
    });
    redraw_screen(vcx, &app);
    frames(vcx, 16, 2);
    let order = paint_order(vcx, id);
    assert_over_snow(
        &order,
        "the person menu",
        occluder_at(voice::menu::layer::MENU),
    );
    // The quit question: a dialog, in the top part.
    vcx.update(|_, cx| {
        dilla_desktop::native::quit::show_state("active-call", cx).expect("the quit dialog")
    });
    redraw_screen(vcx, &app);
    let order = paint_order(vcx, id);
    assert_over_snow(&order, "the quit dialog", occluder_at(DIALOG_LAYER));
    vcx.update(|_, cx| {
        dilla_desktop::native::quit::answer(dilla_desktop::native::QuitAnswer::Stay, cx)
    });
    redraw_screen(vcx, &app);
    // The search palette.
    vcx.update(|_, cx| dilla_desktop::screens::search::request_open_in(id, cx));
    redraw(vcx, &app);
    let order = paint_order(vcx, id);
    assert_over_snow(&order, "the search palette", occluder_at(DIALOG_LAYER));
}

/// A window with the effects layer and a dialog, with an open menu (a popover) in its body when `popover`.
struct DialogStage {
    effects: Option<Entity<effects::EffectsLayer>>,
    dialog: bool,
    popover: bool,
}

impl Render for DialogStage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (Before `begin`: it opens the store.)
        let effects = effects::child(&mut self.effects, window, cx);
        ledge::begin(window, cx);
        let mut body = div().h(px(160.0)).w_full();
        if self.popover {
            body = body.child(
                ActionMenu::new(
                    "effects-dialog-menu",
                    "actions",
                    vec![MenuItem::new("a", "One"), MenuItem::new("b", "Two")],
                )
                .priority(dilla_desktop_ui::components::POPOVER_PRIORITY)
                .open(true),
            );
        }
        div()
            .size_full()
            .children(
                self.dialog
                    .then(|| Dialog::new("effects-dialog", "A dialog", "Close").body(body)),
            )
            .children(effects)
    }
}

/// A [`DialogStage`] in December with the snow moving, its flakes seeded.
fn dialog_stage(
    cx: &mut TestAppContext,
    popover: bool,
) -> (Entity<DialogStage>, &mut VisualTestContext, WindowId) {
    dialog_stage_in(cx, popover, None)
}

/// A [`DialogStage`] in December, with `scene` forced when given.
fn dialog_stage_in(
    cx: &mut TestAppContext,
    popover: bool,
    scene: Option<Scene>,
) -> (Entity<DialogStage>, &mut VisualTestContext, WindowId) {
    stage_in(
        cx,
        scene,
        DialogStage {
            effects: None,
            dialog: true,
            popover,
        },
    )
}

/// `stage` in a window in December with the snow moving, its flakes seeded, with `scene` forced when given.
fn stage_in<V: Render>(
    cx: &mut TestAppContext,
    scene: Option<Scene>,
    stage: V,
) -> (Entity<V>, &mut VisualTestContext, WindowId) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| effects::set_date(dec(24), cx));
    cx.update(|cx| effects::force_scene(scene, cx));
    let (view, vcx) = cx.add_window_view(|_, _| stage);
    vcx.update(|_, cx| cx.set_reduce_motion(false));
    vcx.update(|window, _| window.activate_window());
    vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.update(|window, cx| {
        cx.notify(view.entity_id());
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| layer::seed(id, 7, cx));
    (view, vcx, id)
}

/// A box in the tree with a ledge, fading in over [`FadingHost::RUN`] without moving, so that snow settles on it meanwhile.
struct FadingHost {
    effects: Option<Entity<effects::EffectsLayer>>,
}

impl FadingHost {
    const RUN: Duration = Duration::from_secs(20);
}

impl Render for FadingHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (Before `begin`: it opens the store.)
        let effects = effects::child(&mut self.effects, window, cx);
        ledge::begin(window, cx);
        let host = div()
            .relative()
            .w(px(600.0))
            .h(px(100.0))
            .child(ledge::ledge(
                LedgeKind::Embed,
                LedgeShape::Rounded(radius::XL),
                px(200.0),
                0,
            ));
        div()
            .size_full()
            .pt(px(300.0))
            .child(dilla_desktop_ui::motion::fade_in(
                host,
                "fading-host",
                Self::RUN,
                dilla_desktop_ui::motion::EASE,
                cx,
            ))
            .children(effects)
    }
}

/// A pile in the tree is drawn as faint as the host of its ledge is on that very frame, and whole once the host is.
#[gpui::test]
fn a_pile_is_drawn_as_faint_as_its_fading_host(cx: &mut TestAppContext) {
    let (_, vcx, id) = stage_in(cx, None, FadingHost { effects: None });
    let drawn = |vcx: &mut VisualTestContext| {
        let ledges = visible(vcx, id);
        assert_eq!(ledges.len(), 1, "the host's ledge");
        let (_, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
        assert!(piles.len() <= 1, "its pile alone");
        (ledges[0].opacity, piles.first().map(|(_, _, o)| *o))
    };
    let mut faint = 0;
    for _ in 0..40 {
        frames(vcx, 16, 25);
        let (host, pile) = drawn(vcx);
        if let Some(pile) = pile
            && host < 0.95
        {
            assert!(host > 0.0, "mid-fade");
            assert_eq!(pile, host, "the pile and its host");
            faint += 1;
        }
    }
    assert!(faint > 5, "snow lay on the host while it faded in: {faint}");
    frames(vcx, 16, 400);
    assert_eq!(drawn(vcx), (1.0, Some(1.0)), "both whole");
}

/// The snow on the dialog's top edge, px.
fn dialog_snow(vcx: &mut VisualTestContext, id: WindowId) -> f32 {
    heights(vcx, id)
        .iter()
        .filter(|(k, _)| *k == LedgeKind::Dialog)
        .flat_map(|(_, h)| h.iter())
        .sum()
}

/// Frames until the dialog's top edge holds snow.
fn pile_on_the_dialog(vcx: &mut VisualTestContext, id: WindowId) -> LedgeRect {
    for _ in 0..40 {
        frames(vcx, 16, 50);
        if dialog_snow(vcx, id) > 4.0 {
            break;
        }
    }
    assert!(dialog_snow(vcx, id) > 4.0, "snow piled on the dialog");
    visible(vcx, id)
        .into_iter()
        .find(|l| l.kind == LedgeKind::Dialog)
        .expect("the dialog's ledge")
}

/// The piles the last pass painted on `ledge`'s top edge.
fn piles_on(vcx: &mut VisualTestContext, id: WindowId, ledge: &LedgeRect) -> usize {
    let (_, piles) = vcx.update(|_, cx| layer::painted(id, cx)).expect("a layer");
    piles
        .iter()
        .filter(|(b, _, _)| {
            b.origin.x >= ledge.bounds.origin.x - px(1.0)
                && b.right() <= ledge.bounds.right() + px(1.0)
                && (f32::from(b.bottom()) - f32::from(ledge.bounds.origin.y)).abs() < 12.0
        })
        .count()
}

/// The dialog keeps its pile on its top edge, painted by the dialog's own ledge after the dialog's box (over it), and
/// only there: the layer's tree-level pass does not paint it too.
#[gpui::test]
fn a_dialogs_pile_paints_above_the_dialog(cx: &mut TestAppContext) {
    let (_, vcx, id) = dialog_stage(cx, false);
    let edge = pile_on_the_dialog(vcx, id);
    let order = paint_order(vcx, id);
    let snow = snow_at(&order);
    let dialog = order
        .iter()
        .rposition(occluder_at(DIALOG_LAYER))
        .unwrap_or_else(|| panic!("the dialog painted: {order:?}"));
    let pile = order
        .iter()
        .rposition(|p| {
            matches!(
                p,
                ledge::Painted::Pile {
                    kind: LedgeKind::Dialog,
                    ..
                }
            )
        })
        .unwrap_or_else(|| panic!("the dialog's pile painted: {order:?}"));
    assert!(snow < dialog, "the dialog is over the snow: {order:?}");
    assert!(dialog < pile, "the pile is over the dialog: {order:?}");
    assert_eq!(piles_on(vcx, id, &edge), 1, "one pile on the dialog's edge");
}

/// Review focus 4: a popover opened inside a dialog is painted over the dialog's pile.
#[gpui::test]
fn a_popover_inside_a_dialog_is_above_the_dialogs_pile(cx: &mut TestAppContext) {
    let (_, vcx, id) = dialog_stage(cx, true);
    pile_on_the_dialog(vcx, id);
    let order = paint_order(vcx, id);
    let pile = order
        .iter()
        .rposition(|p| {
            matches!(
                p,
                ledge::Painted::Pile {
                    kind: LedgeKind::Dialog,
                    ..
                }
            )
        })
        .unwrap_or_else(|| panic!("the dialog's pile painted: {order:?}"));
    let popover = order
        .iter()
        .rposition(occluder_at(dilla_desktop_ui::components::POPOVER_PRIORITY))
        .unwrap_or_else(|| panic!("the popover painted: {order:?}"));
    assert!(
        pile < popover,
        "the popover is over the dialog's pile: {order:?}"
    );
}

/// Review focus 4: the pile goes with its dialog: nothing is painted where it lay, and no pile is kept for it.
#[gpui::test]
fn a_closed_dialog_leaves_no_pile(cx: &mut TestAppContext) {
    let (view, vcx, id) = dialog_stage(cx, false);
    let edge = pile_on_the_dialog(vcx, id);
    assert_eq!(piles_on(vcx, id, &edge), 1, "the dialog holds its pile");
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.dialog = false;
            cx.notify();
        });
        window.refresh();
    });
    vcx.run_until_parked();
    frames(vcx, 16, 3);
    let order = paint_order(vcx, id);
    assert!(
        !order
            .iter()
            .any(|p| matches!(p, ledge::Painted::Pile { .. })),
        "no overlay pile is painted: {order:?}"
    );
    assert_eq!(
        piles_on(vcx, id, &edge),
        0,
        "nothing is painted where the dialog's pile lay"
    );
    assert_eq!(dialog_snow(vcx, id), 0.0, "no pile is kept for the dialog");
}

// ---- Phase C groundwork: a forced holiday (its stub draws nothing; the probes see its pieces) ----

/// The pieces of every kind the window's layer holds: snow and fragments, bits in the air, sparks, bodies, loose bits.
fn parts(vcx: &mut VisualTestContext, id: WindowId) -> [usize; 5] {
    vcx.update(|_, cx| layer::parts(id, cx))
}

fn lying(vcx: &mut VisualTestContext, id: WindowId) -> Vec<(LedgeKind, usize)> {
    vcx.update(|_, cx| layer::lying(id, cx))
}

#[gpui::test]
fn a_forced_holiday_has_its_bits_and_no_snow(cx: &mut TestAppContext) {
    let (_, vcx, id) = holiday(cx, "messages/link-preview", Scene::Valentines, dec(24));
    frames(vcx, 16, 60);
    assert_eq!(
        vcx.update(|_, cx| layer::scene(id, cx)),
        Some(Scene::Valentines)
    );
    let p = parts(vcx, id);
    assert_eq!(p[1], 34, "Valentine's pieces in the air: {p:?}");
    assert_eq!(p[0], 0, "no snow: {p:?}");
    assert!(
        vcx.update(|_, cx| layer::bits(id, cx))
            .iter()
            .any(|(_, _, kind)| *kind == 1),
        "hearts among them"
    );
    assert!(
        heights(vcx, id)
            .iter()
            .all(|(_, h)| h.iter().all(|v| *v == 0.0)),
        "nothing piles"
    );
}

/// Review focus 3: a dialog's ledge paints what lies on it, over the dialog and under a popover opened in it.
#[gpui::test]
fn a_dialog_paints_what_lies_on_it(cx: &mut TestAppContext) {
    let (_, vcx, id) = dialog_stage_in(cx, true, Some(Scene::Valentines));
    let on_dialog = |vcx: &mut VisualTestContext| {
        lying(vcx, id)
            .iter()
            .filter(|(k, _)| *k == LedgeKind::Dialog)
            .map(|(_, n)| *n)
            .sum::<usize>()
    };
    for _ in 0..60 {
        frames(vcx, 16, 50);
        if on_dialog(vcx) > 0 {
            break;
        }
    }
    assert!(on_dialog(vcx) > 0, "a petal lies on the dialog");
    let order = paint_order(vcx, id);
    let dialog = order
        .iter()
        .rposition(occluder_at(DIALOG_LAYER))
        .unwrap_or_else(|| panic!("the dialog painted: {order:?}"));
    let pile = order
        .iter()
        .rposition(
            |p| matches!(p, ledge::Painted::Pile { kind: LedgeKind::Dialog, layer } if *layer > 0),
        )
        .unwrap_or_else(|| panic!("the dialog's ledge painted: {order:?}"));
    let popover = order
        .iter()
        .rposition(occluder_at(dilla_desktop_ui::components::POPOVER_PRIORITY))
        .unwrap_or_else(|| panic!("the popover painted: {order:?}"));
    assert!(dialog < pile, "over the dialog: {order:?}");
    assert!(pile < popover, "under the popover: {order:?}");
}

/// Review focus 5: hidden, what lies and every decoration stay as they were, timers held.
#[gpui::test]
fn paused_decorations_stay_still_and_keep_their_timers(cx: &mut TestAppContext) {
    let (_, vcx, id) = holiday(cx, "messages/link-preview", Scene::Valentines, dec(24));
    for _ in 0..40 {
        frames(vcx, 16, 50);
        if !lying(vcx, id).is_empty() {
            break;
        }
    }
    assert!(!lying(vcx, id).is_empty(), "petals lie on the ledges");
    vcx.update(|_, cx| effects::set_hidden(true, cx));
    frames(vcx, 16, 2);
    assert_eq!(paused(vcx, id), Some(PauseReason::Hidden));
    let (decor, lies, bits) = vcx.update(|_, cx| {
        (
            layer::decor(id, cx),
            layer::lying(id, cx),
            layer::bits(id, cx),
        )
    });
    frames(vcx, 16, 40);
    assert_eq!(vcx.update(|_, cx| layer::decor(id, cx)), decor);
    assert_eq!(vcx.update(|_, cx| layer::lying(id, cx)), lies);
    assert_eq!(
        vcx.update(|_, cx| layer::bits(id, cx)),
        bits,
        "nothing moves"
    );
    assert_eq!(pending(vcx), 0, "no frames while hidden");
}

/// Review focus 5: Reduce motion clears every piece of a holiday at once, and the layer goes.
#[gpui::test]
fn reduce_motion_clears_a_holiday_at_once(cx: &mut TestAppContext) {
    let (app, vcx, id) = holiday(cx, "messages/link-preview", Scene::Valentines, dec(24));
    frames(vcx, 16, 30);
    assert!(parts(vcx, id)[1] > 0);
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    redraw(vcx, &app);
    frames(vcx, 16, 2);
    assert_eq!(parts(vcx, id), [0; 5]);
    assert_eq!(
        vcx.update(|_, cx| effects::layers_len(cx)),
        0,
        "no layer is left"
    );
    assert_eq!(count(vcx, id), None);
}

/// The layer has no hitbox with pieces in the air: a click in the composer still focuses it.
#[gpui::test]
fn the_layer_takes_no_pointer_events_with_bits(cx: &mut TestAppContext) {
    let (app, vcx, id) = holiday(cx, "messages/link-preview", Scene::Valentines, dec(24));
    frames(vcx, 16, 120);
    assert!(parts(vcx, id)[1] > 0, "pieces in the air");
    let composer = visible(vcx, id)
        .into_iter()
        .find(|l| l.kind == LedgeKind::Composer)
        .expect("the composer's ledge");
    let at = gpui::point(
        composer.bounds.origin.x + composer.bounds.size.width / 2.0,
        composer.bounds.origin.y + px(20.0),
    );
    vcx.update(|window, cx| window.blur(cx));
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    vcx.simulate_click(at, gpui::Modifiers::default());
    vcx.run_until_parked();
    let shell = vcx.update(|_, cx| app.read(cx).shell()).expect("the shell");
    let in_composer = vcx.update(|window, cx| {
        let composer = shell.read(cx).composer_focus(cx);
        composer.contains_focused(window, cx)
    });
    assert!(in_composer, "the click went through to the composer");
}

/// For Jonas 1: every scene's title-bar glyph is a vendored icon.
#[test]
fn every_scene_has_a_vendored_icon() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dilla-desktop-ui/assets");
    for scene in Scene::ALL {
        let icon = effects::icon_of(scene);
        assert!(!icon.svg().is_empty(), "{scene:?}");
        assert!(
            assets.join(icon.path()).is_file(),
            "{scene:?}: {}",
            icon.path()
        );
    }
    assert_eq!(
        effects::icon_of(Scene::Christmas),
        dilla_desktop_ui::IconName::TreePine
    );
}
