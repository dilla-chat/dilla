//! Task 17's tests for the voice area's views and keys (standard procedure S5-S6, the parts that run without a
//! network): the hooks draw from the voice slice, the stage's arrows, Enter and Escape move its selection and focus
//! mode, and the stage has a tile per stream. The parity tests (S4) and the two-device behaviour tests through
//! `Driver` wait on the shell's stage hook and the call seeding of the parity world (see the task report).

use std::rc::Rc;
use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::state::voice::{OwnCall, SfuRemote, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, CommunityId, DeviceId, Member, UserId,
};
use dilla_desktop::screens::voice::{self, VoiceUi};
use gpui::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowId, div,
};

const VOICE: ChannelId = ChannelId([9; 16]);
const COMMUNITY: CommunityId = CommunityId([1; 16]);

fn channel() -> Channel {
    Channel {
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
    }
}

/// A call of `n` people; the viewer (user 0) is in it; user 1 shares a screen and user 2 speaks.
fn state(n: u8) -> Arc<AppState> {
    let mut s = AppState::default();
    s.channels.push(channel());
    s.account.user_id = Some(UserId([0; 16]));
    s.account.device_id = Some(DeviceId([100; 16]));
    s.members.insert(
        COMMUNITY,
        (0..n)
            .map(|i| Member {
                user_id: UserId([i; 16]),
                username: format!("person{i}"),
                display: format!("A rather long display name number {i}"),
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
        (0..n)
            .map(|i| VoiceParticipant {
                user_id: UserId([i; 16]),
                device_id: DeviceId([100 + i; 16]),
                flags: flags::IN_CALL | if i == 1 { flags::SCREEN } else { 0 },
                own: i == 0,
            })
            .collect(),
    );
    s.voice.speaking.insert(DeviceId([102; 16]));
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(VOICE),
        community: Some(COMMUNITY),
        call_id: Some(VOICE.0),
        ..OwnCall::default()
    };
    // Everyone is in the call group, in the SFU room and heard, and person 1 shares a screen: a stage tile is a device of
    // the call (VoiceView.tsx `callTiles`).
    s.voice.call.roster = (1..n)
        .map(|i| (UserId([i; 16]), DeviceId([100 + i; 16]), u16::from(i)))
        .collect();
    s.voice.sfu_remotes = (1..n)
        .map(|i| SfuRemote::Device(DeviceId([100 + i; 16])))
        .collect();
    s.voice.verified_peers = (1..n).map(|i| DeviceId([100 + i; 16])).collect();
    s.voice.screen_streams = [DeviceId([101; 16])].into_iter().collect();
    Arc::new(s)
}

struct Host;

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ch = channel();
        voice::ptt_keys(voice::wid(window), div())
            .size_full()
            .flex()
            // The sidebar's column: the channel's people over the voice panel, as the shell draws them.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .children(voice::channel_people(&ch, window, cx))
                    .children(voice::dock(|_, _, _| None, window, cx)),
            )
            // As the shell's column: the stage is as wide as the room beside it, whatever stands in it.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children(voice::stage(&ch, window, cx)),
            )
    }
}

/// The sidebar's dock, with a stand-in for the Bot's now-playing row. The dock reads no route (R13): it is drawn on every
/// route while the call is not idle.
struct DockHost;

impl Render for DockHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(voice::dock(
            |_, _, _| {
                Some(
                    div()
                        .debug_selector(|| "dock-music".to_owned())
                        .h(gpui::px(20.0))
                        .into_any_element(),
                )
            },
            window,
            cx,
        ))
    }
}

/// R13 (Jonas 2026-12-12: "the new design should be visible even if you are in a voice channel"): the panel is drawn on
/// every route while the call is not idle, the call's own stage included, and is gone only when the call is idle; the
/// now-playing section is drawn inside it, above the status row (spec, Now playing: "on top of the status section").
#[gpui::test]
fn the_dock_shows_on_every_route_in_a_call_and_holds_now_playing(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let idle = {
        let mut s = (*state(3)).clone();
        s.voice.call = OwnCall::default();
        Arc::new(s)
    };
    let joining = {
        let mut s = (*state(3)).clone();
        s.voice.call.phase = CallPhase::Joining;
        Arc::new(s)
    };
    // `voice::dock` takes no route, so no route can hide it (the call's own stage included).
    for (s, what, shown) in [
        (state(3), "in a call", true),
        (joining, "joining", true),
        (idle, "idle", false),
    ] {
        let (_, vcx) = cx.add_window_view(|_, _| DockHost);
        vcx.update(|window, cx| {
            voice::sync(voice::wid(window), s, None, cx);
            window.refresh();
        });
        vcx.run_until_parked();
        let dock = vcx.debug_bounds("voice-dock");
        let music = vcx.debug_bounds("dock-music");
        assert_eq!(dock.is_some(), shown, "the dock {what}");
        assert_eq!(music.is_some(), shown, "now playing {what}");
        if let (Some(dock), Some(music), Some(name)) =
            (dock, music, vcx.debug_bounds("voice-dock-name"))
        {
            assert!(
                dock.contains(&music.origin) && music.bottom() <= dock.bottom(),
                "now playing ({music:?}) is inside the panel ({dock:?})"
            );
            assert!(music.bottom() <= name.top(), "above the status row");
        }
    }
}

/// F2: a rejoin through `Idle` (the call is between two channels, `next` set) keeps the panel up.
#[gpui::test]
fn a_rejoin_through_idle_keeps_the_panel(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut s = (*state(3)).clone();
    s.voice.call = OwnCall {
        next: Some(VOICE),
        ..OwnCall::default()
    };
    let (_, vcx) = cx.add_window_view(|_, _| DockHost);
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), Arc::new(s), None, cx);
        window.refresh();
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-dock").is_some(), "the panel stays");
}

// ---- the panel's motion (Task 7) --------------------------------------------------------------------------------------

/// `s` with the own call idle (the call ended).
fn ended(s: &Arc<AppState>) -> Arc<AppState> {
    let mut s = (**s).clone();
    s.voice.call = OwnCall::default();
    Arc::new(s)
}

/// `s` with the own call at `phase`.
fn at_phase(s: &Arc<AppState>, phase: CallPhase) -> Arc<AppState> {
    let mut s = (**s).clone();
    s.voice.call.phase = phase;
    Arc::new(s)
}

/// A window drawing `host` with motion on (`reduced` false) or off, on the test's fake clock.
fn motion_window<V: Render + 'static>(
    cx: &mut TestAppContext,
    reduced: bool,
    host: impl FnOnce() -> V + 'static,
) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(reduced));
    let (_, vcx) = cx.add_window_view(move |_, _| host());
    vcx
}

/// Syncs `s` into the window and draws it.
fn put(vcx: &mut VisualTestContext, s: Arc<AppState>) {
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), s, None, cx);
        window.refresh();
    });
    vcx.run_until_parked();
}

/// Moves the fake clock on by `by` and draws again.
fn later(vcx: &mut VisualTestContext, by: std::time::Duration) {
    vcx.executor().advance_clock(by);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

fn dock_height(vcx: &mut VisualTestContext) -> Option<f32> {
    vcx.debug_bounds("voice-dock")
        .map(|b| f32::from(b.size.height))
}

/// R7, global Exit: the panel stays drawn (inert) for `dockOut` after the call ends, then is gone.
#[gpui::test]
fn the_panel_stays_drawn_for_dock_out_after_the_call_ends(cx: &mut TestAppContext) {
    use dilla_desktop_ui::tokens::motion::{DOCK, DOCK_OUT};
    let vcx = motion_window(cx, false, || PanelHost { width: 244.0 });
    // Ruling 5: a press on the status block opens the call through the shell's route, which is recorded here.
    let opened: Rc<std::cell::RefCell<Vec<dilla_desktop::router::Route>>> = Rc::default();
    let record = opened.clone();
    vcx.update(|window, cx| {
        voice::set_open_route(
            voice::wid(window),
            Rc::new(move |r, _| record.borrow_mut().push(r)),
            cx,
        );
    });
    put(vcx, state(3));
    assert_eq!(dock_height(vcx), Some(0.0), "the join grows from nothing");
    later(vcx, DOCK);
    assert_eq!(dock_height(vcx), Some(95.0), "grown");
    // The live panel's status block opens the call: the recorder sees a press.
    let name = vcx
        .debug_bounds("voice-dock-name")
        .expect("the status block");
    vcx.simulate_click(name.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(opened.borrow().len(), 1, "a live press opens the call");
    put(vcx, ended(&state(3)));
    assert_eq!(
        dock_height(vcx),
        Some(95.0),
        "the exit starts where the panel is"
    );
    // Inert: presses on the retained panel's status block, noise and leave reach no handler. The status block's would open
    // the call again; leave and noise have no client here, so the recorder is the direct witness of the handlers.
    for id in ["voice-dock-name", "voice-dock-noise", "voice-leave"] {
        let at = vcx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("the retained panel keeps {id}"));
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert_eq!(
        opened.borrow().len(),
        1,
        "no press reached the leaving panel"
    );
    later(vcx, DOCK_OUT / 2);
    let mid = dock_height(vcx).expect("still drawn halfway through the exit");
    assert!(mid > 0.0 && mid < 95.0, "shrinking: {mid}");
    later(
        vcx,
        DOCK_OUT - DOCK_OUT / 2 + std::time::Duration::from_millis(1),
    );
    assert_eq!(dock_height(vcx), None, "gone after dockOut");
}

/// Motion, Connected 1, R8: the label swaps once when the call first connects; a later sync of `In` does not replay it.
#[gpui::test]
fn the_label_swaps_once_when_the_call_connects(cx: &mut TestAppContext) {
    use dilla_desktop_ui::tokens::motion::{DOCK, DOCK_EDGE, NORMAL};
    let vcx = motion_window(cx, false, || PanelHost { width: 244.0 });
    put(vcx, at_phase(&state(3), CallPhase::Joining));
    later(vcx, DOCK);
    assert!(
        vcx.debug_bounds("voice-dock-label-out").is_none(),
        "one label while joining"
    );
    put(vcx, state(3));
    assert!(
        vcx.debug_bounds("voice-dock-label-out").is_some(),
        "both labels during the swap"
    );
    assert!(
        vcx.debug_bounds("voice-dock-line").is_some(),
        "the line draws"
    );
    later(vcx, NORMAL + std::time::Duration::from_millis(1));
    assert!(
        vcx.debug_bounds("voice-dock-label-out").is_none(),
        "one label after it"
    );
    put(vcx, state(3));
    assert!(
        vcx.debug_bounds("voice-dock-label-out").is_none(),
        "a second In does not restart it"
    );
    later(vcx, DOCK_EDGE);
    assert!(
        vcx.debug_bounds("voice-dock-line").is_none(),
        "the line is done"
    );
}

/// Motion, Connected 3 (Task 7 ruling 2): the connected line draws on the status section's top hairline, under the music
/// section when one shows, as the reference's `.edge` does.
#[gpui::test]
fn the_connected_line_draws_on_the_status_hairline_under_music(cx: &mut TestAppContext) {
    use dilla_desktop_ui::tokens::motion::DOCK;
    let vcx = motion_window(cx, false, || DockHost);
    put(vcx, at_phase(&state(3), CallPhase::Joining));
    later(vcx, DOCK);
    put(vcx, state(3));
    let music = vcx.debug_bounds("dock-music").expect("now playing");
    let status = vcx
        .debug_bounds("voice-dock-status")
        .expect("the status section");
    let edge = vcx.debug_bounds("voice-dock-line").expect("the line");
    assert_eq!(status.top(), music.bottom(), "music sits on top");
    assert_eq!(
        edge.top(),
        status.top(),
        "the line is on the status hairline"
    );
    assert_eq!(f32::from(edge.size.height), 1.0);
}

/// R13, Review Focus 5 (F5's stage half): drawn beside the call's own stage the panel is the same panel, and a call that
/// ends there plays the exit as anywhere else.
#[gpui::test]
fn the_panel_stays_on_the_stage_and_a_leave_there_plays_the_exit(cx: &mut TestAppContext) {
    use dilla_desktop_ui::tokens::motion::{DOCK, DOCK_OUT};
    let off_stage = {
        let vcx = motion_window(cx, false, || PanelHost { width: 244.0 });
        put(vcx, state(3));
        later(vcx, DOCK);
        dock_height(vcx)
    };
    let vcx = motion_window(cx, false, || Host);
    put(vcx, state(3));
    later(vcx, DOCK);
    assert!(
        vcx.debug_bounds("voice-stage-root").is_some(),
        "the call's own stage"
    );
    assert_eq!(
        dock_height(vcx),
        Some(95.0),
        "the full panel beside the stage"
    );
    assert_eq!(
        dock_height(vcx),
        off_stage,
        "the same panel as off the stage"
    );
    put(vcx, ended(&state(3)));
    assert_eq!(
        dock_height(vcx),
        Some(95.0),
        "the exit starts at full height"
    );
    later(vcx, DOCK_OUT / 2);
    let mid = dock_height(vcx).expect("the exit runs on the stage");
    assert!(mid > 0.0 && mid < 95.0, "shrinking: {mid}");
    later(vcx, DOCK_OUT);
    assert_eq!(dock_height(vcx), None, "gone after dockOut");
}

/// Global Reduced motion (Task 2's unverified end-to-end): the first frame is already at full height, and the exit is
/// immediate.
#[gpui::test]
fn with_reduced_motion_the_panel_is_drawn_whole_and_removed_at_once(cx: &mut TestAppContext) {
    let vcx = motion_window(cx, true, || PanelHost { width: 244.0 });
    put(vcx, state(3));
    assert_eq!(
        dock_height(vcx),
        Some(95.0),
        "full height at the first frame"
    );
    put(vcx, ended(&state(3)));
    assert_eq!(dock_height(vcx), None, "removed at once");
}

/// The panel in a sidebar `width` wide, with no now playing, then a Tab stop after it (where the user panel's controls
/// are in the shell), then the ping suffix drawn alone.
struct PanelHost {
    width: f32,
}

impl Render for PanelHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use dilla_desktop_ui::a11y::{Accessible, Role};
        div()
            // Tab moves the focus as the app's root does.
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .flex()
            .flex_col()
            .w(gpui::px(self.width))
            .children(voice::dock(|_, _, _| None, window, cx))
            .child(
                div()
                    .id("after-panel")
                    .debug_selector(|| "after-panel".to_owned())
                    .tab_index(0)
                    .a11y(Role::Button, "after the panel")
                    .h(gpui::px(20.0)),
            )
            // " · 248 ms" drawn alone: the width the ping suffix has when nothing squeezes it.
            .child(
                div().flex().child(
                    dilla_desktop_ui::text::line(
                        " · 248 ms",
                        dilla_desktop_ui::tokens::text::META,
                        16.0,
                        dilla_desktop_ui::tokens::color::FG_2,
                    )
                    .probe("ping-alone"),
                ),
            )
    }
}

fn panel_host(cx: &mut TestAppContext, width: f32, s: Arc<AppState>) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| PanelHost { width });
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), s, None, cx);
        window.refresh();
    });
    vcx.run_until_parked();
    vcx
}

/// The accessibility tree of the window's newest frame: (name, toggled, focused) of each named node.
fn a11y_nodes(cx: &mut VisualTestContext) -> Vec<(String, Option<gpui::accesskit::Toggled>, bool)> {
    cx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let tree = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        let focus = tree.focus;
        tree.nodes
            .iter()
            .filter_map(|(id, n)| Some((n.label()?.to_owned(), n.toggled(), *id == focus)))
            .collect()
    })
}

fn toggled_of(cx: &mut VisualTestContext, name: &str) -> Option<gpui::accesskit::Toggled> {
    a11y_nodes(cx)
        .into_iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("{name} is in the tree"))
        .1
}

/// Spec, Layout: at rest the panel is 95px tall (1px hairline, 10, the 34px status row, 8, the 32px action row, 10) and
/// as wide as the sidebar, with no side inset and no band under it.
#[gpui::test]
fn the_panel_is_95px_and_spans_the_sidebar(cx: &mut TestAppContext) {
    let vcx = panel_host(cx, 244.0, state(3));
    let dock = vcx.debug_bounds("voice-dock").expect("the panel");
    assert_eq!(f32::from(dock.size.width), 244.0);
    assert_eq!(f32::from(dock.size.height), 95.0);
    let after = vcx.debug_bounds("after-panel").expect("the stop after it");
    assert_eq!(after.top(), dock.bottom(), "no band under the panel");
}

/// "Camera on takes forever" (2026-12-12): the camera button answers the press at once. While the camera opens, and
/// while its preview shows before the slot is granted, it reports pressed although nothing is shared yet.
#[gpui::test]
fn the_camera_button_is_pressed_while_the_camera_is_on_its_way_up(cx: &mut TestAppContext) {
    use dilla_client::state::voice::CameraStart;
    for (start, pressed) in [
        (CameraStart::Idle, gpui::accesskit::Toggled::False),
        (CameraStart::Opening, gpui::accesskit::Toggled::True),
        (CameraStart::Preview, gpui::accesskit::Toggled::True),
    ] {
        let mut s = (*state(3)).clone();
        s.voice.camera_start = start;
        let vcx = panel_host(cx, 244.0, Arc::new(s));
        assert_eq!(toggled_of(vcx, "camera"), Some(pressed), "{start:?}");
    }
}

/// Final review of the alpha.36 batch, #2: the stage toolbar's and the DM call's camera buttons read the camera's start as
/// the panel's does. While the camera opens, and while its preview shows before the slot, both report pressed (a second
/// press there is a stop); while it opens, their glyph is dimmed (`<id>-opening` marks it).
#[gpui::test]
fn the_toolbar_camera_buttons_are_pressed_while_the_camera_is_on_its_way_up(
    cx: &mut TestAppContext,
) {
    use dilla_client::state::voice::CameraStart;
    for (start, pressed, opening) in [
        (CameraStart::Idle, gpui::accesskit::Toggled::False, false),
        (CameraStart::Opening, gpui::accesskit::Toggled::True, true),
        (CameraStart::Preview, gpui::accesskit::Toggled::True, false),
    ] {
        let mut stage = (*state(3)).clone();
        stage.voice.camera_start = start;
        let vcx = host(cx, Arc::new(stage));
        redraw(vcx);
        assert!(vcx.debug_bounds("voice-camera").is_some(), "the stage bar");
        assert_eq!(
            vcx.debug_bounds("voice-camera-opening").is_some(),
            opening,
            "stage, {start:?}"
        );
        // The stage's button is the only node called "Camera" here (the panel's is "camera").
        assert_eq!(toggled_of(vcx, "Camera"), Some(pressed), "stage, {start:?}");

        let mut dm = (*dm_state()).clone();
        dm.voice.camera_start = start;
        cx.update(dilla_desktop::install);
        let (_, vcx) = cx.add_window_view(|_, _| DmHost);
        vcx.update(|window, cx| {
            voice::sync(voice::wid(window), Arc::new(dm), None, cx);
            window.refresh();
        });
        redraw(vcx);
        assert!(
            vcx.debug_bounds("dm-call-camera").is_some(),
            "the DM toolbar"
        );
        assert_eq!(
            vcx.debug_bounds("dm-call-camera-opening").is_some(),
            opening,
            "DM, {start:?}"
        );
        assert_eq!(toggled_of(vcx, "Camera"), Some(pressed), "DM, {start:?}");
    }
}

/// R1, R5: the action row holds camera, share and (in a community call) the soundboard, each an equal share of the row; with camera and share running both report
/// pressed; with no media session (nor client) a press on any control changes nothing and does not panic.
#[gpui::test]
fn the_panel_controls_do_what_they_say(cx: &mut TestAppContext) {
    let mut s = (*state(3)).clone();
    s.voice.share.camera = true;
    s.voice.share.screen = true;
    let vcx = panel_host(cx, 244.0, Arc::new(s));
    let row = vcx
        .debug_bounds("voice-dock-actions")
        .expect("the action row");
    let camera = vcx.debug_bounds("voice-dock-camera").expect("camera");
    let share = vcx.debug_bounds("voice-dock-share").expect("share");
    assert!(
        vcx.debug_bounds("voice-dock-stage").is_none(),
        "R1: no open-the-call button"
    );
    let (cw, sw, rw) = (
        f32::from(camera.size.width),
        f32::from(share.size.width),
        f32::from(row.size.width),
    );
    assert!((cw - sw).abs() <= 1.0, "equal shares: {cw} and {sw}");
    assert_eq!(camera.left(), row.left(), "camera starts the row");
    // In a community call the soundboard is the third (soundboard plan Task 10); share is next to it.
    let sound = vcx
        .debug_bounds("voice-dock-soundboard")
        .expect("the soundboard");
    assert!(share.right() <= sound.left(), "share, then the soundboard");
    assert_eq!(sound.right(), row.right(), "the soundboard ends it");
    assert!(
        (f32::from(sound.size.width) - sw).abs() <= 1.0,
        "a third each"
    );
    assert!(
        (cw + sw + f32::from(sound.size.width) + 2.0 * 6.0 - rw).abs() <= 1.0,
        "6px apart: three of {cw} in {rw}"
    );
    assert_eq!(f32::from(camera.size.height), 32.0);
    assert_eq!(
        toggled_of(vcx, "camera"),
        Some(gpui::accesskit::Toggled::True)
    );
    assert_eq!(
        toggled_of(vcx, "share screen"),
        Some(gpui::accesskit::Toggled::True)
    );
    let before = area(vcx, |ui| {
        (ui.state.voice.share, ui.state.voice_prefs.values.clone())
    });
    for id in ["voice-dock-camera", "voice-dock-share", "voice-dock-noise"] {
        let at = vcx.debug_bounds(id).expect(id).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert_eq!(
        area(vcx, |ui| (
            ui.state.voice.share,
            ui.state.voice_prefs.values.clone()
        )),
        before,
        "nothing changes without a media session or a client"
    );
}

/// R2: the noise button reports pressed while noise suppression is not Off.
#[gpui::test]
fn the_noise_button_reports_pressed_unless_off(cx: &mut TestAppContext) {
    use dilla_client::features::voice_prefs::NoisePreference;
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    for (noise, pressed) in [
        (NoisePreference::Off, false),
        (NoisePreference::Lightweight, true),
        (NoisePreference::Automatic, true),
    ] {
        let mut s = (*state(3)).clone();
        s.voice_prefs.values.noise = noise;
        let (_, vcx) = cx.add_window_view(|_, _| PanelHost { width: 244.0 });
        vcx.update(|window, cx| {
            voice::sync(voice::wid(window), Arc::new(s), None, cx);
            window.refresh();
        });
        vcx.run_until_parked();
        let want = if pressed {
            gpui::accesskit::Toggled::True
        } else {
            gpui::accesskit::Toggled::False
        };
        assert_eq!(
            toggled_of(vcx, "noise suppression"),
            Some(want),
            "{noise:?}"
        );
    }
}

/// Review Focus 3, R10: at the narrowest sidebar a long place is cut with an ellipsis and the ping suffix keeps its whole
/// width, clear of the controls.
#[gpui::test]
fn a_long_place_truncates_and_the_ping_stays_at_the_narrowest_sidebar(cx: &mut TestAppContext) {
    let mut s = (*state(3)).clone();
    s.channels[0].name = "A".repeat(80);
    s.voice.call.ping_ms = Some(248);
    let vcx = panel_host(cx, 192.0, Arc::new(s));
    let stats = vcx
        .debug_bounds("voice-dock-stats")
        .expect("the place line");
    let ping = vcx
        .debug_bounds("voice-dock-ping")
        .expect("the ping suffix");
    let noise = vcx.debug_bounds("voice-dock-noise").expect("noise");
    let alone = vcx.debug_bounds("ping-alone").expect("the suffix alone");
    assert!(
        stats.contains(&ping.origin) && ping.right() <= stats.right(),
        "the ping ({ping:?}) is inside the line ({stats:?})"
    );
    assert!(ping.right() <= noise.left(), "clear of the controls");
    assert_eq!(ping.size.width, alone.size.width, "not truncated");
}

/// Accessibility: Tab from the status block visits noise, leave, camera, share and the soundboard in that order, then
/// leaves the panel.
#[gpui::test]
fn the_tab_order_runs_name_noise_leave_camera_share(cx: &mut TestAppContext) {
    let vcx = panel_host(cx, 244.0, state(3));
    let name = vcx.debug_bounds("voice-dock-name").expect("the name");
    vcx.simulate_click(name.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let focused = |vcx: &mut VisualTestContext| {
        a11y_nodes(vcx)
            .into_iter()
            .find(|(_, _, f)| *f)
            .map(|(n, _, _)| n)
    };
    assert_eq!(focused(vcx).as_deref(), Some("open the call in Lounge"));
    for want in [
        "noise suppression",
        "leave",
        "camera",
        "share screen",
        "soundboard",
        "after the panel",
    ] {
        press(vcx, "tab");
        assert_eq!(focused(vcx).as_deref(), Some(want));
    }
}

/// Jonas (2026-12-04): with the top bar's call chip gone, the call panel's name is the way back to the call. A press on
/// it, or Enter on it from the keyboard, opens the call: the voice channel's stage from another server's text channel,
/// the DM from the DM list.
#[gpui::test]
fn the_call_panel_name_opens_the_call(cx: &mut TestAppContext) {
    use dilla_desktop::router::Route;
    cx.update(dilla_desktop::install);
    // F3: the press lands on the settled panel (with motion on, the first frame's panel is still clipped to nothing).
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut dm = (*dm_state()).clone();
    dm.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
        id: DM,
        kind: dilla_client::state::dms::DM_KIND_PAIR,
        members: vec![UserId([0; 16]), UserId([1; 16])],
        deleted: Vec::new(),
        group: ChannelGroupState::Active,
    }]);
    for (s, route, call, by_key) in [
        (
            state(3),
            Route::Channel {
                community: CommunityId([2; 16]),
                channel: Some(ChannelId([20; 16])),
            },
            Route::Channel {
                community: COMMUNITY,
                channel: Some(VOICE),
            },
            false,
        ),
        (Arc::new(dm), Route::Dms, Route::Dm(DM), true),
    ] {
        let (_, vcx) = cx.add_window_view(|_, _| DockHost);
        let opened: Rc<std::cell::RefCell<Vec<Route>>> = Rc::default();
        let record = opened.clone();
        vcx.update(|window, cx| {
            let w = voice::wid(window);
            voice::sync(w, s, None, cx);
            voice::set_open_route(w, Rc::new(move |r, _| record.borrow_mut().push(r)), cx);
            window.refresh();
        });
        vcx.run_until_parked();
        let name = vcx
            .debug_bounds("voice-dock-name")
            .expect("the call panel's name");
        vcx.simulate_click(name.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            opened.borrow().as_slice(),
            std::slice::from_ref(&call),
            "from {route:?} a press on the name opens the call, once"
        );
        if by_key {
            // The press left the focus on the name: Enter presses it again, once.
            press(vcx, "enter");
            assert_eq!(
                opened.borrow().as_slice(),
                [call.clone(), call.clone()].as_slice(),
                "Enter on the name opens the call, once"
            );
        }
    }
}

fn host(cx: &mut TestAppContext, s: Arc<AppState>) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| Host);
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), s, None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    cx
}

/// The voice area of the test's window.
fn area<R>(cx: &mut VisualTestContext, f: impl FnOnce(&mut VoiceUi) -> R) -> R {
    cx.update(|window, cx| f(voice::ui_mut(voice::wid(window), cx)))
}

fn stage_focus(cx: &mut VisualTestContext) -> FocusHandle {
    area(cx, |ui| ui.tiles_focus_handle().expect("the stage drew"))
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

/// A synthetic sent frame (never a screen's content), BGRA as dilla-media makes it: its left half red, its right half
/// blue, so a mirrored image reads the right half first.
fn sent_frame(w: u32, h: u32, frames: u64) -> dilla_media::RemoteFrame {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..h {
        for x in 0..w {
            bgra.extend_from_slice(if x < w / 2 {
                &[10, 10, 250, 255]
            } else {
                &[250, 10, 10, 255]
            });
        }
    }
    dilla_media::RemoteFrame {
        width: w,
        height: h,
        bgra: Arc::new(bgra),
        frames,
        stream_height: h,
    }
}

fn own_stream(kind: dilla_media::ShareKind) -> dilla_media::StreamKey {
    dilla_media::StreamKey {
        device: DeviceId([100; 16]).hex(),
        kind,
    }
}

/// The stage drawn again after its frames changed.
fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// Jonas 2026-11-25 (the old client's session.ts `localScreen`, VoiceView.tsx :210-222): while this device shares its
/// screen, its own screen tile shows what it sends; once the share stops, the tile has no picture and its image is gone.
#[gpui::test]
fn the_own_screen_tile_shows_the_local_share(cx: &mut TestAppContext) {
    let sharing = {
        let mut s = (*state(2)).clone();
        s.voice.share.screen = true;
        Arc::new(s)
    };
    let cx = host(cx, sharing);
    let own = DeviceId([100; 16]).hex();
    let media = selector(format!("voice-tile-{own}-screen-media"));
    let key = own_stream(dilla_media::ShareKind::Screen);
    assert!(
        area(cx, |ui| voice::tiles(&ui.state, VOICE)
            .iter()
            .any(|k| k.screen && k.device == DeviceId([100; 16]))),
        "the own screen tile is on the stage"
    );
    assert!(cx.debug_bounds(media).is_none(), "no frame sent yet");

    // A 1080p share's self-view frame, scaled down to the tile (self-view review m1).
    let scaled = dilla_media::RemoteFrame {
        stream_height: 1080,
        ..sent_frame(64, 36, 1)
    };
    area(cx, |ui| {
        // The share runs at the default quality, 1080p.
        ui.set_test_own_setting(dilla_media::ShareOptions::default());
        ui.set_test_local_videos(
            [(dilla_media::ShareKind::Screen, scaled)]
                .into_iter()
                .collect(),
        );
    });
    redraw(cx);
    assert!(
        cx.debug_bounds(media).is_some(),
        "the own share shows on its tile"
    );
    let shown =
        area(cx, |ui| ui.frame_image_for_tests(&key)).and_then(|i| i.as_bytes(0).map(<[u8]>::len));
    assert_eq!(
        shown,
        Some(64 * 36 * 4),
        "the image is the self-view frame's size"
    );
    assert_eq!(
        cx.update(|window, cx| voice::share_badge(voice::wid(window), &key, cx))
            .and_then(|b| b.setting)
            .map(|q| q.height),
        Some(1080),
        "the tile's badge says the height that is sent, not the scaled one"
    );

    // The share stops: the state no longer shares and the tap holds nothing.
    cx.update(|window, cx| voice::sync(voice::wid(window), state(2), None, cx));
    area(cx, |ui| ui.set_test_local_videos(Default::default()));
    redraw(cx);
    assert!(cx.debug_bounds(media).is_none(), "no stale picture");
    assert!(
        area(cx, |ui| ui.frame_image_for_tests(&key)).is_none(),
        "the stopped share's image left the atlas"
    );
}

/// The old client's own tile (VoiceView.tsx `mirrorCamera: true`): the own camera shows on the own person tile, mirrored;
/// another person's camera is never mirrored.
#[gpui::test]
fn the_own_camera_tile_shows_the_local_camera_mirrored(cx: &mut TestAppContext) {
    let cx = host(cx, state(2));
    let own = DeviceId([100; 16]).hex();
    let bob = DeviceId([101; 16]).hex();
    let remote = dilla_media::StreamKey {
        device: bob.clone(),
        kind: dilla_media::ShareKind::Camera,
    };
    area(cx, |ui| {
        ui.set_test_videos(
            [(remote.clone(), sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
        ui.set_test_local_videos(
            [(dilla_media::ShareKind::Camera, sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
    });
    redraw(cx);
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-{own}-media")))
            .is_some(),
        "the own camera shows on the own tile"
    );
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-{bob}-media")))
            .is_some()
    );
    // gpui draws BGRA: the first pixel's blue byte says which half it came from.
    let first_blue = |key: &dilla_media::StreamKey, cx: &mut VisualTestContext| {
        area(cx, |ui| ui.frame_image_for_tests(key)).and_then(|i| i.as_bytes(0).map(|b| b[0]))
    };
    assert_eq!(
        first_blue(&own_stream(dilla_media::ShareKind::Camera), cx),
        Some(250),
        "the own camera is mirrored"
    );
    assert_eq!(first_blue(&remote, cx), Some(10), "another's camera is not");
    // The camera stops: the own tile goes back to its face.
    area(cx, |ui| ui.set_test_local_videos(Default::default()));
    redraw(cx);
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-{own}-media")))
            .is_none()
    );
}

/// Smooth video Task 2: a remote frame repaints the stage when it lands, with no timer moving: 30 frames at 30 fps are
/// 30 draws, and frames that land before the next draw are drawn once (at most one repaint per display frame). The
/// window's voice state is never synced for a frame.
#[gpui::test]
fn a_frame_repaints_its_video_when_it_lands(cx: &mut TestAppContext) {
    let cx = host(cx, state(2));
    let key = dilla_media::StreamKey {
        device: DeviceId([101; 16]).hex(),
        kind: dilla_media::ShareKind::Camera,
    };
    let put = |cx: &mut VisualTestContext, n: u64| {
        area(cx, |ui| {
            ui.set_test_videos([(key.clone(), sent_frame(8, 2, n))].into_iter().collect())
        });
    };
    let drawn = |cx: &mut VisualTestContext| area(cx, |ui| ui.video_draws_for_tests());
    let shown_frames = |cx: &mut VisualTestContext| area(cx, |ui| ui.drawn_frames_for_tests(&key));
    let before = drawn(cx);
    for n in 1..=30 {
        put(cx, n);
        cx.run_until_parked();
        assert_eq!(
            shown_frames(cx),
            Some(n),
            "frame {n} is drawn when it lands"
        );
    }
    assert_eq!(drawn(cx) - before, 30, "one draw per frame, no timer");
    // Three frames inside one display frame: one draw, of the newest.
    let before = drawn(cx);
    for n in 31..=33 {
        put(cx, n);
    }
    cx.run_until_parked();
    assert_eq!(drawn(cx) - before, 1, "coalesced to one draw");
    assert_eq!(shown_frames(cx), Some(33));
}

/// Smooth video Task 2: the image a tile draws is the one built for its frame off the UI thread, shared, not copied
/// again when it is drawn.
#[gpui::test]
fn a_frame_reaches_the_image_without_a_copy(cx: &mut TestAppContext) {
    let cx = host(cx, state(2));
    let key = dilla_media::StreamKey {
        device: DeviceId([101; 16]).hex(),
        kind: dilla_media::ShareKind::Screen,
    };
    area(cx, |ui| {
        ui.set_test_videos([(key.clone(), sent_frame(8, 2, 1))].into_iter().collect())
    });
    cx.run_until_parked();
    let built = area(cx, |ui| ui.built_image_for_tests(&key)).expect("built for its frame");
    let drawn = area(cx, |ui| ui.frame_image_for_tests(&key)).expect("drawn");
    assert!(
        Arc::ptr_eq(&built, &drawn),
        "the drawn image is the built one: no copy on the UI thread"
    );
}

/// e2e/voice/stage.spec.ts (the view half): a tile per person and one per shared screen; Enter focuses the selected
/// tile, the arrows move the selection, Escape leaves focus mode.
#[gpui::test]
fn stage_tile_per_stream_focuses_share(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    assert_eq!(tiles.len(), 4, "three people and one screen");
    assert!(tiles[0].screen, "the shared screen leads (callTiles)");
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    assert_eq!(area(cx, |ui| ui.selected), 0);
    press(cx, "enter");
    let focused = area(cx, |ui| ui.focused.clone());
    assert_eq!(
        focused,
        Some(tiles[0].clone()),
        "the screen share is focused"
    );
    press(cx, "right");
    assert_eq!(area(cx, |ui| ui.selected), 1);
    press(cx, "escape");
    assert_eq!(area(cx, |ui| ui.focused.clone()), None);
}

/// `state(n)` with screen streams arriving from `screens` (person 1 alone in `state`).
fn sharing(n: u8, screens: &[u8]) -> Arc<AppState> {
    let mut s = (*state(n)).clone();
    s.voice.screen_streams = screens.iter().map(|i| DeviceId([100 + i; 16])).collect();
    Arc::new(s)
}

/// Desktop polish 1 (§5.6), through the shell's sync: a remote share that appears in the call takes the stage's focus;
/// once the person chose a tile (or the grid) by hand, the next share leaves the stage as they left it, until the call
/// ends.
#[gpui::test]
fn a_new_remote_share_takes_the_stage_s_focus_until_you_choose(cx: &mut TestAppContext) {
    let cx = host(cx, sharing(4, &[]));
    assert_eq!(area(cx, |ui| ui.focused.clone()), None, "no share yet");
    cx.update(|window, cx| voice::sync(voice::wid(window), sharing(4, &[1]), None, cx));
    let share = |i: u8| voice::TileKey {
        user: UserId([i; 16]),
        device: DeviceId([100 + i; 16]),
        screen: true,
    };
    assert_eq!(area(cx, |ui| ui.focused.clone()), Some(share(1)));
    assert!(!area(cx, |ui| ui.user_focused));
    redraw(cx);
    // Review minor 2: the share ends, so the stage shows the grid; an Escape there is no choice, and the next share
    // takes the focus again.
    cx.update(|window, cx| voice::sync(voice::wid(window), sharing(4, &[]), None, cx));
    assert_eq!(
        area(cx, |ui| ui.focused.clone()),
        None,
        "the ended share is dropped"
    );
    redraw(cx);
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    press(cx, "escape");
    assert!(!area(cx, |ui| ui.user_focused), "no choice was made");
    cx.update(|window, cx| voice::sync(voice::wid(window), sharing(4, &[1]), None, cx));
    assert_eq!(area(cx, |ui| ui.focused.clone()), Some(share(1)));
    redraw(cx);
    // The person goes back to the grid with the keyboard: their choice holds against the next share.
    press(cx, "escape");
    assert!(area(cx, |ui| ui.user_focused));
    cx.update(|window, cx| voice::sync(voice::wid(window), sharing(4, &[1, 2]), None, cx));
    assert_eq!(area(cx, |ui| ui.focused.clone()), None, "the grid holds");
    // The call ends: the choice goes with it.
    let mut idle = (*sharing(4, &[1, 2])).clone();
    idle.voice.call = OwnCall::default();
    cx.update(|window, cx| voice::sync(voice::wid(window), Arc::new(idle), None, cx));
    assert!(!area(cx, |ui| ui.user_focused), "cleared with the call");
}

/// Review of Task 11 (CallStage.css:64-71): the focus layout's film strip scrolls sideways when its tiles do not fit, one
/// gap past each side of the stage body, and starts at its own start: no tile is cut off where it cannot be scrolled to.
#[gpui::test]
fn the_film_strip_scrolls_when_its_tiles_do_not_fit(cx: &mut TestAppContext) {
    let cx = host(cx, sharing(6, &[]));
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    cx.update(|window, cx| voice::sync(voice::wid(window), sharing(6, &[1]), None, cx));
    for _ in 0..3 {
        redraw(cx);
    }
    assert!(
        area(cx, |ui| ui.focused.is_some()),
        "the share took the focus"
    );
    let stage = cx.debug_bounds("voice-stage-root").expect("the stage");
    let strip = cx
        .debug_bounds("voice-film-strip")
        .expect("the film strip is its own scrolling row");
    assert!(
        strip.left() >= stage.left() && strip.right() <= stage.right(),
        "the strip stays inside the stage: {strip:?} in {stage:?}"
    );
    let first = cx
        .debug_bounds("voice-strip-tile-0")
        .expect("the strip's first tile");
    let last = cx
        .debug_bounds("voice-strip-tile-5")
        .expect("the strip's last tile");
    assert!(
        first.left() >= strip.left(),
        "the first tile starts inside the strip: {first:?} in {strip:?}"
    );
    assert!(
        last.right() > strip.right(),
        "six tiles at 1280px overflow, to be scrolled to: {last:?} past {strip:?}"
    );
}

/// [`host`] with a stage `stage_w` wide in a window `h` high, drawn until it knows its body's height.
fn host_stage(
    cx: &mut TestAppContext,
    s: Arc<AppState>,
    stage_w: f32,
    h: f32,
) -> &mut VisualTestContext {
    let cx = host(cx, s);
    cx.simulate_resize(gpui::size(gpui::px(1240.0), gpui::px(h)));
    stage_width(cx, stage_w);
    cx
}

/// The shell's word on how wide the stage is.
fn stage_width(cx: &mut VisualTestContext, stage_w: f32) {
    cx.update(|window, cx| voice::set_stage_width(voice::wid(window), stage_w, cx));
    redraw(cx);
    // The tiles have come in: until then each is drawn a little under its place.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    for _ in 0..2 {
        redraw(cx);
    }
}

/// Twelve people beside an open pane in a low window: the tiles stay readable, the grid scrolls, and says how many are
/// below. The keyboard's tile is brought into view.
#[gpui::test]
fn the_grid_scrolls_when_160_px_tiles_do_not_fit(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(12, &[]), 375.0, 600.0);
    let first = cx
        .debug_bounds(selector(format!(
            "voice-tile-box-{}",
            DeviceId([100; 16]).hex()
        )))
        .expect("the first tile");
    assert_eq!(first.size, gpui::size(gpui::px(168.0), gpui::px(94.0)));
    let grid = cx.debug_bounds("voice-grid").expect("the grid");
    assert!(first.top() >= grid.top(), "{first:?} in {grid:?}");
    assert!(cx.debug_bounds("voice-grid-below-4").is_some());
    let last = selector(format!("voice-tile-box-{}", DeviceId([111; 16]).hex()));
    assert!(cx.debug_bounds(last).expect("it is drawn").bottom() > grid.bottom());
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    for _ in 0..11 {
        press(cx, "right");
    }
    let shown = cx.debug_bounds(last).expect("the last tile");
    assert!(
        shown.top() >= grid.top() && shown.bottom() <= grid.bottom(),
        "{shown:?} in {grid:?}"
    );
    for n in [
        "voice-grid-below-4",
        "voice-grid-below-2",
        "voice-grid-below-1",
    ] {
        assert!(cx.debug_bounds(n).is_none(), "nothing is below: {n}");
    }
    // The thumb went down with it, and one step up counts in the same draw.
    let thumb = cx.debug_bounds("voice-grid-thumb").expect("the thumb");
    // The grid's box has the ring's 2 px round its tiles.
    assert_eq!(grid.bottom() - thumb.bottom(), gpui::px(2.0));
    assert!(cx.debug_bounds("voice-grid-fade").is_none());
    for _ in 0..11 {
        press(cx, "left");
    }
    assert!(cx.debug_bounds("voice-grid-below-4").is_some());
    assert!(cx.debug_bounds("voice-grid-fade").is_some());
    let thumb = cx.debug_bounds("voice-grid-thumb").expect("the thumb");
    assert_eq!(thumb.top() - grid.top(), gpui::px(2.0));
    assert!(
        !names(cx).iter().any(|n| n.contains("more below")),
        "a screen reader has every tile"
    );
}

/// Back in the grid the tile that had the stage is in sight: by Escape, and by a click on it.
#[gpui::test]
fn leaving_the_focused_tile_keeps_the_selected_one_in_sight(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(12, &[]), 375.0, 600.0);
    let last = selector(format!("voice-tile-box-{}", DeviceId([111; 16]).hex()));
    let focus = stage_focus(cx);
    cx.update(|window, cx| window.focus(&focus, cx));
    for by_click in [false, true] {
        area(cx, |ui| {
            ui.selected = 11;
            ui.focused = voice::tiles(&ui.state, VOICE).last().cloned();
        });
        redraw(cx);
        assert!(cx.debug_bounds("voice-grid").is_none(), "the focus layout");
        if by_click {
            let at = cx.debug_bounds(last).expect("the focused tile").center();
            cx.simulate_click(at, gpui::Modifiers::default());
            cx.run_until_parked();
        } else {
            press(cx, "escape");
        }
        let grid = cx.debug_bounds("voice-grid").expect("the grid");
        let tile = cx.debug_bounds(last).expect("the tile");
        assert!(
            tile.top() >= grid.top() && tile.bottom() <= grid.bottom(),
            "click {by_click}: {tile:?} in {grid:?}"
        );
        // The grid goes back to its top for the next round.
        area(cx, |ui| ui.selected = 1);
        press(cx, "left");
    }
}

/// Every word that can stand in the call bar at once, at every width a stage can have: nothing slides off, Mute and
/// Leave are always there, and the words show whenever they fit.
#[gpui::test]
fn the_call_bar_never_slides_off(cx: &mut TestAppContext) {
    use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
    let long = "A window with a name far too long to be shown whole in the call bar";
    let cx = host(cx, state(3));
    let controls = [
        "voice-mute",
        "voice-deafen",
        "voice-camera",
        "voice-share",
        "voice-share-quality",
        "voice-stage-leave",
    ];
    // 236: the least window with the widest sidebar and a pane beside the stage.
    for stage_w in [
        236.0f32, 260.0, 300.0, 384.0, 439.0, 440.0, 600.0, 640.0, 719.0, 720.0, 760.0, 830.0,
        1010.0,
    ] {
        // The host draws the panel and the sidebar's rows in the 364 px beside the stage.
        cx.simulate_resize(gpui::size(gpui::px(stage_w + 364.0), gpui::px(600.0)));
        cx.update(|window, cx| voice::set_stage_width(voice::wid(window), stage_w, cx));
        for (own, moderated) in [
            (0, 0),
            (flags::SELF_MUTE, 0),
            (flags::SELF_MUTE | flags::SELF_DEAF, 0),
            (0, MUTED),
            (flags::SELF_MUTE | flags::SELF_DEAF, MUTED),
            (0, MUTED | DEAFENED),
        ] {
            for share in [None, Some("your screen"), Some(long)] {
                let mut s = (*state(3)).clone();
                s.voice.self_mute = own & flags::SELF_MUTE != 0;
                s.voice.self_deaf = own & flags::SELF_DEAF != 0;
                s.voice.share.screen = share.is_some();
                s.voice.call.community = Some(COMMUNITY);
                s.voice
                    .moderation
                    .insert(COMMUNITY, [(UserId([0; 16]), moderated)].into());
                area(cx, |ui| {
                    ui.state = Arc::new(s);
                    ui.share_name = share.map(Into::into);
                });
                redraw(cx);
                let case = format!("{stage_w} px, {own}, {moderated}, {share:?}");
                let bar = cx.debug_bounds("voice-call-bar").expect("the bar");
                assert_eq!(
                    f32::from(bar.size.width),
                    stage_w,
                    "{case}: the test's own window"
                );
                let drawn: Vec<_> = controls
                    .into_iter()
                    .filter_map(|c| cx.debug_bounds(c).map(|b| (c, b)))
                    .collect();
                assert_eq!(drawn[0].0, "voice-mute", "{case}");
                assert_eq!(drawn[drawn.len() - 1].0, "voice-stage-leave", "{case}");
                assert!(drawn[0].1.left() >= bar.left(), "{case}: {drawn:?}");
                assert!(drawn[drawn.len() - 1].1.right() <= bar.right(), "{case}");
                for pair in drawn.windows(2) {
                    assert!(pair[0].1.right() <= pair[1].1.left(), "{case}: {pair:?}");
                }
                if stage_w >= 384.0 {
                    let all = controls.len() - usize::from(share.is_none());
                    assert_eq!(drawn.len(), all, "{case}: every control");
                }
                // The words the bar has room for.
                let quiet = own == 0 && moderated == 0 && share.is_none();
                let word = cx.debug_bounds("voice-mute-word").is_some();
                if quiet || stage_w >= 1005.0 {
                    assert_eq!(word, stage_w >= 600.0, "{case}");
                }
            }
        }
    }
}

/// Tab goes through the stage's controls: the names it stops at, `n` stops from where the focus is.
fn tab_names(cx: &mut VisualTestContext, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            cx.update(|window, cx| window.focus_next(cx));
            redraw(cx);
            a11y_focused(cx).unwrap_or_default()
        })
        .collect()
}

/// The tiles are one stop, the selected one; the next is the call bar.
#[gpui::test]
fn tab_reaches_the_tiles_once(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    cx.update(|window, _| window.activate_window());
    let of = |cx: &mut VisualTestContext, i: u8| {
        let p = area(cx, |ui| {
            voice::name_of(&ui.state, Some(&channel()), UserId([i; 16]))
        });
        names(cx)
            .into_iter()
            .filter(|n| n.starts_with(&p))
            .collect::<Vec<_>>()
    };
    let tiles: Vec<String> = (1..4).flat_map(|i| of(cx, i)).collect();
    area(cx, |ui| ui.selected = 2);
    redraw(cx);
    let stops = tab_names(cx, 40);
    let mute = stops
        .iter()
        .position(|n| n == "Mute")
        .expect("the call bar");
    assert!(tiles.contains(&stops[mute - 1]), "{stops:?}");
    assert!(!tiles.contains(&stops[mute - 2]), "one stop: {stops:?}");
}

/// Enter gives a tile the stage and Enter again the grid; the tile keeps the focus. In between, Tab goes over the tile's
/// tools to the strip, one stop again.
#[gpui::test]
fn enter_focuses_a_tile_and_enter_again_returns(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    cx.update(|window, _| window.activate_window());
    let focus = stage_focus(cx);
    cx.update(|window, cx| window.focus(&focus, cx));
    press(cx, "right");
    redraw(cx);
    let tile = a11y_focused(cx).expect("a tile");
    press(cx, "enter");
    redraw(cx);
    let key = area(cx, |ui| ui.focused.clone()).expect("it has the stage");
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile), "in its new place");
    let next = tab_names(cx, 4);
    assert_eq!(next[..2], ["Grid", "full screen"], "{next:?}");
    assert_ne!(next[2], tile, "the strip: {next:?}");
    assert_eq!(next[3], "Mute", "one stop: {next:?}");
    // Into the strip and along it, then back to the main tile.
    let strip = area(cx, |ui| ui.strip_focus_handle().unwrap());
    cx.update(|window, cx| window.focus(&strip, cx));
    redraw(cx);
    assert_eq!(a11y_focused(cx).as_ref(), Some(&next[2]));
    for key in ["down", "up"] {
        press(cx, key);
        redraw(cx);
        assert_eq!(a11y_focused(cx).as_ref(), Some(&next[2]), "{key}: one row");
    }
    press(cx, "end");
    redraw(cx);
    let last = a11y_focused(cx).expect("the last tile");
    assert_ne!(last, next[2]);
    cx.update(|window, cx| window.focus(&focus, cx));
    redraw(cx);
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile));
    press(cx, "enter");
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.focused.clone()), None, "the grid");
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile));
    // Space is the same press.
    press(cx, "space");
    assert_eq!(area(cx, |ui| ui.focused.clone()), Some(key));
}

/// Escape leaves the full screen, then the focused tile; the focus stays on the same tile.
#[gpui::test]
fn escape_leaves_full_screen_then_the_focused_tile(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    cx.update(|window, _| window.activate_window());
    let focus = stage_focus(cx);
    cx.update(|window, cx| window.focus(&focus, cx));
    press(cx, "right");
    press(cx, "enter");
    redraw(cx);
    let tile = a11y_focused(cx).expect("the tile");
    let key = area(cx, |ui| ui.focused.clone()).unwrap();
    cx.update(|window, cx| voice::toggle_tile_fullscreen(key.clone(), window, cx));
    redraw(cx);
    press(cx, "escape");
    redraw(cx);
    let w = cx.update(|window, _| voice::wid(window));
    assert!(cx.update(|_, cx| voice::fullscreen_tile(w, cx)).is_none());
    assert_eq!(area(cx, |ui| ui.focused.clone()), Some(key));
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile));
    // From its Grid tool too.
    cx.update(|window, cx| window.focus_next(cx));
    redraw(cx);
    assert_eq!(a11y_focused(cx).as_deref(), Some("Grid"));
    press(cx, "escape");
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.focused.clone()), None);
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile));
}

/// Shift+F10 opens the selected tile's menu under it; Escape gives the focus back to the tile.
#[gpui::test]
fn shift_f10_on_a_tile_opens_its_menu_under_it(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    cx.update(|window, _| window.activate_window());
    let focus = stage_focus(cx);
    cx.update(|window, cx| window.focus(&focus, cx));
    press(cx, "right");
    redraw(cx);
    let tile = a11y_focused(cx).expect("a tile");
    let key = area(cx, |ui| voice::tiles(&ui.state, VOICE)[1].clone());
    press(cx, "shift-f10");
    redraw(cx);
    let open = area(cx, |ui| ui.menu.open.clone()).expect("the menu");
    let at = area(cx, |ui| ui.menu.bounds.borrow()[&key]);
    assert_eq!(open.key, key);
    assert!(open.at.y >= at.bottom(), "under the tile");
    press(cx, "escape");
    redraw(cx);
    assert!(area(cx, |ui| ui.menu.open.is_none()));
    assert_eq!(a11y_focused(cx).as_ref(), Some(&tile));
    // And from the film strip.
    press(cx, "enter");
    let strip = area(cx, |ui| ui.strip_focus_handle()).expect("the strip");
    cx.update(|window, cx| window.focus(&strip, cx));
    redraw(cx);
    let small = a11y_focused(cx).expect("a tile of the strip");
    assert_ne!(small, tile);
    press(cx, "shift-f10");
    redraw(cx);
    assert!(area(cx, |ui| ui.menu.open.is_some()));
    press(cx, "escape");
    redraw(cx);
    assert_eq!(a11y_focused(cx).as_ref(), Some(&small));
}

/// The tiles are a group of buttons; beside a focused tile the film strip is a group of its own.
#[gpui::test]
fn the_stage_s_groups_are_named(cx: &mut TestAppContext) {
    use gpui::accesskit::Role;
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    let nodes = |cx: &mut VisualTestContext| {
        names(cx);
        cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let of = |n: &gpui::accesskit::Node| (n.role(), n.label().unwrap_or("").to_owned());
            tree.nodes.iter().map(|(_, n)| of(n)).collect::<Vec<_>>()
        })
    };
    let group = |name: &str| (Role::Group, name.to_owned());
    let people = area(cx, |ui| {
        voice::people(&ui.state, &channel())
            .into_iter()
            .map(|p| p.name)
            .collect::<Vec<_>>()
    });
    let grid = nodes(cx);
    assert!(grid.contains(&group("tiles")), "{grid:?}");
    assert!(!grid.contains(&group("other tiles")));
    let tiles = |nodes: &[(Role, String)]| {
        let starts = |n: &String| people.iter().any(|p| n.starts_with(p.as_str()));
        nodes
            .iter()
            .filter(|(r, n)| *r == Role::Button && starts(n))
            .map(|(_, n)| n.clone())
            .collect::<Vec<_>>()
    };
    let all = tiles(&grid);
    let each = 2 * people.len();
    assert_eq!(all.len(), each, "a sidebar row and a tile each: {all:?}");
    area(cx, |ui| {
        ui.focused = voice::tiles(&ui.state, VOICE).first().cloned();
        ui.user_focused = true;
    });
    redraw(cx);
    let focus = nodes(cx);
    assert!(focus.contains(&group("other tiles")), "{focus:?}");
    assert_eq!(tiles(&focus).len(), each, "none is lost");
}

/// Someone who comes or goes does not move the selection to another person.
#[gpui::test]
fn the_selection_stays_with_its_tile(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[]), 907.0, 800.0);
    area(cx, |ui| ui.selected = 2);
    let key = area(cx, |ui| voice::tiles(&ui.state, VOICE)[2].clone());
    let mut s = (*sharing(4, &[1])).clone();
    s.voice.call.phase = CallPhase::In;
    cx.update(|window, cx| voice::sync(voice::wid(window), Arc::new(s), None, cx));
    let now = area(cx, |ui| voice::tiles(&ui.state, VOICE)[ui.selected].clone());
    assert_eq!(now, key);
}

/// The stage of `sharing(n, screens)` with the keyboard on tile `at`, and that tile's name.
fn keyboard_on<'a>(
    cx: &'a mut TestAppContext,
    (n, screens): (u8, &[u8]),
    at: usize,
    (stage_w, h): (f32, f32),
) -> (&'a mut VisualTestContext, String) {
    let cx = host_stage(cx, sharing(n, screens), stage_w, h);
    cx.update(|window, _| window.activate_window());
    let focus = stage_focus(cx);
    cx.update(|window, cx| window.focus(&focus, cx));
    for _ in 0..at {
        press(cx, "right");
        redraw(cx);
    }
    let name = a11y_focused(cx).expect("a tile");
    (cx, name)
}

fn sync_to(cx: &mut VisualTestContext, s: Arc<AppState>) {
    cx.update(|window, cx| voice::sync(voice::wid(window), s, None, cx));
    redraw(cx);
    redraw(cx);
}

/// `s` without the person `i`.
fn without(s: &AppState, i: u8) -> Arc<AppState> {
    let mut s = s.clone();
    let mut left = s.voice.participants(VOICE).to_vec();
    left.retain(|p| p.user_id != UserId([i; 16]));
    s.voice.place(VOICE, Some(VOICE.0), left);
    // A tile is a device of the call's group and of its room.
    let gone = DeviceId([100 + i; 16]);
    s.voice.call.roster.retain(|(_, d, _)| *d != gone);
    let left = |r: &SfuRemote| !matches!(r, SfuRemote::Device(d) if *d == gone);
    s.voice.sfu_remotes.retain(left);
    Arc::new(s)
}

/// A share that takes the stage by itself, and one that ends, leave the keyboard on the person it was on.
#[gpui::test]
fn a_share_that_starts_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
    let (cx, person) = keyboard_on(cx, (4, &[]), 2, (907.0, 800.0));
    let share = |i: u8| Some(DeviceId([100 + i; 16]));
    let main = |cx: &mut VisualTestContext| {
        area(cx, |ui| {
            ui.focused.as_ref().filter(|k| k.screen).map(|k| k.device)
        })
    };
    sync_to(cx, sharing(4, &[1]));
    assert_eq!(main(cx), share(1), "the picture changes");
    assert_eq!(a11y_focused(cx).as_ref(), Some(&person), "in the strip");
    // Another share takes it from the first.
    sync_to(cx, sharing(4, &[1, 3]));
    assert_eq!(main(cx), share(3));
    assert_eq!(a11y_focused(cx).as_ref(), Some(&person));
    sync_to(cx, sharing(4, &[]));
    assert_eq!(main(cx), None);
    assert_eq!(a11y_focused(cx).as_ref(), Some(&person), "in the grid");
    // With the keyboard on the call bar nothing is taken from it.
    let bar = cx.update(|_, cx| cx.focus_handle());
    cx.update(|window, cx| window.focus(&bar, cx));
    sync_to(cx, sharing(4, &[1]));
    assert!(cx.update(|window, _| bar.is_focused(window)));
}

/// The keyboard's tile stays in sight when the stage gets narrower or people come; the wheel may leave it.
#[gpui::test]
fn the_keyboard_s_tile_stays_in_sight(cx: &mut TestAppContext) {
    let (cx, _) = keyboard_on(cx, (12, &[]), 11, (907.0, 600.0));
    let last = selector(format!("voice-tile-box-{}", DeviceId([111; 16]).hex()));
    let seen = |cx: &mut VisualTestContext| {
        let grid = cx.debug_bounds("voice-grid").expect("the grid");
        let tile = cx.debug_bounds(last).expect("the tile");
        tile.top() >= grid.top() && tile.bottom() <= grid.bottom()
    };
    assert!(seen(cx));
    stage_width(cx, 375.0);
    assert!(seen(cx), "a narrower stage");
    // The wheel goes to the top; draws in which nothing changed leave it there.
    let at = cx.debug_bounds("voice-grid").expect("the grid").center();
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(2000.0))),
        ..gpui::ScrollEvent::default()
    });
    for _ in 0..3 {
        redraw(cx);
    }
    assert!(!seen(cx), "scrolled away by hand");
    sync_to(cx, sharing(14, &[]));
    assert!(seen(cx), "people came");
}

/// The same grid under the mouse: a clicked tile has the focus too, and nobody who comes undoes what the wheel did.
#[gpui::test]
fn who_clicked_and_scrolled_stays_where_they_are(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(12, &[]), 375.0, 600.0);
    cx.update(|window, _| window.activate_window());
    let first = selector(format!("voice-tile-box-{}", DeviceId([100; 16]).hex()));
    // Onto the stage, and back to the grid.
    for _ in 0..2 {
        let at = cx.debug_bounds(first).expect("the tile").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        stage_width(cx, 375.0);
    }
    assert_eq!(area(cx, |ui| ui.focused.clone()), None);
    let stage = stage_focus(cx);
    assert!(cx.update(|window, _| stage.is_focused(window)));
    let grid = cx.debug_bounds("voice-grid").expect("the grid");
    cx.simulate_event(gpui::ScrollEvent {
        position: grid.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-2000.0))),
        ..gpui::ScrollEvent::default()
    });
    redraw(cx);
    let top = |cx: &mut VisualTestContext| cx.debug_bounds(first).expect("the tile").top();
    let away = top(cx);
    assert!(away < grid.top(), "scrolled away by hand");
    sync_to(cx, sharing(14, &[]));
    assert_eq!(top(cx), away, "people came");
}

/// A press that comes after a share took the stage, and before that was drawn, has the last word on the focus.
#[gpui::test]
fn a_press_before_the_draw_wins(cx: &mut TestAppContext) {
    let (cx, person) = keyboard_on(cx, (4, &[]), 2, (907.0, 800.0));
    let other = area(cx, |ui| voice::tiles(&ui.state, VOICE)[3].clone());
    let at = selector(format!("voice-tile-box-{}", other.device.hex()));
    let at = cx.debug_bounds(at).expect("the tile").center();
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), sharing(4, &[1]), None, cx);
        let (button, modifiers) = (gpui::MouseButton::Left, gpui::Modifiers::none());
        let down = gpui::MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
        let up = gpui::MouseUpEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
        };
        window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
    });
    redraw(cx);
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.focused.clone()), Some(other.clone()));
    let on = a11y_focused(cx).expect("a tile");
    let name = person_name(cx, other.user.0[0]);
    assert!(on.starts_with(&name), "{on}, not {name}");
    assert_ne!(on, person);
}

/// The same in the film strip, when a tile before the keyboard's pushes it aside.
#[gpui::test]
fn the_keyboard_s_strip_tile_stays_in_sight(cx: &mut TestAppContext) {
    let cx = strip_of_nine(cx);
    cx.update(|window, _| window.activate_window());
    let strip = area(cx, |ui| ui.strip_focus_handle()).expect("the strip");
    cx.update(|window, cx| window.focus(&strip, cx));
    redraw(cx);
    for _ in 0..3 {
        press(cx, "right");
        redraw(cx);
    }
    let name = a11y_focused(cx).expect("a tile");
    let key = area(cx, |ui| voice::tiles(&ui.state, VOICE)[ui.selected].clone());
    // Three shares come before it.
    let mut more = (*state(10)).clone();
    more.voice.screen_streams = [1u8, 2, 3].map(|i| DeviceId([100 + i; 16])).into();
    area(cx, |ui| ui.user_focused = true);
    sync_to(cx, Arc::new(more));
    assert_eq!(a11y_focused(cx).as_ref(), Some(&name));
    let area_ = cx.debug_bounds("voice-film-strip").expect("the strip");
    let tile = selector(format!("voice-tile-box-{}", key.device.hex()));
    let tile = cx.debug_bounds(tile).expect("the tile");
    assert!(
        tile.left() >= area_.left() && tile.right() <= area_.right(),
        "{tile:?} in {area_:?}"
    );
}

/// A screen reader's press on a tile, or on a control of one, that is scrolled away does what the tile or the control
/// does, and nothing to what is drawn at its place.
#[gpui::test]
fn a_screen_reader_s_press_stays_on_its_tile(cx: &mut TestAppContext) {
    let mut s = (*sharing(12, &[])).clone();
    s.blocked.insert(UserId([10; 16]));
    let cx = host_stage(cx, Arc::new(s), 375.0, 600.0);
    let press_node = |cx: &mut VisualTestContext, name: &str| {
        a11y_nodes(cx);
        cx.update(|window, cx| {
            let tree = window.a11y_tree_update().expect("a tree");
            let node = tree.nodes.iter().rev();
            let node = node.clone().find(|(_, n)| n.label() == Some(name));
            let (id, _) = node.unwrap_or_else(|| panic!("{name} is in the tree"));
            window.a11y_action_for_test(
                gpui::accesskit::ActionRequest {
                    action: gpui::accesskit::Action::Click,
                    target_tree: gpui::accesskit::TreeId::ROOT,
                    target_node: *id,
                    data: None,
                },
                cx,
            );
        });
        redraw(cx);
    };
    let grid = cx.debug_bounds("voice-grid").expect("the grid");
    let last = selector(format!("voice-tile-box-{}", DeviceId([111; 16]).hex()));
    let last = cx.debug_bounds(last).expect("the last tile");
    assert!(last.center().y > grid.bottom(), "scrolled away");
    // The blocked person's own control first: it opens no tile.
    press_node(cx, "Mute for me");
    assert_eq!(area(cx, |ui| ui.focused.clone()), None);
    let name = person_name(cx, 11);
    let name = names(cx).into_iter().rfind(|n| n.starts_with(&name));
    press_node(cx, &name.expect("the last tile"));
    let focused = area(cx, |ui| ui.focused.clone()).expect("a tile took the stage");
    assert_eq!(focused.device, DeviceId([111; 16]));
    assert!(area(cx, |ui| ui.state.voice.call.phase != CallPhase::Idle));
}

/// The person under the keyboard leaves: the focus is on the tile that took the place, or on the last one.
#[gpui::test]
fn the_keyboard_goes_to_the_tile_that_took_the_place(cx: &mut TestAppContext) {
    let (cx, _) = keyboard_on(cx, (5, &[]), 2, (907.0, 800.0));
    let who = |cx: &mut VisualTestContext| {
        area(cx, |ui| voice::tiles(&ui.state, VOICE)[ui.selected].user)
    };
    let gone = who(cx).0[0];
    let next = area(cx, |ui| voice::tiles(&ui.state, VOICE)[3].clone());
    let s = without(&sharing(5, &[]), gone);
    sync_to(cx, s.clone());
    let name = person_name(cx, next.user.0[0]);
    let on = a11y_focused(cx).expect("a tile");
    assert!(on.starts_with(&name), "{on}, not {name}");
    // Now the last one goes.
    press(cx, "end");
    redraw(cx);
    let last = who(cx).0[0];
    sync_to(cx, without(&s, last));
    let left = area(cx, |ui| voice::tiles(&ui.state, VOICE).last().cloned()).unwrap();
    let name = person_name(cx, left.user.0[0]);
    let on = a11y_focused(cx).expect("a tile");
    assert!(on.starts_with(&name), "{on}, not {name}");
}

/// The last person leaves the film strip with the keyboard on them: it goes to the one who is last now, as in the grid.
#[gpui::test]
fn the_strip_s_last_person_leaves(cx: &mut TestAppContext) {
    let cx = strip_of_nine(cx);
    cx.update(|window, _| window.activate_window());
    let strip = area(cx, |ui| ui.strip_focus_handle()).expect("the strip");
    cx.update(|window, cx| window.focus(&strip, cx));
    redraw(cx);
    press(cx, "end");
    redraw(cx);
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    let [.., before, last] = tiles.as_slice() else {
        panic!("ten tiles")
    };
    sync_to(cx, without(&state(10), last.user.0[0]));
    assert!(cx.update(|window, _| strip.is_focused(window)));
    let name = person_name(cx, before.user.0[0]);
    let on = a11y_focused(cx).expect("a tile");
    assert!(on.starts_with(&name), "{on}, not {name}");
}

/// Home, End, Left and Right in the film strip stay in it: the main tile is a stop of its own.
#[gpui::test]
fn the_strip_s_keys_stay_in_the_strip(cx: &mut TestAppContext) {
    let cx = strip_of_nine(cx);
    cx.update(|window, _| window.activate_window());
    let strip = area(cx, |ui| ui.strip_focus_handle()).expect("the strip");
    let last = area(cx, |ui| voice::tiles(&ui.state, VOICE).len()) - 1;
    // The main tile first, then in the middle.
    for main in [0usize, 4] {
        area(cx, |ui| {
            ui.focused = Some(voice::tiles(&ui.state, VOICE)[main].clone())
        });
        redraw(cx);
        cx.update(|window, cx| window.focus(&strip, cx));
        redraw(cx);
        let first = usize::from(main == 0);
        for (key, at) in [
            ("end", last),
            ("home", first),
            ("left", first),
            ("right", first + 1),
        ] {
            press(cx, key);
            redraw(cx);
            assert_eq!(area(cx, |ui| ui.selected), at, "main {main}, {key}");
            assert!(cx.update(|window, _| strip.is_focused(window)), "{key}");
        }
        for _ in 0..3 {
            press(cx, "right");
            redraw(cx);
        }
        assert_eq!(area(cx, |ui| ui.selected), 5, "over the main tile");
    }
}

/// A call that ends while a tile fills the screen leaves nothing behind that takes the keyboard in the next one.
#[gpui::test]
fn the_next_call_does_not_take_the_keyboard(cx: &mut TestAppContext) {
    let cx = host_stage(cx, sharing(4, &[1]), 907.0, 800.0);
    cx.update(|window, _| window.activate_window());
    let key = area(cx, |ui| voice::tiles(&ui.state, VOICE)[0].clone());
    cx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
    redraw(cx);
    let mut over = (*sharing(4, &[])).clone();
    over.voice.call = Default::default();
    sync_to(cx, Arc::new(over));
    let typing = cx.update(|_, cx| cx.focus_handle());
    cx.update(|window, cx| window.focus(&typing, cx));
    sync_to(cx, sharing(4, &[]));
    assert!(cx.update(|window, _| typing.is_focused(window)));
}

/// The own tile says "muted" from the press on, before the call does.
#[gpui::test]
fn the_own_tile_says_muted_at_once(cx: &mut TestAppContext) {
    use dilla_client::features::voice::MicAsk;
    let cx = host_stage(cx, sharing(3, &[]), 907.0, 800.0);
    let own = area(cx, |ui| {
        voice::tiles(&ui.state, VOICE)
            .into_iter()
            .find(|k| Some(k.user) == ui.state.account.user_id)
            .expect("the own tile")
    });
    let own = person_name(cx, own.user.0[0]);
    let said = |cx: &mut VisualTestContext| {
        let muted = |n: &String| n.starts_with(&own) && n.contains("(you)") && n.contains("muted");
        names(cx).iter().filter(|n| muted(n)).count()
    };
    let before = said(cx);
    let open = MicAsk {
        muted: false,
        deafened: false,
        ptt_held: true,
    };
    let (ask, asks) = tokio::sync::watch::channel(open);
    cx.update(|window, cx| voice::follow_ask(voice::wid(window), asks, cx));
    ask.send_replace(MicAsk {
        muted: true,
        ..open
    });
    redraw(cx);
    assert!(said(cx) > before);
}

/// The call bar drops its keys, then its words, then its left block by the stage's own width; Leave keeps its word.
#[gpui::test]
fn the_call_bar_follows_the_stage_not_the_window(cx: &mut TestAppContext) {
    let cx = host_stage(cx, state(3), 938.0, 800.0);
    let mut drawn = |stage_w: f32| {
        stage_width(cx, stage_w);
        [
            "voice-mute-word",
            "voice-mute-keycap",
            "voice-bar-place",
            "voice-stage-leave-word",
            "voice-mute",
        ]
        .map(|s| cx.debug_bounds(s).is_some())
    };
    assert_eq!(drawn(938.0), [true, true, true, true, true]);
    assert_eq!(drawn(640.0), [true, false, true, true, true]);
    assert_eq!(drawn(599.0), [false, false, true, true, true]);
    assert_eq!(drawn(375.0), [false, false, false, true, true]);
}

/// #37 fix round 1: your own share without sound, in the film strip while another person's share has the focus (a
/// narrow tile): Add sound stays whole inside the tile, the words give way first.
#[gpui::test]
fn add_sound_stays_on_a_narrow_own_share_tile(cx: &mut TestAppContext) {
    let own_sharing = |screens: &[u8]| {
        let mut s = (*sharing(6, screens)).clone();
        s.voice.share.screen = true;
        Arc::new(s)
    };
    let cx = host(cx, own_sharing(&[]));
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    cx.update(|window, cx| voice::sync(voice::wid(window), own_sharing(&[1]), None, cx));
    for _ in 0..3 {
        redraw(cx);
    }
    assert!(
        area(cx, |ui| ui.focused.is_some()),
        "the other share took the focus"
    );
    let add = cx
        .debug_bounds("voice-tile-add-sound")
        .expect("the own share tile offers Add sound");
    const STRIP: [&str; 8] = [
        "voice-strip-tile-0",
        "voice-strip-tile-1",
        "voice-strip-tile-2",
        "voice-strip-tile-3",
        "voice-strip-tile-4",
        "voice-strip-tile-5",
        "voice-strip-tile-6",
        "voice-strip-tile-7",
    ];
    let tile = STRIP
        .iter()
        .filter_map(|id| cx.debug_bounds(id))
        .find(|t| t.contains(&add.origin))
        .expect("Add sound is on a film-strip tile");
    assert!(
        add.right() <= tile.right() && add.bottom() <= tile.bottom(),
        "Add sound ({add:?}) is whole inside its narrow tile ({tile:?})"
    );
}

/// #37 fix round 1 (keyboard first): Tab reaches the own share tile's Add sound, and Enter opens "Your share" (share
/// flow: its sound pills) without choosing the tile.
#[gpui::test]
fn tab_reaches_add_sound_and_enter_opens_the_chooser(cx: &mut TestAppContext) {
    let mut s = (*state(2)).clone();
    s.voice.share.screen = true;
    let cx = host(cx, Arc::new(s));
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    let tile_add = area(cx, |ui| ui.add_sound_focus().expect("the stage drew"));
    let stage = stage_focus(cx);
    cx.update(|window, cx| stage.focus(window, cx));
    let mut reached = false;
    for _ in 0..30 {
        // Tab is the app's `FocusNext` (screens::bind_keys), which the shell runs as `focus_next`; this test's host has
        // no shell, so it runs it itself.
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        if cx.update(|window, _| tile_add.is_focused(window)) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches Add sound");
    // The focused control draws once with its focus (its key listeners are a focused element's) before the key.
    redraw(cx);
    // A key press is its down and its up: a focused control's Enter clicks on the up (as a browser's button does).
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a key"),
    });
    cx.run_until_parked();
    assert_eq!(
        area(cx, |ui| ui.your_share),
        Some(voice::YourShareAt::Bar),
        "Enter opens Your share, where the sound is chosen"
    );
    assert_eq!(
        area(cx, |ui| ui.focused.clone()),
        None,
        "no tile was chosen"
    );
}

/// Package 8b (VoiceView.tsx `personMenu`, Signal §5.4): a right-click on another person's tile opens their menu (their
/// volume, Profile, Message, Mute for me, Copy username); Shift+F10 on the own tile opens yours (Mute, Deafen, Profile,
/// Move to the server's other voice channel with its head count, the AFK channel left out, and Leave voice). Escape closes.
#[gpui::test]
fn the_tile_menu_opens_with_the_person_s_items(cx: &mut TestAppContext) {
    let mut s = (*state(3)).clone();
    let mut other = channel();
    other.id = ChannelId([10; 16]);
    other.name = "Upstairs".into();
    s.channels.push(other);
    let cx = host(cx, in_midgard(Arc::new(s)));
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    let person1 = tiles
        .iter()
        .find(|k| !k.screen && k.device == DeviceId([101; 16]))
        .expect("person 1's tile");
    let bounds = area(cx, |ui| ui.menu.bounds.borrow().get(person1).copied())
        .expect("person 1's tile was laid out");
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: bounds.center(),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
    assert!(cx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx)));
    for item in [
        "menu-item-profile",
        "menu-item-message",
        "menu-item-mute-for-me",
        "menu-item-copy",
    ] {
        assert!(cx.debug_bounds(item).is_some(), "{item} is offered");
    }
    assert!(
        cx.debug_bounds("menu-item-leave").is_none(),
        "Leave voice is your own"
    );
    press(cx, "escape");
    assert!(!cx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx)));

    // Your own tile, from the keyboard.
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    cx.run_until_parked();
    // The right click chose the tile it was on.
    assert_eq!(
        tiles[area(cx, |ui| ui.selected)].device,
        DeviceId([101; 16])
    );
    press(cx, "home");
    assert_eq!(area(cx, |ui| ui.selected), 0, "the shared screen leads");
    press(cx, "right");
    assert_eq!(
        tiles[area(cx, |ui| ui.selected)].device,
        DeviceId([100; 16]),
        "the next tile is this device's own"
    );
    press(cx, "shift-f10");
    assert!(cx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx)));
    let upstairs: &'static str = format!("menu-item-move:{}", ChannelId([10; 16]).hex()).leak();
    for item in [
        "menu-item-mute",
        "menu-item-deafen",
        "menu-item-profile",
        upstairs,
        "menu-item-leave",
    ] {
        assert!(cx.debug_bounds(item).is_some(), "{item} is offered");
    }
    assert!(cx.debug_bounds("menu-item-mute-for-me").is_none());
}

/// Package 8c (CallTile.tsx `__tools`): the focused tile offers Grid, which goes back to the grid, and full screen; a
/// tile in the grid offers neither.
#[gpui::test]
fn the_focused_tile_offers_grid_and_full_screen(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    assert!(
        cx.debug_bounds("voice-tile-grid").is_none(),
        "the grid has no tools"
    );
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    press(cx, "enter");
    assert!(area(cx, |ui| ui.focused.is_some()));
    assert!(cx.debug_bounds("voice-tile-fullscreen").is_some());
    let grid = cx.debug_bounds("voice-tile-grid").expect("Grid").center();
    cx.simulate_click(grid, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(area(cx, |ui| ui.focused.clone()), None, "back to the grid");
}

/// Voice-2 (CallTile.tsx `toggleFullscreen`): the tile's full screen makes the window full screen with that tile alone
/// in it; Escape gives the stage back and the window leaves full screen. A window already full screen (the app's own full
/// screen, layout unchanged) stays so when the tile leaves.
#[gpui::test]
fn a_tile_s_full_screen_shows_only_it_and_escape_returns(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    press(cx, "enter");
    // The tool's action (this host's focused tile runs past the window's edge, so the action is taken directly).
    assert!(cx.debug_bounds("voice-tile-fullscreen").is_some());
    let key = area(cx, |ui| ui.focused.clone()).expect("a focused tile");
    let toggle = |cx: &mut VisualTestContext| {
        let key = key.clone();
        cx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
        cx.run_until_parked();
    };
    toggle(cx);
    let w = cx.update(|window, _| voice::wid(window));
    assert!(cx.update(|_, cx| voice::fullscreen_tile(w, cx)).is_some());
    assert!(
        cx.update(|window, _| window.is_fullscreen()),
        "the window went full screen for the tile"
    );
    press(cx, "escape");
    assert!(cx.update(|_, cx| voice::fullscreen_tile(w, cx)).is_none());
    assert!(
        !cx.update(|window, _| window.is_fullscreen()),
        "and back out"
    );

    // The app's own full screen first: the tile's leaves it as it was.
    cx.update(|window, _| window.toggle_fullscreen());
    toggle(cx);
    assert!(cx.update(|_, cx| voice::fullscreen_tile(w, cx)).is_some());
    press(cx, "escape");
    assert!(
        cx.update(|window, _| window.is_fullscreen()),
        "the app's full screen stays"
    );
}

/// Voice-2: a tile shown full screen whose client is released (sign-out, Forget) gives the window back out of full
/// screen, though nothing draws the stage any more.
#[gpui::test]
fn releasing_the_client_mid_full_screen_restores_the_window(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    press(cx, "enter");
    let key = area(cx, |ui| ui.focused.clone()).unwrap();
    cx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
    cx.run_until_parked();
    assert!(cx.update(|window, _| window.is_fullscreen()));
    // The area goes as a released client's does (no client in this host: the window's area is let go directly).
    let w = cx.update(|window, _| voice::wid(window));
    cx.update(|_, cx| voice::window_released_for_tests(w, cx));
    cx.run_until_parked();
    assert!(
        !cx.update(|window, _| window.is_fullscreen()),
        "the window is back"
    );
}

/// Voice-2 (Shell.tsx `onProfile`, ProfileCard `placement="below"`): the person menu's Profile opens the profile card
/// under the tile it was opened on, not the member list's.
#[gpui::test]
fn profile_opens_the_card_under_the_tile(cx: &mut TestAppContext) {
    let mut s = (*state(3)).clone();
    s.communities.push(dilla_client::state::Community {
        id: COMMUNITY,
        name: "Midgard".into(),
        owner: UserId([0; 16]),
        policy_version: 0,
    });
    let cx = host(cx, Arc::new(s));
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    let tile = area(cx, |ui| ui.menu.bounds.borrow().get(&tiles[1]).copied()).unwrap();
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: tile.center(),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
    let item = cx
        .debug_bounds("menu-item-profile")
        .expect("Profile")
        .center();
    cx.simulate_click(item, gpui::Modifiers::none());
    cx.run_until_parked();
    let card = cx.debug_bounds("voice-profile-card").expect("the card");
    let viewport = cx.update(|window, _| window.viewport_size());
    assert!(
        card.top() >= tile.bottom()
            || card.bottom() <= tile.top()
            || card.bottom() >= viewport.height - gpui::px(9.0),
        "beside the tile: {card:?} / {tile:?}"
    );
    // A press outside closes it.
    cx.simulate_mouse_down(
        gpui::point(gpui::px(4.0), gpui::px(4.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("voice-profile-card").is_none(),
        "a press outside closes it"
    );
}

/// Final review R4a (MemberCardHost.tsx `onAction`): the stage's profile card closes when its Message or Compare is
/// chosen, as every action closes it, and the DM opens.
#[gpui::test]
fn the_stage_s_profile_card_closes_on_message_and_compare(cx: &mut TestAppContext) {
    use dilla_client::state::dms::{DM_KIND_PAIR, DmState, DmSummary};
    use dilla_desktop::screens::dms::{self, Nav};
    const DM: ChannelId = ChannelId([5; 16]);
    let mut s = (*state(3)).clone();
    s.communities.push(dilla_client::state::Community {
        id: COMMUNITY,
        name: "Midgard".into(),
        owner: UserId([0; 16]),
        policy_version: 0,
    });
    s.dms = DmState {
        list: Some(vec![DmSummary {
            id: DM,
            kind: DM_KIND_PAIR,
            members: vec![UserId([0; 16]), UserId([1; 16])],
            deleted: Vec::new(),
            group: ChannelGroupState::Unsupported,
        }]),
        ..DmState::default()
    };
    let s = Arc::new(s);
    let cx = host(cx, s.clone());
    let went: Rc<std::cell::RefCell<Vec<Nav>>> = Rc::default();
    let log = went.clone();
    cx.update(|window, cx| {
        let w = voice::wid(window);
        dilla_desktop::screens::members::sync(
            w,
            &dilla_desktop::slots::SlotCx {
                state: s.clone(),
                community: Some(COMMUNITY),
                ..Default::default()
            },
            cx,
        );
        dms::set_navigator(w, Rc::new(move |nav, _, _| log.borrow_mut().push(nav)), cx);
    });
    let open_card = |cx: &mut VisualTestContext| {
        let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
        let person1 = tiles
            .iter()
            .find(|k| !k.screen && k.device == DeviceId([101; 16]))
            .cloned()
            .expect("person 1's tile");
        let tile = area(cx, |ui| ui.menu.bounds.borrow().get(&person1).copied()).unwrap();
        cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Right,
            position: tile.center(),
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        cx.run_until_parked();
        let item = cx
            .debug_bounds("menu-item-profile")
            .expect("Profile")
            .center();
        cx.simulate_click(item, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("voice-profile-card").is_some(), "the card");
    };
    open_card(cx);
    let message = cx
        .debug_bounds("profile-action-message")
        .expect("Message")
        .center();
    cx.simulate_click(message, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("voice-profile-card").is_none(),
        "Message closes the card"
    );
    assert_eq!(*went.borrow(), vec![Nav::Dm(DM)]);
    open_card(cx);
    let compare = cx
        .debug_bounds("profile-action-compare")
        .expect("Compare")
        .center();
    cx.simulate_click(compare, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("voice-profile-card").is_none(),
        "Compare closes the card"
    );
}

/// Package 8c (VoiceChannelRow.tsx): a bot in a voice channel's row says "playback only" after its name; a person does not.
#[gpui::test]
fn a_bot_s_voice_row_says_playback_only(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    assert!(cx.debug_bounds("voice-person-playback-only").is_none());
    let mut s = (*state(3)).clone();
    if let Some(m) = s.members.get_mut(&COMMUNITY) {
        m[2].kind = 1;
    }
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), Arc::new(s), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("voice-person-playback-only").is_some());
}

/// Jonas 2026-12-18 (the music Bot's tile): a call of four where nobody's frames were heard yet; user 2 is a
/// playback-only Bot, idle (it plays nothing), and user 3 a person who is silent. Neither speaks.
fn idle_bot_state() -> Arc<AppState> {
    let mut s = (*state(4)).clone();
    s.members.get_mut(&COMMUNITY).unwrap()[2].kind = 1;
    s.voice.speaking.clear();
    s.voice.verified_peers.remove(&DeviceId([102; 16]));
    s.voice.verified_peers.remove(&DeviceId([103; 16]));
    Arc::new(s)
}

/// Jonas 2026-12-18: an idle playback-only Bot is silent by design, so its tile says no "not heard yet"; a person who
/// is silent still does.
#[gpui::test]
fn an_idle_playback_only_bot_s_tile_says_no_not_heard_yet(cx: &mut TestAppContext) {
    let cx = host(cx, idle_bot_state());
    let bot = DeviceId([102; 16]).hex();
    let person = DeviceId([103; 16]).hex();
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-state-{bot}")))
            .is_none(),
        "the idle Bot's tile has no state word"
    );
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-state-{person}")))
            .is_some(),
        "a silent person's tile still says not heard yet"
    );
}

/// Final review of #286: only an idle Bot is silent by design. While it plays (a track, not paused) and its frames are
/// not heard, its tile warns as anyone's does; paused, it is idle again.
#[gpui::test]
fn a_playing_bot_s_unheard_tile_still_says_not_heard_yet(cx: &mut TestAppContext) {
    use dilla_client::state::bot_admin::{MusicSnapshot, MusicState, MusicTrack, Repeat};
    let playing = |paused: bool| {
        let mut s = (*idle_bot_state()).clone();
        s.bot_admin.music.insert(
            VOICE,
            MusicState::Available(MusicSnapshot {
                revision: 1,
                track: Some(MusicTrack {
                    id: "t".into(),
                    title: "Track".into(),
                    artist: "Artist".into(),
                    album: None,
                    duration_ms: 60_000,
                    requester: None,
                }),
                queue: Vec::new(),
                queue_total: None,
                position_ms: 0,
                volume: 75,
                paused,
                shuffle: false,
                repeat: Repeat::Off,
                can_control: false,
                clock: None,
            }),
        );
        Arc::new(s)
    };
    let cx = host(cx, playing(false));
    let bot = selector(format!("voice-tile-state-{}", DeviceId([102; 16]).hex()));
    assert!(cx.debug_bounds(bot).is_some(), "playing, unheard: warned");
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), playing(true), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(bot).is_none(), "paused: idle, no word");
}

/// Jonas 2026-12-18: a Bot's tile carries the sidebar's "playback only" tag; a person's tile does not.
#[gpui::test]
fn a_bot_s_tile_carries_the_playback_only_tag(cx: &mut TestAppContext) {
    let cx = host(cx, idle_bot_state());
    let bot = DeviceId([102; 16]).hex();
    let person = DeviceId([103; 16]).hex();
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-playback-only-{bot}")))
            .is_some()
    );
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-playback-only-{person}")))
            .is_none()
    );
}

/// The colour (hue, saturation, lightness) of the largest solid quad painted inside the element `at`. Its alpha is left
/// out: a stage tile fades in as it first draws.
fn fill_inside(cx: &mut VisualTestContext, at: &'static str) -> (f32, f32, f32) {
    let bounds = cx.debug_bounds(at).unwrap_or_else(|| panic!("{at} drew"));
    cx.update(|window, _| {
        let scale = window.painted_scale_factor();
        window
            .painted_quads()
            .iter()
            .filter_map(|q| {
                let b = q.bounds;
                let (x, y) = (b.origin.x.0 / scale, b.origin.y.0 / scale);
                let (w, h) = (b.size.width.0 / scale, b.size.height.0 / scale);
                let inside = x >= f32::from(bounds.left()) - 0.5
                    && y >= f32::from(bounds.top()) - 0.5
                    && x + w <= f32::from(bounds.right()) + 0.5
                    && y + h <= f32::from(bounds.bottom()) + 0.5;
                let fill = q.background.as_solid().map(|c| (c.h, c.s, c.l))?;
                inside.then_some((w * h, fill))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, fill)| fill)
            .unwrap_or_else(|| {
                panic!(
                    "{at} at {bounds:?} has a filled quad; scale {scale}; quads {:?}",
                    window
                        .painted_quads()
                        .iter()
                        .map(|q| (q.bounds, q.background.as_solid()))
                        .collect::<Vec<_>>()
                )
            })
    })
}

/// Jonas 2026-12-18 ("blue in the sidebar, purple on the tile"): a Bot's tile avatar has its sidebar avatar's colour.
#[gpui::test]
fn a_bot_s_tile_avatar_has_its_sidebar_colour(cx: &mut TestAppContext) {
    let cx = host(cx, idle_bot_state());
    let user = UserId([2; 16]).hex();
    let device = DeviceId([102; 16]).hex();
    let sidebar = fill_inside(cx, selector(format!("voice-person-avatar-{user}")));
    let tile = fill_inside(cx, selector(format!("voice-tile-face-{device}")));
    assert_eq!(tile, sidebar);
    // A person's tile keeps their own colour, so the comparison can fail.
    let person = fill_inside(
        cx,
        selector(format!("voice-tile-face-{}", DeviceId([103; 16]).hex())),
    );
    assert_ne!(person, sidebar);
}

/// Package 8c (UserPanel.tsx `ptt`): in push-to-talk mode the mute button carries the PTT tag; otherwise it has none.
#[gpui::test]
fn the_user_panel_tags_push_to_talk(cx: &mut TestAppContext) {
    use dilla_desktop::screens::user_panel::{PanelHandlers, PanelModel, render};
    struct Panel(Option<bool>);
    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let handlers = PanelHandlers {
                on_mute: Rc::new(|_, _| {}),
                on_deafen: Rc::new(|_, _| {}),
                on_status_open: Rc::new(|_, _, _| {}),
                on_status_pick: Rc::new(|_, _, _| {}),
            };
            div().size_full().child(render(
                &PanelModel {
                    name: "Ada",
                    choice: dilla_client::state::profile::PresenceChoice::Online,
                    shown: dilla_client::state::profile::PresenceChoice::Online,
                    status_msg: "",
                    status_menu_open: false,
                    in_room: None,
                    muted: false,
                    deafened: false,
                    locked: (false, false),
                    ptt: self.0,
                    speaking: false,
                    picture: None,
                },
                &handlers,
            ))
        }
    }
    let (_, vcx) = cx.add_window_view(|_, _| Panel(Some(false)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("user-panel-ptt").is_some());
    let (_, vcx) = cx.add_window_view(|_, _| Panel(None));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("user-panel-ptt").is_none());
}

/// UserPanel.tsx `status`: a click on the avatar and name block opens the status menu above it, with every status; choosing
/// one hands it to the shell and closes the menu.
#[gpui::test]
fn the_user_panel_opens_the_status_menu_and_picks_a_status(cx: &mut TestAppContext) {
    use dilla_client::state::profile::PresenceChoice;
    use dilla_desktop::screens::user_panel::{PanelHandlers, PanelModel, render};
    use std::cell::RefCell;
    #[derive(Default)]
    struct Seen {
        open: bool,
        picked: Vec<PresenceChoice>,
    }
    struct Panel(Rc<RefCell<Seen>>);
    impl Render for Panel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (open, pick) = (self.0.clone(), self.0.clone());
            let entity = cx.entity().downgrade();
            let entity2 = entity.clone();
            let handlers = PanelHandlers {
                on_mute: Rc::new(|_, _| {}),
                on_deafen: Rc::new(|_, _| {}),
                on_status_open: Rc::new(move |o, _, cx| {
                    open.borrow_mut().open = o;
                    let _ = entity.update(cx, |_, cx| cx.notify());
                }),
                on_status_pick: Rc::new(move |c, _, cx| {
                    pick.borrow_mut().picked.push(c);
                    let _ = entity2.update(cx, |_, cx| cx.notify());
                }),
            };
            let seen = self.0.borrow();
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_end()
                .child(render(
                    &PanelModel {
                        name: "Ada",
                        choice: PresenceChoice::Idle,
                        shown: PresenceChoice::Idle,
                        status_msg: "",
                        status_menu_open: seen.open,
                        in_room: None,
                        muted: false,
                        deafened: false,
                        locked: (false, false),
                        ptt: None,
                        speaking: false,
                        picture: None,
                    },
                    &handlers,
                ))
        }
    }
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (_, vcx) = cx.add_window_view({
        let seen = seen.clone();
        move |_, _| Panel(seen)
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("menu-item-dnd").is_none());
    let block = vcx
        .debug_bounds("user-panel-status")
        .expect("the status block");
    vcx.simulate_click(block.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(seen.borrow().open, "the click opens the menu");
    for id in [
        "menu-item-online",
        "menu-item-idle",
        "menu-item-dnd",
        "menu-item-invisible",
    ] {
        let item = vcx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("the {id} item"));
        assert!(
            item.bottom() <= block.top(),
            "the menu opens above the block"
        );
    }
    let dnd = vcx.debug_bounds("menu-item-dnd").unwrap();
    vcx.simulate_click(dnd.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(seen.borrow().picked, [PresenceChoice::Dnd]);
    assert!(!seen.borrow().open, "choosing closes the menu");
}

/// Opens the user settings over `s` in a window of its own, with the routes it asks for.
fn open_settings(
    cx: &mut TestAppContext,
    s: Arc<AppState>,
) -> (
    &mut VisualTestContext,
    Rc<std::cell::RefCell<Vec<dilla_desktop::router::Route>>>,
) {
    use dilla_desktop::screens::settings_host::{SettingsEvent, UserSettingsHost};
    let ctx = dilla_desktop::slots::SlotCx {
        state: s,
        ..dilla_desktop::slots::SlotCx::default()
    };
    let (host, vcx) = cx.add_window_view(|_, cx| UserSettingsHost::new(None, None, ctx, cx));
    let routes = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = routes.clone();
    vcx.update(|_, cx| {
        cx.subscribe(&host, move |_, e: &SettingsEvent, _| {
            let SettingsEvent::Navigate(route) = e;
            log.borrow_mut().push(route.clone());
        })
        .detach();
    });
    vcx.run_until_parked();
    (vcx, routes)
}

/// Package 8c (Shell.tsx `settingsActivity`): while this device is in a call, Settings offers Return to call, which goes to
/// the call's channel; out of a call it is not there.
#[gpui::test]
fn settings_offer_return_to_call(cx: &mut TestAppContext) {
    use dilla_desktop::router::Route;
    cx.update(dilla_desktop::install);
    let (vcx, _) = open_settings(cx, Arc::new(AppState::default()));
    assert!(vcx.debug_bounds("settings-return-call").is_none());
    let (vcx, routes) = open_settings(cx, state(3));
    let back = vcx
        .debug_bounds("settings-return-call")
        .expect("Return to call")
        .center();
    vcx.simulate_click(back, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        routes.borrow().last(),
        Some(&Route::Channel {
            community: COMMUNITY,
            channel: Some(VOICE)
        })
    );
}

/// Package 8b: the person's volume reads as call/volume.ts does (100 when absent or not a volume), and the rooms a move
/// can go to are the server's other voice channels, the AFK channel and the current one left out, with their head count.
#[test]
fn the_menu_reads_volumes_and_rooms_as_the_web() {
    use dilla_client::features::voice_prefs::values::VoiceValues;
    let bob = UserId([1; 16]);
    let mut v = VoiceValues::default();
    assert_eq!(voice::menu::volume_of(&v, bob, false), 100);
    v.volumes.insert(bob.hex(), 50);
    v.stream_volumes.insert(bob.hex(), 0);
    assert_eq!(voice::menu::volume_of(&v, bob, false), 50);
    assert_eq!(voice::menu::volume_of(&v, bob, true), 0);
    v.volumes.insert(bob.hex(), 210);
    assert_eq!(
        voice::menu::volume_of(&v, bob, false),
        100,
        "not a volume: over 200"
    );

    let mut s = (*state(3)).clone();
    let mut up = channel();
    up.id = ChannelId([10; 16]);
    up.name = "Upstairs".into();
    let mut text = channel();
    text.id = ChannelId([11; 16]);
    text.kind = 0;
    s.channels.push(up);
    s.channels.push(text);
    let rooms = voice::menu::rooms(&s, &channel());
    assert_eq!(rooms, vec![(ChannelId([10; 16]), "Upstairs".to_owned(), 0)]);
}

/// The role the viewer of [`moderating`] holds.
const MODS: [u8; 16] = [0xcd; 16];

/// Batch 4, Task 14: the viewer (user 0) holds the role "mods" (position 5), which gives `mute` and `move` in the whole
/// server, and outranks everyone listed; the owner is someone else. `bot` makes user 1 a managed Bot. The roles, the
/// viewer's own and the overwrites (none) are read, so the menu resolves the viewer's bits in each channel.
fn moderating(mute: bool, mv: bool, bot: bool) -> Arc<AppState> {
    use dilla_client::features::roles::perm;
    use dilla_client::state::roles::RoleSummary;
    let mut s = (*state(3)).clone();
    s.communities.push(dilla_client::state::Community {
        id: COMMUNITY,
        name: "Home".into(),
        owner: UserId([9; 16]),
        policy_version: 0,
    });
    let everyone = [0xab; 16];
    let role = |id, name: &str, position, allow| RoleSummary {
        id,
        name: name.into(),
        color: 0,
        position,
        hoist: false,
        mentionable: false,
        allow,
        deny: 0,
        members: 0,
    };
    let held = if mute { perm::MUTE_MEMBERS } else { 0 } | if mv { perm::MOVE_MEMBERS } else { 0 };
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            role(
                everyone,
                "@everyone",
                0,
                perm::VIEW_CHANNEL | perm::CONNECT | perm::SPEAK,
            ),
            role(MODS, "mods", 5, held),
        ],
    );
    s.roles.overwrites.entry(COMMUNITY).or_default();
    s.members.get_mut(&COMMUNITY).unwrap()[0].role_ids = vec![MODS];
    s.roles.access.insert(
        COMMUNITY,
        dilla_client::state::roles::CommunityAccess {
            top: 5,
            loaded: true,
            mute_members: mute,
            move_members: mv,
            everyone_id: Some(everyone),
            ..Default::default()
        },
    );
    if bot {
        s.members.get_mut(&COMMUNITY).unwrap()[1].kind = 1;
    }
    let mut other = channel();
    other.id = ChannelId([10; 16]);
    other.name = "Upstairs".into();
    s.channels.push(other);
    Arc::new(s)
}

/// `s` with the server of its channel, which the viewer owns: a person's card and their username are read from it.
fn in_midgard(s: Arc<AppState>) -> Arc<AppState> {
    let mut s = (*s).clone();
    s.communities.push(dilla_client::state::Community {
        id: COMMUNITY,
        name: "Midgard".into(),
        owner: UserId([0; 16]),
        policy_version: 0,
    });
    Arc::new(s)
}

/// Opens person 1's menu by a right-click on their tile.
fn open_person_menu(cx: &mut VisualTestContext) {
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    let person1 = tiles
        .iter()
        .find(|k| !k.screen && k.device == DeviceId([101; 16]))
        .expect("person 1's tile");
    let bounds = area(cx, |ui| ui.menu.bounds.borrow().get(person1).copied())
        .expect("person 1's tile was laid out");
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: bounds.center(),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
    assert!(cx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx)));
}

/// Task 14: another person's tile offers server mute and deafen with `mute_members`, and Move to and Disconnect with
/// `move_members`, each with the rank; with neither permission nothing of it shows. A managed Bot is offered everything but
/// Move (R21); a server mute that holds is offered as its undo.
#[gpui::test]
fn menu_offers_moderation_only_with_the_permission_and_rank(cx: &mut TestAppContext) {
    let upstairs: &'static str = format!("menu-item-mod-move:{}", ChannelId([10; 16]).hex()).leak();
    // No permission: nothing.
    let vcx = host(cx, moderating(false, false, false));
    open_person_menu(vcx);
    for item in [
        "menu-item-server-mute",
        "menu-item-server-deafen",
        "menu-item-disconnect",
        upstairs,
    ] {
        assert!(
            vcx.debug_bounds(item).is_none(),
            "{item} needs a permission"
        );
    }
    assert!(
        vcx.debug_bounds("menu-item-block").is_some(),
        "T15's item stays"
    );
    press(vcx, "escape");
    // Mute members only.
    let vcx = host(cx, moderating(true, false, false));
    open_person_menu(vcx);
    assert!(vcx.debug_bounds("menu-item-server-mute").is_some());
    assert!(vcx.debug_bounds("menu-item-server-deafen").is_some());
    assert!(vcx.debug_bounds("menu-item-disconnect").is_none());
    assert!(vcx.debug_bounds(upstairs).is_none());
    press(vcx, "escape");
    // Move members only.
    let vcx = host(cx, moderating(false, true, false));
    open_person_menu(vcx);
    assert!(vcx.debug_bounds("menu-item-server-mute").is_none());
    assert!(vcx.debug_bounds("menu-item-disconnect").is_some());
    assert!(vcx.debug_bounds(upstairs).is_some());
    press(vcx, "escape");
    // The Bot: no Move, the rest stays.
    let vcx = host(cx, moderating(true, true, true));
    open_person_menu(vcx);
    assert!(vcx.debug_bounds("menu-item-server-mute").is_some());
    assert!(vcx.debug_bounds("menu-item-disconnect").is_some());
    assert!(
        vcx.debug_bounds(upstairs).is_none(),
        "the Bot is not movable"
    );
    press(vcx, "escape");
    // A held server mute is offered as its undo.
    let mut s = (*moderating(true, true, false)).clone();
    s.voice
        .moderation
        .insert(COMMUNITY, [(UserId([1; 16]), 1)].into());
    let vcx = host(cx, Arc::new(s));
    open_person_menu(vcx);
    assert!(vcx.debug_bounds("menu-item-server-unmute").is_some());
    assert!(vcx.debug_bounds("menu-item-server-mute").is_none());
    assert!(vcx.debug_bounds("menu-item-server-deafen").is_some());
    press(vcx, "escape");
    // Honest labels Task 9: each channel decides, as on the instance. The Lounge, where person 1 sits, denies the role
    // `mute_members`, and Upstairs denies it `move_members`: no server mute or deafen, no Move to Upstairs, and
    // Disconnect, which is the Lounge's to decide, stays.
    use dilla_client::features::roles::perm;
    use dilla_client::state::roles::OverwriteSummary;
    let ow = |allow, deny| {
        vec![OverwriteSummary {
            kind: 0,
            target_id: MODS,
            allow,
            deny,
        }]
    };
    let mut s = (*moderating(true, true, false)).clone();
    let overwrites = s.roles.overwrites.entry(COMMUNITY).or_default();
    overwrites.insert(VOICE, ow(0, perm::MUTE_MEMBERS));
    overwrites.insert(ChannelId([10; 16]), ow(0, perm::MOVE_MEMBERS));
    let vcx = host(cx, Arc::new(s));
    open_person_menu(vcx);
    assert!(vcx.debug_bounds("menu-item-server-mute").is_none());
    assert!(vcx.debug_bounds("menu-item-server-deafen").is_none());
    assert!(vcx.debug_bounds("menu-item-disconnect").is_some());
    assert!(
        vcx.debug_bounds(upstairs).is_none(),
        "Upstairs denies the move"
    );
    press(vcx, "escape");
    // The role holds neither in the server; the Lounge allows it both. Disconnect is offered there, and no Move to
    // Upstairs, which allows nothing. Server mute is not: the mute follows the person into every channel, so a
    // channel's allow never gives it.
    let mut s = (*moderating(false, false, false)).clone();
    s.roles
        .overwrites
        .entry(COMMUNITY)
        .or_default()
        .insert(VOICE, ow(perm::MUTE_MEMBERS | perm::MOVE_MEMBERS, 0));
    let vcx = host(cx, Arc::new(s));
    open_person_menu(vcx);
    assert!(
        vcx.debug_bounds("menu-item-server-mute").is_none(),
        "a channel's allow gives no server mute"
    );
    assert!(vcx.debug_bounds("menu-item-server-deafen").is_none());
    assert!(vcx.debug_bounds("menu-item-disconnect").is_some());
    assert!(
        vcx.debug_bounds(upstairs).is_none(),
        "Upstairs does not allow the move"
    );
}

/// Task 14: the people list and the tile caption mark a moderator's mute or deafen in the danger colour with its own words.
#[test]
fn the_markers_name_a_moderator_s_mute_and_deafen() {
    use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
    let label = |moderated| {
        let mut p = voice::people(&state(2), &channel()).remove(1);
        (p.muted, p.deafened, p.moderated) = (true, true, moderated);
        voice::person_state_label(&p).replacen(&p.name, "Bo", 1)
    };
    assert_eq!(label(0), "Bo, muted, deafened");
    assert_eq!(label(MUTED), "Bo, muted by a moderator, deafened");
    assert_eq!(label(MUTED | DEAFENED), "Bo, deafened by a moderator");
}

fn toast_in_vcx(cx: &mut VisualTestContext, id: WindowId) -> Option<String> {
    cx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx))
        .map(|t| t.to_string())
}

/// Task 14: while a moderator muted this user the microphone key and button change nothing and say why; so does the
/// speaker while a moderator deafened them.
#[gpui::test]
fn a_moderator_muted_members_mic_is_locked_and_says_why(cx: &mut TestAppContext) {
    let locked = |bits: u8| {
        let mut s = (*state(3)).clone();
        s.voice.call.community = Some(COMMUNITY);
        s.voice.call.channel = Some(VOICE);
        s.voice
            .moderation
            .insert(COMMUNITY, [(UserId([0; 16]), bits)].into());
        Arc::new(s)
    };
    let vcx = host(cx, locked(1));
    let w = vcx.update(|window, _| voice::wid(window));
    assert_eq!(vcx.update(|_, cx| voice::own_locked(w, cx)), (true, false));
    // The shell's buttons: a locked microphone is refused and says why; the speaker, not locked, is left to the shell.
    let state = vcx.update(|_, cx| voice::ui_mut(w, cx).state.clone());
    assert!(vcx.update(|_, cx| voice::say_if_locked(&state, false, w, cx)));
    assert_eq!(
        toast_in_vcx(vcx, w).as_deref(),
        Some("Muted by a moderator"),
        "a press on the locked microphone says why"
    );
    assert!(!vcx.update(|_, cx| voice::say_if_locked(&state, true, w, cx)));
    // The key and the call bar: the toggle never runs while locked; an `E_MODERATOR_MUTED` answer is refused too.
    use std::cell::Cell;
    let ran = Cell::new(0);
    let ok = || {
        ran.set(ran.get() + 1);
        Ok(())
    };
    assert!(voice::mic_press(true, ok), "locked: refused");
    assert_eq!(ran.get(), 0, "the toggle did not run while locked");
    assert!(!voice::mic_press(false, ok), "not locked: it ran");
    assert_eq!(ran.get(), 1);
    assert!(voice::mic_press(false, || Err(
        dilla_client::ClientError::Sync("E_MODERATOR_MUTED".into())
    )));
    assert!(!voice::mic_press(false, || Err(
        dilla_client::ClientError::Sync("E_OTHER".into())
    )));
    // The labels of the bar's and the panel's buttons.
    assert_eq!(
        dilla_desktop::strings::t(voice::mic_word(false, true)),
        "Muted by a moderator"
    );
    assert_eq!(
        dilla_desktop::strings::t(voice::mic_word(true, false)),
        "Unmute"
    );
    assert_eq!(
        dilla_desktop::strings::t(voice::speaker_word(false, true)),
        "Deafened by a moderator"
    );
    let panel = |locked| dilla_desktop::screens::user_panel::toggle_label("voice.mute", locked);
    assert_eq!(panel(Some("voiceMod.mutedMarker")), "voiceMod.mutedMarker");
    assert_eq!(panel(None), "voice.mute");

    let vcx = host(cx, locked(2));
    let w = vcx.update(|window, _| voice::wid(window));
    assert_eq!(vcx.update(|_, cx| voice::own_locked(w, cx)), (true, true));
    let ran = Cell::new(0);
    assert!(voice::speaker_press(true, || ran.set(1)));
    assert_eq!(
        ran.get(),
        0,
        "the speaker's toggle did not run while locked"
    );
    assert!(!voice::speaker_press(false, || ran.set(1)));
    assert_eq!(ran.get(), 1);
    vcx.update(|_, cx| voice::toggle_deafen_in(w, cx));
    assert_eq!(
        toast_in_vcx(vcx, w).as_deref(),
        Some("Deafened by a moderator")
    );
}

/// R26: Move to… lists the community's AFK channel (the instance marks the member away), not the channel they are in; a
/// person's own move list still leaves the AFK channel out.
#[gpui::test]
fn move_to_lists_the_afk_channel(cx: &mut TestAppContext) {
    let mut s = (*moderating(false, true, false)).clone();
    let mut afk = channel();
    afk.id = ChannelId([12; 16]);
    afk.name = "AFK".into();
    s.channels.push(afk);
    s.ring.afk.insert(
        COMMUNITY,
        dilla_client::state::ring::AfkSnapshot {
            channel: Some(ChannelId([12; 16])),
            ..Default::default()
        },
    );
    let vcx = host(cx, Arc::new(s.clone()));
    open_person_menu(vcx);
    let afk_item: &'static str = format!("menu-item-mod-move:{}", ChannelId([12; 16]).hex()).leak();
    assert!(vcx.debug_bounds(afk_item).is_some(), "AFK is a destination");
    let here: &'static str = format!("menu-item-mod-move:{}", VOICE.hex()).leak();
    assert!(
        vcx.debug_bounds(here).is_none(),
        "not the channel they are in"
    );
    let own = voice::menu::rooms(&s, &channel());
    assert!(own.iter().all(|(id, _, _)| *id != ChannelId([12; 16])));
}

/// Task 14: after a moderator moved this device the stage says where (reason 4, `voiceMod.moved` with the room), and after
/// a moderator cut it from the call (reason 5) `voiceMod.disconnected`.
#[test]
fn the_stage_says_a_moderator_moved_you() {
    use dilla_client::state::ring::{AfkNotice, AfkSnapshot};
    let mut s = (*state(3)).clone();
    let mut up = channel();
    up.id = ChannelId([10; 16]);
    up.name = "Upstairs".into();
    s.channels.push(up);
    s.ring.afk.insert(
        COMMUNITY,
        AfkSnapshot {
            channel: None,
            pending: true,
            pending_reason: 4,
            moved_to: Some(ChannelId([10; 16])),
            seq: 1,
            ..Default::default()
        },
    );
    s.ring.afk_notice = Some(AfkNotice {
        community: COMMUNITY,
        channel: None,
        reason: 4,
        seq: 1,
    });
    let moved = voice::stage_notice(&s, &channel()).expect("the move");
    assert_eq!(moved.text, "A moderator moved you to Upstairs.");
    assert_eq!(moved.id, "voice-afk-moved");
    s.ring.afk_notice = Some(AfkNotice {
        community: COMMUNITY,
        channel: None,
        reason: 5,
        seq: 2,
    });
    let cut = voice::stage_notice(&s, &channel()).expect("the cut");
    assert_eq!(cut.text, "A moderator disconnected you.");
}

const DM: ChannelId = ChannelId([7; 16]);

/// The DM between the viewer (user 0, "Alice") and Bob (user 1), as the shell hands it to the voice area.
fn dm_channel() -> Channel {
    Channel {
        id: DM,
        community_id: CommunityId([0; 16]),
        kind: 0,
        name: "Bob".into(),
        ..channel()
    }
}

/// Alice and Bob in their DM's call; Bob shares his screen.
fn dm_state() -> Arc<AppState> {
    let mut s = (*state(2)).clone();
    s.voice.place(
        DM,
        Some(DM.0),
        vec![
            VoiceParticipant {
                user_id: UserId([0; 16]),
                device_id: DeviceId([100; 16]),
                flags: flags::IN_CALL,
                own: true,
            },
            VoiceParticipant {
                user_id: UserId([1; 16]),
                device_id: DeviceId([101; 16]),
                flags: flags::IN_CALL | flags::SCREEN,
                own: false,
            },
        ],
    );
    s.voice.speaking.clear();
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(DM),
        community: None,
        call_id: Some(DM.0),
        ..OwnCall::default()
    };
    // Bob is in the call group, the room and heard, with his screen (a stage tile is a device of the call).
    s.voice.call.roster = vec![(UserId([1; 16]), DeviceId([101; 16]), 1)];
    s.voice.sfu_remotes = vec![SfuRemote::Device(DeviceId([101; 16]))];
    s.voice.verified_peers = [DeviceId([101; 16])].into_iter().collect();
    s.voice.screen_streams = [DeviceId([101; 16])].into_iter().collect();
    Arc::new(s)
}

/// A debug selector built at run time (GPUI looks selectors up by `&'static str`); a test leaks a few bytes.
fn selector(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// A DM conversation's column: the call box over the log.
struct DmHost;

impl Render for DmHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dm = dm_channel();
        div().size_full().flex().flex_col().child(
            div()
                .debug_selector(|| "dm-main".to_owned())
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(voice::dm_call_box(&dm, window, cx))
                .child(div().flex_1().min_h_0()),
        )
    }
}

/// e2e/voice/stage.spec.ts "a DM call box keeps compact tiles when the other person shares their screen": the DM call
/// box is not the channel stage. With Bob's shared screen showing (its first frame has come), the box keeps its compact
/// grid: no stage, no focused tile and no full-screen button; the share's picture is more than a line, the share leads,
/// and every card is at most 40 % of the conversation's height.
#[gpui::test]
fn a_dm_call_box_keeps_compact_tiles_when_the_other_person_shares_their_screen(
    cx: &mut TestAppContext,
) {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    let frame = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([40, 90, 160, 255]));
    let picture = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(frame)]));
    cx.update(|window, cx| {
        let w = voice::wid(window);
        voice::sync(w, dm_state(), None, cx);
        voice::ui_mut(w, cx).put_test_frame(
            dilla_media::StreamKey {
                device: DeviceId([101; 16]).hex(),
                kind: dilla_media::ShareKind::Screen,
            },
            picture,
        );
        window.refresh();
    });
    // The first frame measures the grid; the next lays its columns out.
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    let main = cx.debug_bounds("dm-main").expect("the conversation");
    let main_h = f32::from(main.size.height);
    assert!(main_h > 0.0);
    assert!(cx.debug_bounds("dm-call-box").is_some(), "the box shows");
    assert!(
        cx.debug_bounds("voice-stage-root").is_none(),
        "the DM call is never the channel stage (no stage mode, no focus, no full screen)"
    );
    let own = DeviceId([100; 16]).hex();
    let bob = DeviceId([101; 16]).hex();
    let screen = cx
        .debug_bounds(selector(format!("dm-tile-{bob}-screen")))
        .expect("Bob's screen's card");
    let cards = [
        screen,
        cx.debug_bounds(selector(format!("dm-tile-{own}")))
            .expect("the own card"),
        cx.debug_bounds(selector(format!("dm-tile-{bob}")))
            .expect("Bob's card"),
    ];
    for card in cards {
        let h = f32::from(card.size.height);
        assert!(h > 20.0, "a card is more than a line: {h}");
        assert!(
            h <= main_h * 0.4,
            "a DM box card's height {h} against 40 % of the pane ({main_h})"
        );
    }
    let picture = cx
        .debug_bounds(selector(format!("dm-tile-{bob}-screen-media")))
        .expect("the shared screen's picture");
    assert!(
        f32::from(picture.size.height) > 20.0,
        "the shared screen's picture height: {:?}",
        picture.size
    );
    let ordered = cards.iter().all(|c| c.origin.y >= screen.origin.y)
        && cards[1..]
            .iter()
            .all(|c| c.origin.y > screen.origin.y || c.origin.x > screen.origin.x);
    assert!(ordered, "the share leads the grid: {cards:?}");
    let tiles = area(cx, |ui| voice::dm_tiles(&ui.state, DM));
    assert_eq!(tiles.len(), 3);
    assert!(tiles[0].screen && !tiles[1].screen && !tiles[2].screen);
    assert_eq!(
        area(cx, |ui| ui.focused.clone()),
        None,
        "nothing is focused"
    );
}

/// Ruling R37: a DM call tile's mute and deafen glyphs are named images in the accessibility tree, as a channel tile's and
/// the sidebar's are. Alice deafens (a deafen mutes too): the tree has "muted" and "deafened"; before, it has neither.
#[gpui::test]
fn a_dm_call_tiles_mute_and_deafen_glyphs_are_named(cx: &mut TestAppContext) {
    fn images(cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_update()
                .expect("a frame with accessibility on")
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::Image)
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect()
        })
    }
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), dm_state(), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    let before = images(cx);
    assert!(
        !before.iter().any(|l| l == "muted" || l == "deafened"),
        "nobody is muted yet: {before:?}"
    );
    let mut s = (*dm_state()).clone();
    s.voice.self_deaf = true;
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), Arc::new(s), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    let after = images(cx);
    for word in ["muted", "deafened"] {
        assert!(
            after.iter().any(|l| l == word),
            "the tile names `{word}`: {after:?}"
        );
    }
}

/// Wave 2 review, lane G minor: in a narrow conversation (360x700, one column of cards) the DM call box stays compact:
/// the box and each card are at most 40 % of the conversation's height.
#[gpui::test]
fn a_dm_call_box_stays_compact_in_a_narrow_conversation(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    cx.simulate_resize(gpui::size(gpui::px(360.0), gpui::px(700.0)));
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), dm_state(), None, cx);
        window.refresh();
    });
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    let main_h = f32::from(
        cx.debug_bounds("dm-main")
            .expect("the conversation")
            .size
            .height,
    );
    let boxed = cx.debug_bounds("dm-call-box").expect("the box shows");
    assert!(
        f32::from(boxed.size.height) <= main_h * 0.4 + 0.5,
        "the box {:?} against 40 % of {main_h}",
        boxed.size
    );
    let own = DeviceId([100; 16]).hex();
    let card = cx
        .debug_bounds(selector(format!("dm-tile-{own}")))
        .expect("the own card");
    assert!(f32::from(card.size.height) <= main_h * 0.4);
    // One column: the card takes the grid's width.
    let bob = cx
        .debug_bounds(selector(format!("dm-tile-{}", DeviceId([101; 16]).hex())))
        .expect("Bob's card");
    assert!(
        bob.origin.y > card.origin.y,
        "one column at 360px: {card:?} {bob:?}"
    );
}

/// Wave 2 review I-G2 (CallStage.tsx's `<details>`): the DM box's "call code" is a disclosure. A click opens it on the
/// grouped safety-code digits (six groups of five), a second click closes it; Escape closes it too.
#[gpui::test]
fn the_dm_call_code_opens_on_its_grouped_digits(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    let mut s = (*dm_state()).clone();
    s.voice.call.code = Some("123451234512345123451234512345".into());
    let s = Arc::new(s);
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), s.clone(), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    let summary = cx
        .debug_bounds("dm-call-code")
        .expect("the call code's summary");
    assert!(
        cx.debug_bounds("dm-call-code-digits").is_none(),
        "closed at first"
    );
    cx.simulate_click(summary.center(), gpui::Modifiers::none());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dm-call-code-open").is_some());
    let digits = cx
        .debug_bounds("dm-call-code-digits")
        .expect("the digits show");
    assert!(digits.origin.y >= summary.origin.y + summary.size.height);
    assert_eq!(
        voice::group_code("123451234512345123451234512345"),
        "12345 12345 12345 12345 12345 12345"
    );
    assert_eq!(
        voice::group_code("12345 6"),
        "12345 6",
        "not 30 digits: as given"
    );
    // A second click closes it.
    cx.simulate_click(summary.center(), gpui::Modifiers::none());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dm-call-code-digits").is_none());
    // Opened again, Escape closes it.
    cx.simulate_click(summary.center(), gpui::Modifiers::none());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dm-call-code-digits").is_some());
    cx.simulate_keystrokes("escape");
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dm-call-code-digits").is_none());
    assert!(cx.debug_bounds("dm-call-code").is_some());
}

/// Twelve people with long names (the -b fixtures' world) draw without a panic, and the people group per user.
#[gpui::test]
fn twelve_people_with_long_names_draw(cx: &mut TestAppContext) {
    let s = state(12);
    let people = voice::people(&s, &channel());
    assert_eq!(people.len(), 12);
    assert!(people[2].speaking && !people[3].speaking);
    assert!(people[1].screen);
    assert_eq!(voice::count(&s, VOICE), 12);
    let cx = host(cx, s);
    cx.run_until_parked();
}

/// The call ending clears the stage's focus and selection.
#[gpui::test]
fn leaving_resets_the_stage(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    area(cx, |ui| {
        ui.selected = 2;
        ui.focused = Some(voice::tiles(&ui.state, VOICE)[0].clone());
    });
    let mut idle = (*state(3)).clone();
    idle.voice.call = OwnCall::default();
    cx.update(|window, cx| voice::sync(voice::wid(window), Arc::new(idle), None, cx));
    let (selected, focused) = area(cx, |ui| (ui.selected, ui.focused.clone()));
    assert_eq!((selected, focused), (0, None));
    assert!(!voice::joined(&area(cx, |ui| ui.state.clone()), VOICE));
}

// ---- Share flow Task 4: the call bar's share control and "Your share" -------------------------------------------------

/// `state(2)` with this device sharing its screen.
fn sharing_state() -> Arc<AppState> {
    let mut s = (*state(2)).clone();
    s.voice.share.screen = true;
    Arc::new(s)
}

/// A wide window (the bar's words show) in a call that shares its screen, with a recording media session.
fn sharing_host(cx: &mut TestAppContext) -> &mut VisualTestContext {
    // The panel's grow runs at once (its buttons take presses only once it is open).
    cx.update(|cx| cx.set_reduce_motion(true));
    let cx = host(cx, sharing_state());
    cx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(900.0)));
    cx.update(|window, cx| {
        window.activate_window();
        voice::set_test_session(
            voice::wid(window),
            Rc::new(voice::session::MediaSession::recording()),
            cx,
        );
    });
    redraw(cx);
    redraw(cx);
    cx
}

/// The name of the focused node of a fresh frame.
fn a11y_focused(cx: &mut VisualTestContext) -> Option<String> {
    a11y_nodes(cx)
        .into_iter()
        .find(|(_, _, focused)| *focused)
        .map(|(n, _, _)| n)
}

/// Whether the recording session was sent the screen share's stop since the last look.
fn stopped_screen(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        voice::session_of(voice::wid(window), cx)
            .expect("a media session")
            .sent()
            .iter()
            .any(|c| {
                matches!(
                    c,
                    voice::session::Command::Share(dilla_media::ShareKind::Screen, false, ..)
                )
            })
    })
}

/// A key that changes nothing, so the last input was the keyboard (focus is then visible).
fn keyboard_input(cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("f24").expect("a key"),
        is_held: false,
        prefer_character_input: false,
    });
    cx.run_until_parked();
}

/// Share flow (While sharing): the label part reads "Sharing {name}"; under the pointer, and with keyboard focus, it
/// turns red and reads "Stop sharing" without changing its width. Its name is always "Stop sharing {name}".
#[gpui::test]
fn the_bar_label_reads_stop_under_the_pointer_and_with_focus_and_keeps_its_width(
    cx: &mut TestAppContext,
) {
    let cx = sharing_host(cx);
    area(cx, |ui| ui.share_name = Some("Firefox".into()));
    redraw(cx);
    let at_rest = cx.debug_bounds("voice-share").expect("the label part");
    assert!(cx.debug_bounds("voice-share-sharing").is_some());
    assert!(cx.debug_bounds("voice-share-stop").is_none());
    assert!(
        at_rest.size.width >= gpui::px(164.0),
        "at least 164px wide: {at_rest:?}"
    );
    // Under the pointer.
    cx.simulate_mouse_move(at_rest.center(), None, gpui::Modifiers::none());
    redraw(cx);
    assert!(
        cx.debug_bounds("voice-share-stop").is_some(),
        "red under the pointer"
    );
    assert_eq!(
        cx.debug_bounds("voice-share"),
        Some(at_rest),
        "the same width"
    );
    assert!(!stopped_screen(cx), "pointing stops nothing");
    // Away.
    cx.simulate_mouse_move(
        gpui::point(gpui::px(5.0), gpui::px(5.0)),
        None,
        gpui::Modifiers::none(),
    );
    redraw(cx);
    assert!(cx.debug_bounds("voice-share-stop").is_none());
    // With keyboard focus.
    let (label, _) = area(cx, |ui| ui.share_bar_focus().expect("the bar drew"));
    cx.update(|window, cx| label.focus(window, cx));
    keyboard_input(cx);
    redraw(cx);
    assert!(
        cx.debug_bounds("voice-share-stop").is_some(),
        "red with focus"
    );
    assert_eq!(
        cx.debug_bounds("voice-share"),
        Some(at_rest),
        "the same width"
    );
    let names = a11y_nodes(cx);
    assert!(
        names.iter().any(|(n, _, _)| n == "Stop sharing Firefox"),
        "its name: {names:?}"
    );
}

/// One press on the label stops the share, opens nothing and says "Stopped sharing {name}".
#[gpui::test]
fn one_press_on_the_bar_label_stops_the_share_in_the_bar(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    area(cx, |ui| ui.share_name = Some("Firefox".into()));
    redraw(cx);
    let id = cx.update(|window, _| voice::wid(window));
    let label = cx.debug_bounds("voice-share").expect("the label part");
    cx.simulate_click(label.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(stopped_screen(cx));
    assert_eq!(area(cx, |ui| ui.your_share), None, "no popover");
    assert_eq!(
        toast_in_vcx(cx, id).as_deref(),
        Some("Stopped sharing Firefox")
    );
}

/// Fix round 1 (M6): a press that starts on the label and is let go outside it stops nothing.
#[gpui::test]
fn a_press_let_go_outside_the_bar_label_stops_nothing(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let label = cx.debug_bounds("voice-share").expect("the label part");
    cx.simulate_mouse_down(
        label.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    let away = gpui::point(label.center().x, label.top() - gpui::px(80.0));
    cx.simulate_mouse_move(away, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(away, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!stopped_screen(cx), "nothing stopped");
}

/// Fix round 1 (I1): the arrow sits 1px after the label and overlaps none of it: a press 1-2px inside its left edge
/// opens "Your share", stops nothing, and the label does not turn red under the pointer there.
#[gpui::test]
fn a_press_on_the_arrows_left_edge_never_stops_the_share(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let label = cx.debug_bounds("voice-share").expect("the label part");
    // The arrow's box holds its 1px margin: the arrow itself starts 1px after the label, 30px wide.
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    assert_eq!(arrow.left(), label.right(), "{label:?} {arrow:?}");
    assert_eq!(arrow.size.width, gpui::px(31.0), "1px and 30px: {arrow:?}");
    let edge = arrow.left() + gpui::px(1.0);
    for inset in [1.0, 2.0] {
        let at = gpui::point(edge + gpui::px(inset), arrow.center().y);
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        redraw(cx);
        assert!(
            cx.debug_bounds("voice-share-stop").is_none(),
            "{inset}px in: the label is not red"
        );
        cx.simulate_click(at, gpui::Modifiers::none());
        redraw(cx);
        assert!(!stopped_screen(cx), "{inset}px in: nothing stopped");
        assert_eq!(
            area(cx, |ui| ui.your_share),
            Some(voice::YourShareAt::Bar),
            "{inset}px in: Your share opens"
        );
        area(cx, |ui| ui.your_share = None);
        redraw(cx);
    }
}

/// Final fixes D17: with "Your share" open, its ring lies over the label's right edge but takes no press: a click there
/// is the label's (it stops the share), and a click on the arrow still toggles "Your share".
#[gpui::test]
fn the_your_share_ring_takes_no_press(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_eq!(
        area(cx, |ui| ui.your_share),
        Some(voice::YourShareAt::Bar),
        "open"
    );
    let label = cx.debug_bounds("voice-share").expect("the label part");
    // The ring reaches 3.5px left of the arrow's box: 1.5px inside the label's right edge is under it.
    let at = gpui::point(label.right() - gpui::px(1.5), label.center().y);
    cx.simulate_click(at, gpui::Modifiers::none());
    redraw(cx);
    assert!(
        stopped_screen(cx),
        "the press under the ring reached the label"
    );
}

/// Fix round 1 (M4): with "Your share" open, a press on the tile's Add sound is no press outside: it stays open
/// through the press (no close and open again).
#[gpui::test]
fn add_sound_keeps_your_share_open_through_its_press(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    let add = cx
        .debug_bounds("voice-tile-add-sound")
        .expect("Add sound on the own share tile");
    cx.simulate_mouse_down(
        add.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    assert_eq!(
        area(cx, |ui| ui.your_share),
        Some(voice::YourShareAt::Bar),
        "open through the press"
    );
    cx.simulate_mouse_up(
        add.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), Some(voice::YourShareAt::Bar));
}

/// Fix round 1 (M6): a click on "Your share"'s Stop sharing stops the share and closes it.
#[gpui::test]
fn a_click_on_your_shares_stop_button_stops(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    let stop = cx
        .debug_bounds("voice-share-stop-all")
        .expect("Stop sharing");
    cx.simulate_click(stop.center(), gpui::Modifiers::none());
    redraw(cx);
    assert!(stopped_screen(cx));
    assert_eq!(area(cx, |ui| ui.your_share), None);
}

/// Fix round 1 (I2): the share ends (here the system stopped it) while the focus is inside "Your share": the focus goes
/// to the bar's label, which reads Share again, not nowhere.
#[gpui::test]
fn focus_in_your_share_goes_to_the_label_when_the_share_ends(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let (label, _) = area(cx, |ui| ui.share_bar_focus().expect("the bar drew"));
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_eq!(a11y_focused(cx).as_deref(), Some("Change"), "inside");
    cx.update(|window, cx| voice::sync(voice::wid(window), state(2), None, cx));
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), None);
    assert!(
        cx.update(|window, _| label.is_focused(window)),
        "the focus is on the label"
    );
}

/// The bar's Share control with the share dialog drawn over it, as the shell draws its overlays.
struct PickerOverHost;

impl Render for PickerOverHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ch = channel();
        div()
            .size_full()
            .flex()
            .children(voice::stage(&ch, window, cx))
            .children(dilla_desktop::screens::share_picker::overlay(window, cx))
    }
}

/// Fix round 1 (review ⚠ a): Change gives the share dialog the focus (not the arrow, which "Your share" would give it
/// back to), and the dialog's Cancel gives it back to the arrow.
#[gpui::test]
fn change_gives_the_dialog_the_focus_and_cancel_returns_it_to_the_arrow(cx: &mut TestAppContext) {
    use dilla_desktop::screens::share_picker;
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update(dilla_desktop::install);
    // Nothing of this machine is read: the system-picks form lists no sources, and no application plays.
    cx.update(|cx| {
        share_picker::set_portal(true, cx);
        share_picker::apps::set_lister(Arc::new(|| Ok(Vec::new())), cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| PickerOverHost);
    cx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(900.0)));
    cx.update(|window, cx| {
        window.activate_window();
        let id = voice::wid(window);
        voice::sync(id, sharing_state(), None, cx);
        voice::set_test_session(id, Rc::new(voice::session::MediaSession::recording()), cx);
    });
    redraw(cx);
    redraw(cx);
    let id = cx.update(|window, _| voice::wid(window));
    let (_, arrow) = area(cx, |ui| ui.share_bar_focus().expect("the bar drew"));
    let at = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(at.center(), gpui::Modifiers::none());
    redraw(cx);
    let change = cx.debug_bounds("voice-share-change").expect("Change");
    cx.simulate_click(change.center(), gpui::Modifiers::none());
    redraw(cx);
    redraw(cx);
    assert!(cx.read(|cx| share_picker::is_open(id, cx)), "the dialog");
    assert!(
        !cx.update(|window, _| arrow.is_focused(window)),
        "the dialog has the focus, not the arrow"
    );
    assert!(
        cx.update(|window, cx| window.focused(cx).is_some()),
        "somewhere in the dialog"
    );
    cx.update(|_, cx| share_picker::cancel(id, cx));
    redraw(cx);
    redraw(cx);
    assert!(
        cx.update(|window, _| arrow.is_focused(window)),
        "Cancel gives it back to the arrow"
    );
    assert!(!stopped_screen(cx), "the share goes on");
}

/// The arrow opens "Your share" (320px, above the control with its right edge on the control's) and reports pressed
/// while it is open; a second press closes it.
#[gpui::test]
fn the_arrow_opens_your_share_and_is_pressed_while_open(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), Some(voice::YourShareAt::Bar));
    let panel = cx.debug_bounds("voice-share-menu").expect("Your share");
    let control = cx.debug_bounds("voice-share-anchor").expect("the control");
    assert_eq!(panel.size.width, gpui::px(320.0));
    assert!(
        (panel.right() - control.right()).abs() < gpui::px(1.0),
        "right edges: {panel:?} {control:?}"
    );
    assert!(panel.bottom() <= control.top(), "above the control");
    for part in [
        "voice-share-thumb",
        "voice-share-change",
        "voice-share-sound",
        "voice-share-resolution",
        "voice-share-fps",
        "voice-share-stop-all",
    ] {
        assert!(cx.debug_bounds(part).is_some(), "{part}");
    }
    assert_eq!(
        toggled_of(cx, "Your share"),
        Some(gpui::accesskit::Toggled::True),
        "the arrow is pressed"
    );
    assert!(!stopped_screen(cx));
    let arrow = cx.debug_bounds("voice-share-quality").expect("the arrow");
    cx.simulate_click(arrow.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_eq!(
        area(cx, |ui| ui.your_share),
        None,
        "a second press closes it"
    );
    assert!(cx.debug_bounds("voice-share-menu").is_none());
}

/// The voice panel's share button, while sharing, opens "Your share" above the panel and never stops the share (an icon
/// alone cannot say "stop"); a second press closes it.
#[gpui::test]
fn the_panel_share_button_opens_your_share_and_does_not_stop(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    let button = cx
        .debug_bounds("voice-dock-share")
        .expect("the panel's button");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    redraw(cx);
    assert!(!stopped_screen(cx), "the share goes on");
    assert_eq!(
        area(cx, |ui| ui.your_share),
        Some(voice::YourShareAt::Panel)
    );
    let panel = cx.debug_bounds("voice-share-menu").expect("Your share");
    // It hangs from the panel's button: its right edge on the button's, kept 12px inside the window's left edge. (Above
    // it in the shell, where the panel is the sidebar's foot; this host's panel is at the window's top, so it is kept
    // inside the window under it.)
    let right = button.right().max(gpui::px(12.0 + 320.0));
    assert!(
        (panel.right() - right).abs() < gpui::px(1.0),
        "hung from the button: {panel:?} {button:?}"
    );
    assert!(cx.debug_bounds("voice-share-stop-all").is_some());
    // A second press closes it (pressed through the button's own handler: here the popover lies over the button).
    cx.update(voice::press_dock_share);
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), None);
    assert!(!stopped_screen(cx));
}

/// "Your share" is a dialog: it takes the focus as it opens, Escape closes it, and the focus goes back to the control
/// that opened it (the bar's arrow, the panel's button).
#[gpui::test]
fn your_share_returns_focus_to_its_opener(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    // From the bar's arrow, by the keyboard.
    let (_, arrow) = area(cx, |ui| ui.share_bar_focus().expect("the bar drew"));
    cx.update(|window, cx| arrow.focus(window, cx));
    redraw(cx);
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a key"),
    });
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), Some(voice::YourShareAt::Bar));
    assert!(
        !cx.update(|window, _| arrow.is_focused(window)),
        "the focus went into Your share"
    );
    assert_eq!(a11y_focused(cx).as_deref(), Some("Change"));
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), None);
    assert!(
        cx.update(|window, _| arrow.is_focused(window)),
        "back on the arrow"
    );
    // From the panel's button.
    let dock = area(cx, |ui| ui.dock_share_focus().expect("the panel drew"));
    let button = cx
        .debug_bounds("voice-dock-share")
        .expect("the panel's button");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_eq!(
        area(cx, |ui| ui.your_share),
        Some(voice::YourShareAt::Panel)
    );
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.your_share), None);
    assert!(
        cx.update(|window, _| dock.is_focused(window)),
        "back on the panel's button"
    );
}

/// "Your share" draws the share options (1080p at 30 by default) with the share's sound, its quality, Change and Stop
/// sharing.
#[gpui::test]
fn the_quality_menu_draws_the_share_options(cx: &mut TestAppContext) {
    let cx = sharing_host(cx);
    area(cx, |ui| {
        assert_eq!(ui.share_options, dilla_media::ShareOptions::default());
        ui.your_share = Some(voice::YourShareAt::Bar);
    });
    redraw(cx);
    redraw(cx);
    assert!(cx.debug_bounds("voice-share-menu").is_some());
    let names = a11y_nodes(cx);
    for name in ["Your share", "1080p", "30 fps", "Stop sharing", "Change"] {
        assert!(names.iter().any(|(n, _, _)| n == name), "{name}: {names:?}");
    }
}

/// KDE share picker plan, Task 2 (the old client's VoiceToolbar popover), share flow: "Your share" hangs at the Share
/// control, its right edge on the control's and its foot 10px over it. Before a share there is none: Share opens the
/// dialog, and nothing asks about sound first.
#[gpui::test]
fn the_share_panel_opens_at_its_button_without_a_sound_question_first(cx: &mut TestAppContext) {
    let cx = host(cx, state(2));
    area(cx, |ui| ui.your_share = Some(voice::YourShareAt::Bar));
    redraw(cx);
    redraw(cx);
    assert!(
        cx.debug_bounds("voice-share-menu").is_none(),
        "no Your share before a share"
    );
    assert!(
        cx.debug_bounds("voice-share-sound").is_none(),
        "no sound question"
    );
    // The share goes live and the popover opens in the same frame: it hangs from the control's new edge (with its
    // arrow) after one draw, not one frame late (review m2).
    cx.update(|window, cx| {
        let w = voice::wid(window);
        voice::sync(w, sharing_state(), None, cx);
        voice::ui_mut(w, cx).your_share = Some(voice::YourShareAt::Bar);
        window.refresh();
    });
    cx.run_until_parked();
    let panel = cx
        .debug_bounds("voice-share-menu")
        .expect("the live popover");
    let button = cx
        .debug_bounds("voice-share-anchor")
        .expect("the Share control with its arrow");
    assert!(
        (panel.right() - button.right()).abs() < gpui::px(1.0),
        "after one draw: panel {:?}, control {:?}",
        panel.right(),
        button.right()
    );
    assert!(
        (button.top() - panel.bottom() - gpui::px(10.0)).abs() < gpui::px(1.0),
        "10px over the control: panel foot {:?}, control top {:?}",
        panel.bottom(),
        button.top()
    );
    assert!(
        cx.debug_bounds("voice-share-sound").is_some(),
        "its sound pills"
    );
}

/// Review C1: a call belongs to its instance window. Window B's syncs (every state its client publishes) never replace
/// window A's voice state, and one repaint loop runs per live call, ending when the call does or its window closes.
#[gpui::test]
fn another_window_s_sync_leaves_this_window_s_call_alone(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let a = cx.add_window(|_, _| Host);
    let b = cx.add_window(|_, _| Host);
    let (wa, wb): (WindowId, WindowId) = (a.window_id(), b.window_id());
    let mut idle = (*state(3)).clone();
    idle.voice.call = OwnCall::default();
    let idle = Arc::new(idle);
    let in_call = state(3);
    let loops = |cx: &mut TestAppContext| cx.update(|cx: &mut App| voice::repaint_loops(cx));
    let phase = |cx: &mut TestAppContext, w: WindowId| {
        cx.update(|cx: &mut App| voice::ui_of(w, cx).map(|u| u.state.voice.call.phase))
    };
    for _ in 0..10 {
        cx.update(|cx| voice::sync(wa, in_call.clone(), None, cx));
        cx.update(|cx| voice::sync(wb, idle.clone(), None, cx));
        cx.run_until_parked();
    }
    assert_eq!(phase(cx, wa), Some(CallPhase::In), "A's call stays A's");
    assert_eq!(phase(cx, wb), Some(CallPhase::Idle));
    assert_eq!(
        loops(cx),
        1,
        "one repaint loop for the one live call, however often the windows sync"
    );
    // The call ends: its loop ends with it.
    cx.update(|cx| voice::sync(wa, idle.clone(), None, cx));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(loops(cx), 0);
    // A new call in A, then A closes: the loop ends, and A's area is let go at B's next sync.
    cx.update(|cx| voice::sync(wa, in_call.clone(), None, cx));
    assert_eq!(loops(cx), 1);
    a.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    cx.update(|cx| voice::sync(wb, idle.clone(), None, cx));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(loops(cx), 0);
    assert_eq!(phase(cx, wa), None, "a closed window's area is let go");
}

// ---- with a real dillad: the window's call, its close, and one call per device ---------------------------------------

/// Review I1 (mic privacy): push to talk is listened for at the app's root, not in the shell's dock, and it is released
/// whenever the screen leaves the shell. Holding the key in a call, then opening the settings and letting go: the mic is
/// closed (it was held open while the settings replaced the dock, which alone listened).
#[cfg(feature = "automation")]
#[gpui::test]
fn push_to_talk_lets_go_when_the_settings_open(cx: &mut TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    use dilla_desktop::router::Route;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    let w = vcx.update(|window, _| voice::wid(window));
    // This window's call is on, push to talk on F13.
    vcx.update(|_, cx| {
        voice::sync(w, state(2), None, cx);
        voice::set_ptt_key(w, Some(("f13".into(), 200)), cx);
    });
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let f13 = gpui::Keystroke::parse("f13").unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: f13.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "held: sending"
    );
    // The settings open over the shell (the gear): the key is let go of there.
    app.update_in(vcx, |a, window, cx| {
        a.open_route(&Route::Settings(None), window, cx)
    });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the screen left the shell: released"
    );
    vcx.simulate_event(gpui::KeyUpEvent { keystroke: f13 });
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| voice::ptt_sending(w, cx)));
}

/// Review I1: the call ending releases push to talk.
#[gpui::test]
fn the_call_ending_releases_push_to_talk(cx: &mut TestAppContext) {
    let vcx = host(cx, state(2));
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("f13".into(), 200)), cx));
    // The stage holds the focus (a key goes down the focus path, under the window's root).
    let focus = stage_focus(vcx);
    vcx.update(|window, cx| focus.focus(window, cx));
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("f13").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| voice::sync(w, Arc::new(AppState::default()), None, cx));
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the call ended"
    );
}

/// A window with a text field (as the composer is) under the app's root push-to-talk handlers.
struct FieldHost {
    field: gpui::Entity<gpui_component::input::InputState>,
    root: FocusHandle,
}

impl Render for FieldHost {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        voice::ptt_keys(voice::wid(window), div().track_focus(&self.root))
            .size_full()
            .child(gpui_component::input::Input::new(&self.field))
    }
}

/// A call on, push to talk on Insert, a text field in the window; answers the window's id and the field's focus.
fn field_host(cx: &mut TestAppContext) -> (&mut VisualTestContext, WindowId, FocusHandle) {
    use gpui::AppContext as _;
    cx.update(dilla_desktop::install);
    let (host, vcx) = cx.add_window_view(|window, cx| FieldHost {
        field: cx.new(|cx| gpui_component::input::InputState::new(window, cx)),
        root: cx.focus_handle(),
    });
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| {
        voice::sync(w, state(2), None, cx);
        voice::set_ptt_key(w, Some(("insert".into(), 200)), cx);
    });
    vcx.update(|window, _| window.activate_window());
    let field = host.read_with(vcx, |h, cx| {
        gpui::Focusable::focus_handle(h.field.read(cx), cx)
    });
    let root = host.read_with(vcx, |h, _| h.root.clone());
    vcx.update(|window, cx| root.focus(window, cx));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    (vcx, w, field)
}

fn key_down(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
}

/// The key is changed or taken away while it is held (the account's other device, the settings, a shortcut that has it
/// now): the microphone closes at once, since the key-up that comes is no longer push to talk's. The same key again, as
/// every publish sets it, changes nothing, nor does another release delay.
#[gpui::test]
fn a_new_push_to_talk_key_ends_the_hold_of_the_old_one(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    let set = |vcx: &mut VisualTestContext, key: Option<(&str, u32)>| {
        let key = key.map(|(chord, delay)| (chord.to_owned(), delay));
        vcx.update(|_, cx| {
            voice::set_ptt_key(w, key, cx);
            voice::ptt_sending(w, cx)
        })
    };
    for next in [Some(("f13", 200)), Some(("ctrl-insert", 200)), None] {
        set(vcx, Some(("insert", 200)));
        key_down(vcx, "insert");
        assert!(set(vcx, Some(("insert", 200))), "the same key, held");
        assert!(set(vcx, Some(("insert", 300))), "another delay, held");
        assert!(!set(vcx, next), "{next:?}: at once, with no release delay");
    }
}

/// Review A (web ptt.ts): Shift+Insert (paste) in a text field never opens the mic.
#[gpui::test]
fn push_to_talk_ignores_a_modified_key(cx: &mut TestAppContext) {
    let (vcx, w, field) = field_host(cx);
    vcx.update(|window, cx| field.focus(window, cx));
    vcx.run_until_parked();
    key_down(vcx, "shift-insert");
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "a modifier: not push to talk"
    );
}

/// Issue #162: a push-to-talk chord with a modifier opens the mic only with exactly its modifiers, and letting go of its
/// key ends it even after the modifier was let go first. An older build's stored code (`Insert`) still binds.
#[gpui::test]
fn push_to_talk_takes_a_chord_with_modifiers(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("ctrl-space".into(), 0)), cx));
    key_down(vcx, "space");
    assert!(!vcx.update(|_, cx| voice::ptt_sending(w, cx)), "bare Space");
    key_down(vcx, "ctrl-shift-space");
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "another modifier"
    );
    key_down(vcx, "ctrl-space");
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)), "the chord");
    // Ctrl let go first, then Space: the key's release ends it.
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("space").unwrap(),
    });
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| voice::ptt_sending(w, cx)), "let go");
    // The stored code of an older build.
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("Insert".into(), 0)), cx));
    key_down(vcx, "insert");
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)), "Insert");
}

/// The modifier keys now held, as the platform reports a change of them (no key event).
fn modifiers_now(vcx: &mut VisualTestContext, modifiers: gpui::Modifiers) {
    vcx.simulate_event(gpui::ModifiersChangedEvent {
        modifiers,
        capslock: Default::default(),
    });
    vcx.run_until_parked();
}

/// macOS sends no key-up for a key let go while Cmd is held, so ⌘J let go J first (then ⌘) reaches the window only as
/// Cmd's release: that release must end push to talk, or the mic stays open (2026-12-18, Jonas's ⌘J on the Mac).
#[gpui::test]
fn push_to_talk_on_a_cmd_chord_ends_when_cmd_is_let_go_without_a_key_up(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 0)), cx));
    key_down(vcx, "cmd-j");
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)), "⌘J held");
    // J's key-up never comes; only Cmd's release does.
    modifiers_now(vcx, gpui::Modifiers::default());
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "⌘ let go: push to talk ends"
    );
}

/// A modifier change that keeps every modifier the chord needs (Shift added to a held ⌘J) keeps push to talk held.
#[gpui::test]
fn push_to_talk_stays_held_while_the_chord_modifiers_stay_held(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 0)), cx));
    key_down(vcx, "cmd-j");
    modifiers_now(
        vcx,
        gpui::Modifiers {
            platform: true,
            shift: true,
            ..Default::default()
        },
    );
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "⌘ still held: still sending"
    );
    // Shift let go again, ⌘ still held.
    modifiers_now(
        vcx,
        gpui::Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "Shift let go, ⌘ still held: still sending"
    );
}

/// Review M2: ⌘'s release ends push to talk with the chord's release delay, as a key-up does: still sending at once,
/// closed once the delay has passed. (The delay's timer runs on the test clock, the hold's clock is real time.)
#[gpui::test]
fn a_cmd_release_keeps_the_release_delay(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 200)), cx));
    key_down(vcx, "cmd-j");
    modifiers_now(vcx, gpui::Modifiers::default());
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "⌘ let go: still sending for the delay"
    );
    std::thread::sleep(std::time::Duration::from_millis(250));
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the delay passed: closed"
    );
}

/// Review M2: J pressed twice with no key-up between (the first one's key-up was swallowed with ⌘ held), then ⌘ let go:
/// push to talk ends.
#[gpui::test]
fn a_second_key_down_without_a_key_up_still_ends_on_cmd_release(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 0)), cx));
    key_down(vcx, "cmd-j");
    key_down(vcx, "cmd-j");
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)), "⌘J held");
    modifiers_now(vcx, gpui::Modifiers::default());
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "⌘ let go: push to talk ends"
    );
}

/// The Mac's ⌘J let go J first, ⌘ still held (fix round 1): AppKit never dispatches J's key-up to the window, but the
/// app's local key monitor sees it. The key-up of the key that pressed push to talk (by its key code, as the monitor
/// saw its key-down) lets go at once; another key's key-up changes nothing.
#[gpui::test]
fn a_monitored_key_up_of_the_pressing_key_ends_push_to_talk(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 0)), cx));
    // The monitor sees J's key-down (kVK_ANSI_J) just before the window does.
    dilla_desktop::native::ptt_key_up::note_key_down(0x26);
    key_down(vcx, "cmd-j");
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)), "⌘J held");
    vcx.update(|_, cx| voice::ptt_key_up_seen(0x28, cx));
    vcx.run_until_parked();
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "K's key-up: still sending"
    );
    vcx.update(|_, cx| voice::ptt_key_up_seen(0x26, cx));
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "J let go with ⌘ held: push to talk ends"
    );
}

/// Without a monitor (off macOS, or a key-down it did not see) a key-up it reports is no push-to-talk key: nothing ends.
#[gpui::test]
fn a_monitored_key_up_without_a_seen_key_down_changes_nothing(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("cmd-j".into(), 0)), cx));
    key_down(vcx, "cmd-j");
    vcx.update(|_, cx| voice::ptt_key_up_seen(0x26, cx));
    vcx.run_until_parked();
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "no code was noted: still sending"
    );
}

/// A chord without modifiers is untouched by modifier changes: only its key's release ends it, as before.
#[gpui::test]
fn push_to_talk_without_modifiers_ignores_modifier_changes(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    vcx.update(|_, cx| voice::set_ptt_key(w, Some(("insert".into(), 0)), cx));
    key_down(vcx, "insert");
    modifiers_now(
        vcx,
        gpui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    modifiers_now(vcx, gpui::Modifiers::default());
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "Shift pressed and let go: still sending"
    );
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("insert").unwrap(),
    });
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the key let go"
    );
}

/// Package 9 (web ptt.ts refuses `getModifierState('AltGraph')`): on Linux AltGr (xkb's Level3) with the key never opens
/// the mic, though gpui reports no modifier for it; the bare key still does once AltGr is let go.
#[cfg(target_os = "linux")]
#[gpui::test]
fn altgr_with_the_ptt_key_does_not_open_the_mic(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    // The keyboard's state as xkb reports AltGr held: the keystroke itself looks bare.
    gpui_linux::set_level3_shift_active(true);
    key_down(vcx, "insert");
    let opened = vcx.update(|_, cx| voice::ptt_sending(w, cx));
    gpui_linux::set_level3_shift_active(false);
    assert!(!opened, "AltGr with the key: not push to talk");
    key_down(vcx, "insert");
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the bare key opens the mic"
    );
}

/// Review A (web ptt.ts): the key types as usual in a text field; the mic stays closed.
#[gpui::test]
fn push_to_talk_is_off_in_a_text_field(cx: &mut TestAppContext) {
    let (vcx, w, field) = field_host(cx);
    vcx.update(|window, cx| field.focus(window, cx));
    vcx.run_until_parked();
    key_down(vcx, "insert");
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "in a text field: not push to talk"
    );
}

/// Review A: the key with the focus outside any text field opens the mic.
#[gpui::test]
fn push_to_talk_opens_the_mic_outside_text_fields(cx: &mut TestAppContext) {
    let (vcx, w, _) = field_host(cx);
    // The focus is on the window's root (no text field): `field_host` put it there.
    key_down(vcx, "insert");
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "held: sending"
    );
}

/// A window whose focused control can go away mid-hold, under the root's push-to-talk handlers and focus guard.
struct GoneHost {
    root: FocusHandle,
    control: FocusHandle,
    show: bool,
    _lost: Option<gpui::Subscription>,
}

impl GoneHost {
    /// As the app's root: its focus guard at render and its focus-lost subscription.
    fn new(show: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lost = cx.on_focus_lost(window, |this: &mut Self, window, cx| {
            let root = this.root.clone();
            voice::focus_lost(voice::wid(window), &root, window, cx);
        });
        Self {
            root: cx.focus_handle(),
            control: cx.focus_handle(),
            show,
            _lost: Some(lost),
        }
    }
}

impl Render for GoneHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let w = voice::wid(window);
        voice::guard_focus(w, &self.root, window, cx);
        voice::ptt_keys(w, div().track_focus(&self.root))
            .size_full()
            .children(
                self.show
                    .then(|| div().track_focus(&self.control).size_full()),
            )
    }
}

/// Review B: the focused control goes away while the key is held (GPUI keeps a stale focus, and a key then reaches no
/// handler of ours): push to talk lets go, and the key-up after it changes nothing.
#[gpui::test]
fn a_focused_control_going_away_mid_hold_closes_the_mic(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (host, vcx) = cx.add_window_view(|window, cx| GoneHost::new(true, window, cx));
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| {
        voice::sync(w, state(2), None, cx);
        voice::set_ptt_key(w, Some(("insert".into(), 200)), cx);
    });
    vcx.update(|window, _| window.activate_window());
    let control = host.read_with(vcx, |h, _| h.control.clone());
    vcx.update(|window, cx| control.focus(window, cx));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    key_down(vcx, "insert");
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "held: sending"
    );
    host.update(vcx, |h, cx| {
        h.show = false;
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("insert").unwrap(),
    });
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the mic is closed"
    );
}

/// Review B: the window going inactive lets push to talk go at once, from the window's activation observer (no frame
/// needed: a hidden Wayland surface gets none).
#[cfg(feature = "automation")]
#[gpui::test]
fn the_window_deactivating_closes_the_mic(cx: &mut TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| {
        voice::sync(w, state(2), None, cx);
        voice::set_ptt_key(w, Some(("insert".into(), 200)), cx);
    });
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    key_down(vcx, "insert");
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "held: sending"
    );
    vcx.deactivate_window();
    // At once, from the observer: no frame is drawn in between.
    assert!(!vcx.update(|_, cx| voice::ptt_sending(w, cx)), "released");
}

/// Re-review B2: in a call, a control mounted and focused in the same update (a dialog's field, the settings host, a
/// recreated composer) keeps the focus: the guard never takes it back before that control was drawn.
#[gpui::test]
fn a_new_control_focused_in_a_call_keeps_the_focus(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (host, vcx) = cx.add_window_view(|window, cx| GoneHost::new(false, window, cx));
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| {
        voice::sync(w, state(2), None, cx);
        voice::set_ptt_key(w, Some(("insert".into(), 200)), cx);
    });
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    // The control mounts and takes the focus in one update, before any frame drew it.
    let control = host.read_with(vcx, |h, _| h.control.clone());
    host.update_in(vcx, |h, window, cx| {
        h.show = true;
        control.focus(window, cx);
        cx.notify();
    });
    for _ in 0..3 {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
    }
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, _| control.is_focused(window)),
        "the new control keeps the focus"
    );
}

#[path = "../../dilla-client/tests/support/call_world.rs"]
mod call_world;

/// A real instance with a voice channel, alice and bob in its community, and a runtime for the waits.
struct CallWorld {
    rt: tokio::runtime::Runtime,
    _host: call_world::Host,
    alice: Rc<dilla_client::Client>,
    bob: Rc<dilla_client::Client>,
    voice: ChannelId,
    /// Alice and bob, with the store and the data folder of each.
    people: [call_world::Person; 2],
    /// A second voice channel, in a world made with [`call_world_with_upstairs`].
    upstairs: Option<ChannelId>,
    /// Declared last, so it is let go after everything above.
    _media: MediaSlot,
}

const CALL_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

#[path = "support/media.rs"]
mod media_slot;
use media_slot::{MediaSlot, media_free_within, media_slot};

/// A call's media made current in the process's router for a test, ended when it drops (review M M6: an assert that
/// fails while it is live would otherwise leave it current for every later test of the binary).
struct LiveMedia {
    router: std::sync::Arc<dilla_media::transform::Router>,
    media: std::sync::Arc<dilla_media::transform::CallMedia>,
}

impl Drop for LiveMedia {
    fn drop(&mut self) {
        self.router.end(&self.media);
    }
}

/// The race the slot closes, forced: a call live in this process (another test's window) holds the next real-instance
/// test, instead of that test's media starting into `E_CALL_BUSY`; the wait ends once the live call's media ends.
///
/// Review M M7: it installs the process's frame hook and starts call media, so it is gated as the call tests are (the
/// desktop-gpui job runs it with `--ignored` on Linux).
#[test]
#[ignore = "starts call media (the dilla frame hook): run with the call tests (--ignored)"]
fn a_live_call_in_the_process_holds_the_next_call_test_until_its_media_ends() {
    // The slot, once an earlier test's media is gone (a window's media session can outlive its test).
    let _slot = media_slot();
    let router = dilla_media::transform::Router::get().expect("the dilla frame hook installs");
    let live = dilla_media::transform::CallMedia::new();
    router.begin(live.clone()).expect("no call is live yet");
    let guard = LiveMedia {
        router: router.clone(),
        media: live.clone(),
    };
    // The race itself: a second call's media cannot start while the first is live.
    assert!(matches!(
        router.begin(dilla_media::transform::CallMedia::new()),
        Err(dilla_media::MediaError::Busy)
    ));
    assert!(
        !media_free_within(std::time::Duration::from_millis(300)),
        "a live call holds the slot"
    );
    let waiter = std::thread::spawn(|| media_free_within(std::time::Duration::from_secs(10)));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !waiter.is_finished(),
        "the next test waits while the call is live"
    );
    drop(guard);
    assert!(
        waiter.join().unwrap(),
        "the wait ends with the call's media"
    );
    assert!(
        media_free_within(std::time::Duration::ZERO),
        "the slot is free again"
    );
}

fn call_world(tag: &'static str) -> CallWorld {
    call_world_on(tag, false)
}

/// [`call_world`] on a host whose rooms are `wss://` (`call_world::start_host_wss`) when `wss`.
fn call_world_on(tag: &'static str, wss: bool) -> CallWorld {
    call_world_from(
        tag,
        if wss {
            call_world::start_host_wss
        } else {
            call_world::start_host_reachable
        },
        false,
    )
}

/// [`call_world`] with a second voice channel ([`CallWorld::upstairs`]).
fn call_world_with_upstairs(tag: &'static str) -> CallWorld {
    call_world_from(tag, call_world::start_host_reachable, true)
}

/// [`call_world`] for a test that calls [`bob_with_media`]: his `call-peer` is built before anybody is in a call (see
/// [`call_world::MediaPeer::build`]).
fn call_world_with_peer(tag: &'static str) -> CallWorld {
    call_world::MediaPeer::build();
    call_world(tag)
}

/// [`call_world`] on the host `start` starts.
fn call_world_from(tag: &'static str, start: fn(&str) -> call_world::Host, two: bool) -> CallWorld {
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (host, a, b, voice, upstairs, people) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || start(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let bob = call_world::sign_up(&host, &invite, "bob", tag).await;
        let (host, alice, bob, voice, upstairs) = tokio::task::spawn_blocking(move || {
            let (c, v) = call_world::voice_community(&host, &alice, &[&bob]);
            let upstairs = two.then(|| {
                let (u, _, _) = call_world::ds_of(&host, &alice)
                    .create_channel(&c, 1, "upstairs")
                    .unwrap();
                ChannelId(u)
            });
            call_world::clear_session(&alice);
            call_world::clear_session(&bob);
            (host, alice, bob, ChannelId(v), upstairs)
        })
        .await
        .unwrap();
        let a = call_world::start(&alice).await;
        call_world::connected(&a).await;
        a.voice().start();
        let b = call_world::start(&bob).await;
        call_world::connected(&b).await;
        b.voice().start();
        for c in [&a, &b] {
            until(c, "the voice channels are listed", |s| {
                s.channel(voice).is_some() && upstairs.is_none_or(|u| s.channel(u).is_some())
            })
            .await;
        }
        (host, a, b, voice, upstairs, [alice, bob])
    });
    CallWorld {
        rt,
        _host: host,
        alice: Rc::new(a),
        bob: Rc::new(b),
        voice,
        people,
        upstairs,
        _media: media,
    }
}

/// Waits until `pred` holds for `client`'s own state.
async fn until(
    client: &dilla_client::Client,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    until_within(client, what, CALL_WAIT, pred).await
}

/// [`until`] within `wait`.
async fn until_within(
    client: &dilla_client::Client,
    what: &str,
    wait: std::time::Duration,
    pred: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    let mut rx = client.state();
    let deadline = std::time::Instant::now() + wait;
    loop {
        let s = rx.borrow_and_update().clone();
        if pred(&s) {
            return s;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            call_world::never(client, what);
        }
        let _ = tokio::time::timeout(
            left.min(std::time::Duration::from_millis(500)),
            rx.changed(),
        )
        .await;
    }
}

/// Waits until `pred` holds for `client`'s own state while running the UI's executor (a join's handover runs there,
/// polling the other windows' leaves on a timer): the test clock moves as fast as the real one, so the handover's bound
/// is the real time the clients take. Between the UI's turns every state change is looked at (a phase can be brief).
fn pump(
    cx: &mut TestAppContext,
    rt: &tokio::runtime::Runtime,
    client: &dilla_client::Client,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) {
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let mut rx = client.state();
    let mut moved = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        let seen = rt.block_on(async {
            let turn = std::time::Instant::now() + std::time::Duration::from_millis(30);
            loop {
                if pred(&rx.borrow_and_update().clone()) {
                    return true;
                }
                let left = turn.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return false;
                }
                let _ = tokio::time::timeout(left, rx.changed()).await;
            }
        });
        if seen {
            return;
        }
        if std::time::Instant::now() >= deadline {
            call_world::never(client, what);
        }
        cx.executor().advance_clock(moved.elapsed());
        moved = std::time::Instant::now();
    }
}

fn phase_of(client: &dilla_client::Client) -> CallPhase {
    client.state().borrow().voice.call.phase
}

/// Opens a window whose voice area follows `client`, as its shell does.
fn window_for(
    cx: &mut TestAppContext,
    client: &Rc<dilla_client::Client>,
) -> gpui::WindowHandle<Host> {
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    let state = client.state().borrow().clone();
    cx.update(|cx| voice::sync(id, state, Some(client), cx));
    w
}

/// The app's own voice join (the voice row's join, its media session on the system's sound devices) in a `wss://` room,
/// as every real instance hands out: the media comes up (its ping is read) and nothing says "Could not join voice". The
/// macOS join of 2026-11-16 failed here: the livekit build had no TLS, and every `ws://` test passed. The media layer's
/// own words for a failure (`voice: the call's media did not start: ...`) are printed ([`call_world::keep_warnings`]).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_app_joins_a_wss_room(cx: &mut TestAppContext) {
    let w = call_world_on("t-wss-join", true);
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    let s = w.rt.block_on(until(
        &w.alice,
        "alice's media is up in the wss room (its ping is read), or it failed",
        |s| {
            s.voice.notice == Some(dilla_client::state::voice::VoiceNotice::MediaFailed)
                || (s.voice.call.phase == CallPhase::In && s.voice.call.ping_ms.is_some())
        },
    ));
    assert_ne!(
        s.voice.notice,
        Some(dilla_client::state::voice::VoiceNotice::MediaFailed),
        "the call's media did not start in a wss:// room (\"Could not join voice\"); the media layer's warning is above"
    );
    assert_eq!(s.voice.call.phase, CallPhase::In);
    let link = w
        .alice
        .voice()
        .media()
        .borrow()
        .clone()
        .expect("a media link");
    assert!(
        link.url.starts_with("wss://"),
        "the room is wss://, not {}",
        link.url
    );
}

/// What the instance's diagnostics say of the calls: how many reports it took, and the frames encrypted in all of them.
fn calls_check(admin: &mut dilla_testkit::HttpDs) -> (u64, u64) {
    let checks = admin.admin_diagnostics().expect("the diagnostics");
    let (_, _, detail) = checks
        .iter()
        .find(|(name, ..)| name == "calls")
        .expect("the calls check");
    // The number before `what`.
    let before = |what: &str| {
        detail.split_once(what).map_or(0, |(head, _)| {
            head.split_whitespace()
                .next_back()
                .and_then(|n| n.parse().ok())
                .expect("a number")
        })
    };
    (before(" reports in"), before(" frames encrypted"))
}

/// The call statistics the app's own media loop sends (`screens/voice/stats_report.rs`), as the instance's admin reads
/// them: the frames of three reports add up to what the call encrypted (running totals would add up to more), and the
/// next call's first report has that call's frames only (counted from the first call's totals it would have none).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_instance_adds_a_call_s_reports_up_to_what_it_encrypted(cx: &mut TestAppContext) {
    let tag = "t-call-stats";
    let w = call_world_from(tag, call_world::start_host_admin, false);
    let root = w.rt.block_on(call_world::sign_up(
        &w._host,
        &w._host.invites[0],
        "root",
        tag,
    ));
    let mut admin = call_world::ds_of(&w._host, &root);
    let router = dilla_media::transform::Router::get().expect("the dilla frame hook installs");
    let encrypted = || {
        router
            .live_stats()
            .map_or(0, |s| s.encrypted.values().sum::<u64>())
    };
    // Waits for the instance's report `n`: the frames in its reports, and those the call had encrypted by then.
    let mut taken = |n: u64| {
        let deadline = std::time::Instant::now() + CALL_WAIT;
        loop {
            let (reports, frames) = calls_check(&mut admin);
            if reports >= n {
                assert_eq!(reports, n);
                // The instance's clock is the test's: the five seconds it wants between two reports pass here.
                call_world::advance_clock(&w._host.control, 10, false);
                return (frames, encrypted());
            }
            assert!(
                std::time::Instant::now() < deadline,
                "report {n} was never taken"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    pump(cx, &w.rt, &w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    taken(1);
    let (_, by_second) = taken(2);
    let (first_call, by_third) = taken(3);
    assert!(by_second > 0, "the call encrypts");
    assert!(
        (by_second..=by_third).contains(&first_call),
        "{first_call} reported, {by_second} to {by_third} encrypted"
    );

    let _ = w.rt.block_on(w.alice.voice().leave());
    pump(cx, &w.rt, &w.alice, "alice left", |s| {
        s.voice.call.phase == CallPhase::Idle
    });
    let s = w.alice.state().borrow().clone();
    cx.update(|cx| {
        voice::sync(wa, s, Some(&w.alice), cx);
        voice::join(w.voice, wa, cx);
    });
    pump(cx, &w.rt, &w.alice, "alice is in the next call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    let (both, encrypted) = taken(4);
    assert!(
        (1..=encrypted).contains(&(both - first_call)),
        "{} reported, {encrypted} encrypted",
        both - first_call
    );
}

/// Review I4: closing the window of a call leaves the call at once (no other shell needs to sync): the media link is
/// cut, the client publishes Idle, and the window's media session is dropped.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn closing_the_window_leaves_its_call(cx: &mut TestAppContext) {
    let w = call_world("t-close-call");
    cx.update(dilla_desktop::install);
    // The app's close hook (installed with the manager, as the shipping app does).
    cx.update(|cx| {
        dilla_desktop::windows::open_manager(cx, &dilla_desktop::Launch::empty(), false)
            .expect("the manager opens")
    });
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .map(|s| Rc::downgrade(&s))
        .expect("the window's media session");
    a.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    // At once: the leave is the close's own, not the instance's eventual timeout of a silent device.
    w.rt.block_on(until_within(
        &w.alice,
        "the closed window's call is left at once",
        std::time::Duration::from_secs(3),
        |s| s.voice.call.phase == CallPhase::Idle,
    ));
    assert!(
        w.alice.voice().media().borrow().is_none(),
        "the media link is cut"
    );
    assert!(session.upgrade().is_none(), "the media session is dropped");
    assert!(cx.update(|cx: &mut App| voice::ui_of(wa, cx).is_none()));
}

/// A call left from the dock releases its media in this process: its room is closed, so its PeerConnection and every
/// transceiver's frame transformer go with it (`dilla_media::ffi::live_transformers`). Before livekit 0.11 a closed
/// room's remote participants kept the engine and its PeerConnection alive for the life of the process.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn leaving_from_the_dock_releases_the_call_media(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let w = call_world("t-dock-leave");
    cx.update(dilla_desktop::install);
    // The test clock stands still, so the panel's grow would hold it at 0px and its leave would be clipped away: the
    // panel is drawn at rest.
    cx.update(|cx| cx.set_reduce_motion(true));
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    let s = w.rt.block_on(until(
        &w.alice,
        "alice's media is up (its ping is read)",
        |s| s.voice.call.phase == CallPhase::In && s.voice.call.ping_ms.is_some(),
    ));
    assert!(
        dilla_media::ffi::live_transformers() > 0,
        "the call's PeerConnection holds its transformers"
    );
    let vcx = &mut VisualTestContext::from_window(a.into(), cx);
    vcx.update(|window, cx| {
        voice::sync(wa, s, Some(&w.alice), cx);
        window.refresh();
    });
    vcx.run_until_parked();
    let leave = vcx
        .debug_bounds("voice-leave")
        .expect("the dock's leave")
        .center();
    let dock = vcx.debug_bounds("voice-dock").expect("the panel");
    assert!(dock.contains(&leave), "the leave is inside the drawn panel");
    vcx.simulate_click(leave, gpui::Modifiers::none());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        vcx.run_until_parked();
        let live = dilla_media::ffi::live_transformers();
        if live == 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{live} frame transformers still alive 5 s after the dock's leave"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    w.rt.block_on(until(&w.alice, "alice's call is left", |s| {
        s.voice.call.phase == CallPhase::Idle
    }));
}

/// R2, R4: the panel's noise button, through a running client: a press turns noise suppression Off and the next press
/// brings back the mode it turned off. The published `voice_prefs.values.noise` follows each press.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_panel_noise_button_flips_the_saved_mode(cx: &mut TestAppContext) {
    use dilla_client::features::voice_prefs::{NoisePreference, Setting};
    let w = call_world("t-panel-noise");
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    w.alice
        .voice_prefs()
        .set(Setting::Noise(NoisePreference::Automatic))
        .expect("the mode is saved");
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    let vcx = &mut VisualTestContext::from_window(a.into(), cx);
    // The panel is drawn for a call that is not idle: alice's own state, as if she were in the voice channel.
    let in_call = |client: &dilla_client::Client, voice: ChannelId| {
        let mut s = AppState::clone(&client.state().borrow());
        s.voice.call = OwnCall {
            phase: CallPhase::In,
            channel: Some(voice),
            ..OwnCall::default()
        };
        Arc::new(s)
    };
    for want in [NoisePreference::Off, NoisePreference::Automatic] {
        let s = in_call(&w.alice, w.voice);
        vcx.update(|window, cx| {
            voice::sync(wa, s, Some(&w.alice), cx);
            window.refresh();
        });
        vcx.run_until_parked();
        let at = vcx
            .debug_bounds("voice-dock-noise")
            .expect("the panel's noise button")
            .center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
        w.rt.block_on(until(&w.alice, "the published noise mode", |s| {
            s.voice_prefs.values.noise == want
        }));
    }
}

/// Review N3: one call per device. Alice's window is in the call; a join in bob's window (another instance's) leaves
/// alice's call first, through alice's own client.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_join_in_another_window_leaves_this_window_s_call(cx: &mut TestAppContext) {
    let w = call_world("t-one-call");
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let b = window_for(cx, &w.bob);
    let (wa, wb) = (a.window_id(), b.window_id());
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    assert_eq!(
        cx.update(|cx: &mut App| voice::client_of(wa, cx).map(|c| Rc::ptr_eq(&c, &w.alice))),
        Some(true),
        "A's area acts through A's client"
    );
    // B's join right away: B's window has not synced alice's new state, the client's own state says she is in.
    cx.update(|cx| voice::join(w.voice, wb, cx));
    w.rt.block_on(until(&w.alice, "alice's call is left", |s| {
        s.voice.call.phase == CallPhase::Idle
    }));
    pump(cx, &w.rt, &w.bob, "bob is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    assert_eq!(phase_of(&w.alice), CallPhase::Idle);
}

/// The files under `dir` that hold one of `words`, and how many files there are.
fn files_with(dir: &std::path::Path, words: &[&str]) -> (Vec<std::path::PathBuf>, usize) {
    let (mut found, mut files, mut dirs) = (Vec::new(), 0, vec![dir.to_owned()]);
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            // A file that went meanwhile holds nothing.
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            files += 1;
            let holds = |w: &&str| bytes.windows(w.len()).any(|b| b == w.as_bytes());
            if words.iter().any(holds) {
                found.push(path);
            }
        }
    }
    (found, files)
}

/// The chat of a call between two windows of the app: what one writes the other shows, joining again shows nothing of it,
/// and neither the clients' files nor any log line holds it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn two_windows_chat_in_a_call(cx: &mut TestAppContext) {
    use dilla_desktop::screens::shell::{Clock, ShellView};
    const LINES: [&str; 2] = ["supper-at-seven-pelargonium", "bring-the-rhubarb-xylophone"];
    let w = call_world("t-call-chat");
    call_world::watch_the_log(&LINES);
    cx.update(dilla_desktop::install);
    let clients = [w.alice.clone(), w.bob.clone()];
    let join = || {
        for c in &clients {
            w.rt.block_on(c.voice().join(w.voice))
                .unwrap()
                .expect("the join");
        }
        for c in &clients {
            w.rt.block_on(until(c, "both are in the call group", |s| {
                s.voice.call.roster.len() == 2
            }));
        }
    };
    join();
    let windows = clients.each_ref().map(|c| {
        let (client, voice) = (c.clone(), w.voice);
        let window = cx.add_window(move |window, cx| {
            // The process has media for one call, and the chat needs none.
            voice::set_test_client(window.window_handle().window_id(), client.clone(), cx);
            let state = client.state().borrow().clone();
            ShellView::new(state, Some(client), Some(voice), Clock::Local, window, cx)
        });
        (window, VisualTestContext::from_window(window.into(), cx))
    });
    let [(a, mut a_cx), (b, mut b_cx)] = windows;
    // What the app's own loop does with each new state.
    let show = |i: usize, vcx: &mut VisualTestContext| {
        let state = clients[i].state().borrow().clone();
        let shell = [a, b][i];
        shell
            .update(vcx, |s, _, cx| s.set_state(state, cx))
            .unwrap();
        for _ in 0..2 {
            vcx.update(|window, _| {
                window.activate_a11y_for_test();
                window.refresh();
            });
            vcx.run_until_parked();
        }
    };
    let reads = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let mut nodes = tree.nodes.iter();
            nodes.any(|(_, n)| {
                [n.label(), n.value()]
                    .into_iter()
                    .flatten()
                    .any(|t| t.contains(text))
            })
        })
    };
    let mut views = [&mut a_cx, &mut b_cx];
    for (i, vcx) in views.iter_mut().enumerate() {
        vcx.update(|window, _| window.activate_window());
        vcx.simulate_resize(gpui::size(gpui::px(1240.0), gpui::px(800.0)));
        show(i, vcx);
        let button = vcx.debug_bounds("header-chat").expect("the Chat button");
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        show(i, vcx);
        assert!(vcx.debug_bounds("call-chat-log").is_some(), "the pane");
    }
    for (from, text) in LINES.into_iter().enumerate() {
        let vcx = &mut *views[from];
        vcx.update(|window, _| window.activate_window());
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
        for (i, vcx) in views.iter_mut().enumerate() {
            w.rt.block_on(until(&clients[i], "the line is there", |s| {
                let mut lines = s.voice.chat.lines.iter();
                lines.any(|l| l.text.as_str() == text && l.log_seq.is_some())
            }));
            show(i, vcx);
            assert!(reads(vcx, text), "{i} shows line {from}");
        }
    }
    for c in &clients {
        w.rt.block_on(c.voice().leave())
            .unwrap()
            .expect("the leave");
    }
    join();
    for (i, vcx) in views.iter_mut().enumerate() {
        show(i, vcx);
        assert!(vcx.debug_bounds("call-chat-log").is_some(), "{i}: open");
        for text in LINES {
            assert!(!reads(vcx, text), "{i}: gone");
        }
    }
    // A message of a text channel is kept, so the search of the stores finds what they hold.
    const KEPT: &str = "a-message-of-the-channel-that-is-kept";
    let general = {
        let state = w.alice.state().borrow().clone();
        let mut channels = state.channels.iter();
        channels.find(|c| c.name == "general").expect("general").id
    };
    for c in &clients {
        w.rt.block_on(c.open_channel(general))
            .unwrap()
            .expect("opened");
    }
    w.rt.block_on(w.alice.send_text(general, KEPT.into()))
        .unwrap()
        .expect("sent");
    let (kept, late) = (&w.people, std::time::Instant::now() + CALL_WAIT);
    while !kept
        .iter()
        .all(|p| !call_world::store_columns_with(p, &[KEPT]).is_empty())
    {
        assert!(std::time::Instant::now() < late, "both stores have it");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for person in kept {
        let found = call_world::store_columns_with(person, &LINES);
        assert!(found.is_empty(), "in the store: {found:?}");
        // The store's own file is sealed: this is for the files beside it.
        let (found, files) = files_with(&person.cfg.data_dir, &LINES);
        assert!(files > 0, "there are files");
        assert!(found.is_empty(), "{found:?}");
    }
    assert!(
        call_world::log_lines_with_them().is_empty(),
        "{:?}",
        call_world::log_lines_with_them()
    );
}

/// Task 28 item 3: quitting the app leaves the live calls (the leave sends the voice Remove to the instance), waiting
/// for the leaves a bounded time: the leave has answered once the quit goes on.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn quitting_leaves_the_live_call(cx: &mut TestAppContext) {
    let w = call_world("t-quit-call");
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    // Bob is in the call too (signalling only: the process's one media slot is alice's), so alice is not alone and
    // her leave is her voice Remove, which bob commits.
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let alice_device = DeviceId(w.alice.state().borrow().account.device_id.unwrap().0);
    w.rt.block_on(until(&w.bob, "bob keys alice's leaf", |s| {
        s.voice.call.roster.iter().any(|r| r.1 == alice_device)
    }));
    // Review L I3 / HL I2: the quit's answer is the leaves' outcome, not only that they answered: `leave` answers Ok
    // only once the instance acknowledged the voice Remove (`calls.leave`), so a Remove that fails fails this.
    // The state's publisher is busy meanwhile: a quit does not wait for it, so the state says it a moment later.
    let busy = w.alice.hold_publisher();
    assert!(
        cx.update(voice::on_quit),
        "the call's leave answered Ok within the quit's wait"
    );
    assert!(
        w.alice.voice().media().borrow().is_none(),
        "the media link is cut"
    );
    drop(busy);
    w.rt.block_on(until(&w.alice, "alice's call is left", |s| {
        s.voice.call.phase == CallPhase::Idle
    }));
    // The Remove reached the instance: bob, the call's other member, commits it and alice's leaf leaves his roster.
    w.rt.block_on(until(
        &w.bob,
        "alice's device leaves bob's call roster",
        |s| {
            s.voice.call.phase == CallPhase::In
                && !s.voice.call.roster.iter().any(|r| r.1 == alice_device)
        },
    ));
}

/// #238 (the nightly of 2026-12-07, run 47910616707, `quitting_leaves_the_live_call`): a leave cuts the media first,
/// so the room reports the device gone and the instance proposes the Remove of its leaf at once; the call's other
/// member may commit that Remove before the leave posts its own self-Remove. That self-Remove is then refused for its
/// epoch, and the leave's catch-up cannot show the removal: the instance sends the commit only to the members left and
/// answers the removed device's reads 404 `E_NOT_FOUND`. The leaf is out all the same, so the leave answers `Ok`. The
/// leave is held at its self-Remove until bob has committed the Remove.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_whose_leaf_was_removed_first_answers_ok(cx: &mut TestAppContext) {
    let w = call_world("t-leave-removed");
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    // Her media is in the room, so its leave there is reported.
    w.rt.block_on(until(&w.alice, "alice's media is up", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.ping_ms.is_some()
    }));
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let alice_device = DeviceId(w.alice.state().borrow().account.device_id.unwrap().0);
    w.rt.block_on(until(&w.bob, "bob keys alice's leaf", |s| {
        s.voice.call.roster.iter().any(|r| r.1 == alice_device)
    }));
    let (reached, release) = w.alice.voice().hold_next_leave();
    let mut left = w.alice.voice().leave();
    w.rt.block_on(async {
        tokio::time::timeout(CALL_WAIT, reached)
            .await
            .expect("the leave reaches its self-Remove")
            .unwrap();
    });
    // Her media left the room: the instance proposes the Remove of her leaf, and bob commits it.
    w.rt.block_on(until(
        &w.bob,
        "bob commits the Remove of alice's leaf",
        |s| !s.voice.call.roster.iter().any(|r| r.1 == alice_device),
    ));
    let _ = release.send(());
    let answer = w.rt.block_on(async {
        tokio::time::timeout(CALL_WAIT, &mut left)
            .await
            .expect("the leave answers once let go")
    });
    assert!(
        matches!(answer, Ok(Ok(()))),
        "a leave whose leaf another member removed first is acknowledged: {answer:?}"
    );
    w.rt.block_on(until(&w.alice, "alice's call is left", |s| {
        s.voice.call.phase == CallPhase::Idle
    }));
}

/// Another device removes this one while it is in a call: the microphone is closed when the signed-out screen shows, and
/// that waits for nobody (the leave is held before it asks the instance anything).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_removed_device_in_a_call_closes_its_microphone(cx: &mut TestAppContext) {
    a_client_ends_in_a_call(cx, "t-removed-call", true);
}

/// A client that fails in a call leaves it. Its room does not end by itself then, as a removed device's does, so nothing
/// else would leave.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_failed_client_in_a_call_leaves_it(cx: &mut TestAppContext) {
    a_client_ends_in_a_call(cx, "t-failed-call", false);
}

fn a_client_ends_in_a_call(cx: &mut TestAppContext, tag: &str, removed: bool) {
    use dilla_client::testing::host as world;
    use dilla_desktop::{AppView, Launch, screens::boot::Boot};
    let _media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_sfu_host(tag);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", tag));
    world::community_with(&host, &ada, "Call", &[], &[(1, "room", None)]);
    world::clear_session(&ada);
    let second = rt.block_on(world::second_device(&host, &mut ada, tag));
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let root = ada.cfg.data_dir.ancestors().nth(2).unwrap().to_path_buf();
    let mut launch = Launch::live(Some(root), ada.kc.clone());
    launch.shipping = false;
    let window = cx.add_window(move |window, cx| AppView::new(launch, window, cx));
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let client = loop {
        cx.run_until_parked();
        let shell = window.read_with(cx, |a, _| a.shell()).unwrap();
        if let Some(client) = shell.and_then(|s| s.read_with(cx, |s, _| s.client().cloned())) {
            break client;
        }
        assert!(std::time::Instant::now() < deadline, "the shell showed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let room = |s: &AppState| {
        let mut rooms = s.channels.iter().filter(|c| c.name == "room");
        rooms.next().map(|c| c.id)
    };
    pump(cx, &rt, &client, "the voice channel is listed", |s| {
        room(s).is_some()
    });
    let room = room(&client.state().borrow()).unwrap();
    let id = window.window_id();
    cx.update(|cx| voice::join(room, id, cx));
    pump(cx, &rt, &client, "the call's media is up", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.ping_ms.is_some()
    });
    let session = cx.update(|cx| Rc::downgrade(&voice::session_of(id, cx).expect("media")));
    assert!(session.upgrade().is_some(), "the microphone is open");
    let (reached, release) = client.voice().hold_next_leave();
    if removed {
        let key = zeroize::Zeroizing::new(ada.recovery_key.clone());
        let answer = second.devices().revoke(DeviceId(ada.device_id), Some(key));
        rt.block_on(answer).unwrap().expect("it is removed");
    } else {
        client.fail_for_test();
    }
    drop(client);
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let said = |b: Option<Boot>| b.is_some_and(|b| !removed || b == Boot::Revoked);
    while !said(window.read_with(cx, |a, _| a.failure_boot()).unwrap()) {
        assert!(
            std::time::Instant::now() < deadline,
            "the screen of its end"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(session.upgrade().is_none(), "the microphone is closed");
    // It did leave: the others are told, if the instance still listens.
    let reached = rt.block_on(async { tokio::time::timeout(CALL_WAIT, reached).await });
    reached.expect("the leave ran").unwrap();
    drop(release);
    second.stop();
}

/// Re-review N1: removing an instance from the manager while its window is in a call leaves the call first, as Forget
/// and Sign out do: the others see the device go at once (its voice Remove), not after the instance notices a silent
/// device.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn removing_an_instance_in_a_call_leaves_the_call(cx: &mut TestAppContext) {
    use dilla_desktop::{AppView, Launch, windows};
    let tag = "t-remove-call";
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (_host, alice, bob, voice_channel) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let bob = call_world::sign_up(&host, &invite, "bob", tag).await;
        let (host, alice, bob, voice) = tokio::task::spawn_blocking(move || {
            let (_, v) = call_world::voice_community(&host, &alice, &[&bob]);
            call_world::clear_session(&alice);
            call_world::clear_session(&bob);
            (host, alice, bob, ChannelId(v))
        })
        .await
        .unwrap();
        let b = call_world::start(&bob).await;
        call_world::connected(&b).await;
        b.voice().start();
        (host, alice, b, voice)
    });
    let root = alice
        .cfg
        .data_dir
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .to_path_buf();
    let launch = Launch::live(Some(root), alice.kc.clone());
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();
    cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
        .expect("the instance window opens");
    let id = alice.cfg.id;
    // The shell shows on alice's client (the compact start window hands it to a workspace window).
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let (client, window) = loop {
        cx.run_until_parked();
        let shell = cx
            .windows()
            .iter()
            .filter_map(|w| w.downcast::<AppView>())
            .find(|w| {
                w.read_with(cx, |v, _| v.screen_name() == "shell")
                    .unwrap_or(false)
            });
        if let (Some(w), Some(c)) = (shell, cx.update(|cx| windows::running_client(cx, id))) {
            break (c, w.window_id());
        }
        assert!(std::time::Instant::now() < deadline, "the shell showed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    pump(cx, &rt, &client, "the voice channel is listed", |s| {
        s.channel(voice_channel).is_some()
    });
    cx.update(|cx| voice::join(voice_channel, window, cx));
    pump(cx, &rt, &client, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    // Bob is in the call too (signalling only: the process's one media slot is alice's), so alice's leave is her voice
    // Remove, which bob commits.
    rt.block_on(bob.voice().join(voice_channel))
        .unwrap()
        .expect("bob joins");
    let alice_device = DeviceId(client.state().borrow().account.device_id.unwrap().0);
    rt.block_on(until(&bob, "bob keys alice's leaf", |s| {
        s.voice.call.roster.iter().any(|r| r.1 == alice_device)
    }));
    drop(client);

    let manager = cx
        .update(|cx| windows::open_manager(cx, &launch, false))
        .expect("the manager opens");
    let index = manager
        .read_with(cx, |v, _| v.entries().iter().position(|e| e.id == id))
        .unwrap()
        .expect("the instance is listed");
    manager
        .update(cx, |view, _, cx| view.ask_remove(index, cx))
        .unwrap();
    manager
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    // At once: the leave is the Remove's own, not the instance's eventual timeout of a silent device.
    let left = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut moved = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        let gone = !bob
            .state()
            .borrow()
            .voice
            .call
            .roster
            .iter()
            .any(|r| r.1 == alice_device);
        if gone {
            break;
        }
        assert!(
            std::time::Instant::now() < left,
            "the removed device left bob's call roster at once"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
        cx.executor().advance_clock(moved.elapsed());
        moved = std::time::Instant::now();
    }
    // The removal still finishes: the instance is gone from the list.
    let done = std::time::Instant::now() + CALL_WAIT;
    loop {
        cx.run_until_parked();
        let listed = manager
            .read_with(cx, |v, _| v.entries().iter().any(|e| e.id == id))
            .unwrap();
        if !listed {
            break;
        }
        assert!(std::time::Instant::now() < done, "the removal finished");
        std::thread::sleep(std::time::Duration::from_millis(30));
        cx.executor().advance_clock(moved.elapsed());
        moved = std::time::Instant::now();
    }
    assert_eq!(
        manager
            .read_with(cx, |v, _| v.error().map(str::to_owned))
            .unwrap(),
        None
    );
    drop(bob);
    drop(media);
}

/// The app quits as at the end of a session: the system sends it both signals at once. One test of this process only: its
/// SIGTERM is the second for every other that watches.
#[cfg(target_os = "linux")]
fn log_out(cx: &mut TestAppContext) {
    use dilla_desktop::native::{NativeShell, signals};
    cx.update(signals::install);
    let both = format!("kill -HUP {0}; kill -TERM {0}", std::process::id());
    let sent = std::process::Command::new("sh")
        .args(["-c", &both])
        .status();
    assert!(sent.unwrap().success());
    let deadline = std::time::Instant::now() + CALL_WAIT;
    while !cx.update(|cx| NativeShell::is_quitting(cx)) {
        assert!(std::time::Instant::now() < deadline, "the app quits");
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.run_until_parked();
    }
}

#[cfg(not(target_os = "linux"))]
fn log_out(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::native::NativeShell::quit_now);
}

/// The person quits during a call while the store is held: the call's media ends before the wait for the store, which is
/// let go here only then. So a quit that waits first does not keep the text.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_quit_ends_the_call_before_it_waits_for_the_store(cx: &mut TestAppContext) {
    use dilla_desktop::{AppView, Launch, windows};
    let tag = "t-quit-held";
    let _media = media_slot();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = call_world::start_host_reachable(tag);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(call_world::sign_up(&host, &invite, "alice", tag));
    let (_, lounge) = call_world::voice_community(&host, &alice, &[]);
    let lounge = ChannelId(lounge);
    call_world::clear_session(&alice);
    let root = alice.cfg.data_dir.ancestors().nth(2).unwrap().to_path_buf();
    let launch = Launch::live(Some(root), alice.kc.clone());
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();
    cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
        .expect("the instance window opens");
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let (client, window) = loop {
        cx.run_until_parked();
        let shell = cx.windows().into_iter().find(|w| {
            let app = w.downcast::<AppView>();
            let shows = app.map(|w| w.read_with(cx, |v, _| v.screen_name() == "shell"));
            matches!(shows, Some(Ok(true)))
        });
        let client = cx.update(|cx| windows::running_client(cx, alice.cfg.id));
        if let (Some(w), Some(c)) = (shell, client) {
            break (c, w.window_id());
        }
        assert!(std::time::Instant::now() < deadline, "the shell showed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    pump(cx, &rt, &client, "the voice channel is listed", |s| {
        s.channel(lounge).is_some()
    });
    cx.update(|cx| voice::join(lounge, window, cx));
    pump(cx, &rt, &client, "the call's media is live", |s| {
        s.voice.call.phase == CallPhase::In && !media_free_within(std::time::Duration::ZERO)
    });

    let store = dilla_client::store::open_side_connection(&alice.cfg, alice.kc.as_ref()).unwrap();
    store.execute_batch("BEGIN IMMEDIATE").unwrap();
    client.drafts().set_channel(lounge, "typed at the end");
    drop(client);
    let held = std::thread::spawn(move || {
        let ended = media_free_within(voice::QUIT_WAIT * 2);
        store.execute_batch("COMMIT").unwrap();
        ended
    });
    log_out(cx);
    let kept = dilla_client::features::drafts::Drafts::stored(&alice.cfg, alice.kc.as_ref());
    let kept: Vec<_> = kept.into_iter().map(|(_, text)| text).collect();
    assert_eq!(kept, ["typed at the end"]);
    assert!(held.join().unwrap(), "the call's media ended");
}

/// Review L I3: a leave that answers an error, or whose answer is dropped, is no successful quit.
#[test]
fn a_failed_leave_fails_the_quit_s_wait() {
    let (tx, failed) = answer_pair();
    tx.send(Err(dilla_client::ClientError::Network("down".into())))
        .unwrap();
    assert!(!voice::wait_answers(
        vec![failed],
        std::time::Duration::from_secs(5)
    ));
    let (tx, closed) = answer_pair();
    drop(tx);
    assert!(!voice::wait_answers(
        vec![closed],
        std::time::Duration::from_secs(5)
    ));
}

/// Task 28 item 3: the quit's wait for the leaves is bounded: a leave that never answers does not hold the quit.
#[test]
fn the_quit_s_wait_for_the_leaves_is_bounded() {
    let (_tx, never) = answer_pair();
    let started = std::time::Instant::now();
    assert!(!voice::wait_answers(
        vec![never],
        std::time::Duration::from_millis(150)
    ));
    let took = started.elapsed();
    assert!(
        took >= std::time::Duration::from_millis(150) && took < std::time::Duration::from_secs(2)
    );
    let (tx, answered) = answer_pair();
    tx.send(Ok(())).unwrap();
    let (tx2, answered2) = answer_pair();
    tx2.send(Ok(())).unwrap();
    assert!(voice::wait_answers(
        vec![answered, answered2],
        std::time::Duration::from_secs(5)
    ));
}

// ---- the handover: another window's leave, then this window's join (Task 28 items 1 and 2) ------------------------

type Answer = tokio::sync::oneshot::Sender<Result<(), dilla_client::ClientError>>;
type Answered = tokio::sync::oneshot::Receiver<Result<(), dilla_client::ClientError>>;

fn answer_pair() -> (Answer, Answered) {
    tokio::sync::oneshot::channel()
}

/// A window with a voice area, as its shell syncs it.
fn handover_window(cx: &mut TestAppContext) -> (gpui::WindowHandle<Host>, WindowId) {
    cx.update(dilla_desktop::install);
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    cx.update(|cx| voice::sync(id, state(1), None, cx));
    (w, id)
}

/// What the handover did: started the join, undid it.
#[derive(Default)]
struct Did {
    started: std::cell::Cell<bool>,
    undone: std::cell::Cell<bool>,
}

fn start_and_undo(
    did: &Rc<Did>,
    join: Answered,
) -> (impl FnOnce() -> Answered + 'static, impl FnOnce() + 'static) {
    let (a, b) = (did.clone(), did.clone());
    (
        move || {
            a.started.set(true);
            join
        },
        move || b.undone.set(true),
    )
}

fn toast_in(cx: &mut TestAppContext, id: WindowId) -> Option<String> {
    cx.update(|cx| dilla_desktop_ui::components::toast::current_in(id, cx))
        .map(|t| t.to_string())
}

/// Task 28 item 1: another window's leave that never answers holds the join for a bounded time only; then the join is
/// dropped and the window says it could not join.
#[gpui::test]
fn a_leave_that_never_answers_ends_the_handover_with_an_error(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (_leave_tx, leave_rx) = answer_pair();
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, vec![leave_rx], start, undo, cx));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(voice::HANDOVER_WAIT - std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!did.started.get(), "the join waits for the leave");
    assert_eq!(toast_in(cx, id), None);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(
        !did.started.get(),
        "no join after a leave that never answered"
    );
    assert_eq!(
        toast_in(cx, id).as_deref(),
        Some(dilla_desktop::strings::t("voice.failed")),
        "the window says the join failed"
    );
}

/// Task 28 item 1: the leave answering starts the join; a join that errors is not silent.
#[gpui::test]
fn a_join_error_after_the_handover_is_shown(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (leave_tx, leave_rx) = answer_pair();
    let (join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, vec![leave_rx], start, undo, cx));
    cx.run_until_parked();
    assert!(!did.started.get());
    leave_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.started.get(), "the join starts once the leave answered");
    join_tx
        .send(Err(dilla_client::ClientError::UnknownChannel))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        toast_in(cx, id).as_deref(),
        Some(dilla_desktop::strings::t("voice.failed"))
    );
    assert!(!did.undone.get());
}

/// The router-busy flake of `a_join_in_another_window_leaves_this_window_s_call`: the other window's leave answered,
/// but its call's media (here a join still connecting) holds the process's media router until its own session's
/// runtime drops it. The join waits for that media to end; started before, its media failed with `E_CALL_BUSY`.
#[gpui::test]
fn the_handover_waits_for_the_left_call_s_media_to_end(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (leave_tx, leave_rx) = answer_pair();
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    let live = Rc::new(std::cell::Cell::new(true));
    let media = live.clone();
    cx.update(|cx| {
        voice::handover_after_media(id, vec![leave_rx], move || media.get(), start, undo, cx)
    });
    leave_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(
        !did.started.get(),
        "the leave answered, but the left call's media is still live: no join yet"
    );
    live.set(false);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.started.get(), "the join starts once that media ended");
    assert_eq!(toast_in(cx, id), None);
}

/// Call fix round B1: a join in a window whose own last call is still closing its room waits for that close: the
/// join's first route is not called until the room has closed (a rejoin never starts beside its own old room).
#[gpui::test]
fn a_rejoin_waits_for_its_own_old_room_to_close(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    let room = Rc::new(std::cell::Cell::new(true));
    cx.update(|cx| voice::put_test_room_open(id, room.clone(), cx));
    let waits = cx.update(|cx| voice::rooms_open_for_join(id, VOICE, cx));
    cx.update(|cx| voice::handover_after_media(id, Vec::new(), waits, start, undo, cx));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(
        !did.started.get(),
        "the window's own old room is still closing: no join yet"
    );
    room.set(false);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.started.get(), "the join starts once that room closed");
    assert_eq!(toast_in(cx, id), None);
}

/// Call fix review I2: the window's own leave (a channel switch) is outside [`voice::HANDOVER_WAIT`]: a leave that
/// takes longer (a cancelled join's teardown, catch-ups, a slow link) still lets the join start once it answered,
/// where it used to fail with "Could not join voice". The own room's close after it is still bounded.
#[gpui::test]
fn a_slow_own_leave_is_outside_the_handover_bound(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (own_tx, own_rx) = answer_pair();
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| {
        voice::handover_after_own_leave(id, own_rx, Vec::new(), || false, start, undo, cx)
    });
    cx.run_until_parked();
    cx.executor().advance_clock(voice::HANDOVER_WAIT * 2);
    cx.run_until_parked();
    assert!(!did.started.get(), "the join waits for its own leave");
    assert_eq!(
        toast_in(cx, id),
        None,
        "no failure while the own leave runs"
    );
    own_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(
        did.started.get(),
        "the join starts once its own leave answered"
    );
    assert_eq!(toast_in(cx, id), None);
}

/// Call fix review I2: after the own leave answered, the own room's close still holds the join for
/// [`voice::HANDOVER_WAIT`] at most (the time the own leave took does not count against it).
#[gpui::test]
fn the_own_room_s_close_is_bounded_after_a_slow_own_leave(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (own_tx, own_rx) = answer_pair();
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    let room = Rc::new(std::cell::Cell::new(true));
    let open = room.clone();
    cx.update(|cx| {
        voice::handover_after_own_leave(id, own_rx, Vec::new(), move || open.get(), start, undo, cx)
    });
    cx.executor().advance_clock(voice::HANDOVER_WAIT * 2);
    cx.run_until_parked();
    own_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!did.started.get(), "the room still closes");
    assert_eq!(toast_in(cx, id), None, "within the bound");
    room.set(false);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.started.get(), "the join starts once the room closed");
}

/// Call fix review I2 and m3, through the app's real wiring (a real instance, the window's media session): alice is in
/// one voice channel and joins another while her own leave is held (slower than [`voice::HANDOVER_WAIT`]). The join is
/// not dropped; once the leave goes on, she is in the new channel and its media comes up (the old room closed first).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn switching_channels_with_a_slow_own_leave_joins_the_new_channel(cx: &mut TestAppContext) {
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tag = "cf-switch";
    let (_host, alice, voice_a, voice_b) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let (host, alice, a, b) = tokio::task::spawn_blocking(move || {
            let (c, a) = call_world::voice_community(&host, &alice, &[]);
            let (b, _, _) = call_world::ds_of(&host, &alice)
                .create_channel(&c, 1, "upstairs")
                .unwrap();
            call_world::clear_session(&alice);
            (host, alice, ChannelId(a), ChannelId(b))
        })
        .await
        .unwrap();
        let client = call_world::start(&alice).await;
        call_world::connected(&client).await;
        client.voice().start();
        until(&client, "both voice channels are listed", |s| {
            s.channel(a).is_some() && s.channel(b).is_some()
        })
        .await;
        (host, client, a, b)
    });
    let alice = Rc::new(alice);
    // T16: what the join and leave sounds would play, decided as `ring::effects::watch_instance` decides them.
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let (heard, mut rx) = (heard.clone(), alice.state());
        rt.spawn(async move {
            let mut cue_state = voice::cues::CueState::default();
            loop {
                let now = rx.borrow_and_update().clone();
                let cues = voice::cues::voice_cues(
                    &mut cue_state,
                    &now.voice,
                    now.account.user_id,
                    &|_| false,
                    true,
                    false,
                );
                heard.lock().unwrap().extend(cues);
                if rx.changed().await.is_err() {
                    break;
                }
            }
        });
    }
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(voice_a, wa, cx));
    cx.run_until_parked();
    rt.block_on(until(
        &alice,
        "alice's media is up in the first room",
        |s| {
            s.voice.call.phase == CallPhase::In
                && s.voice.call.channel == Some(voice_a)
                && s.voice.call.ping_ms.is_some()
        },
    ));
    let (_reached, release) = alice.voice().hold_next_leave();
    cx.update(|cx| voice::join(voice_b, wa, cx));
    // Longer than the handover's bound, in real time (the UI's clock follows it).
    let held = std::time::Instant::now() + voice::HANDOVER_WAIT + std::time::Duration::from_secs(2);
    let mut moved = std::time::Instant::now();
    while std::time::Instant::now() < held {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.executor().advance_clock(moved.elapsed());
        moved = std::time::Instant::now();
    }
    assert_eq!(
        toast_in(cx, wa),
        None,
        "the join is not dropped while its own leave runs"
    );
    assert_ne!(
        alice.state().borrow().voice.call.channel,
        Some(voice_b),
        "the join waits for the own leave"
    );
    drop(release);
    pump(cx, &rt, &alice, "alice is in the second room", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.channel == Some(voice_b)
    });
    let s = rt.block_on(until(
        &alice,
        "the second room's media is up (its ping is read)",
        |s| s.voice.call.channel == Some(voice_b) && s.voice.call.ping_ms.is_some(),
    ));
    assert_ne!(
        s.voice.notice,
        Some(dilla_client::state::voice::VoiceNotice::MediaFailed)
    );
    assert_eq!(toast_in(cx, wa), None);
    // T16-a: the move made by the real handover (leave, then join) sounded the join of each room, and no leave.
    use dilla_desktop::screens::voice_settings::sounds::SoundKind;
    // The second join's sound may still be on its way when the media is up: a bounded poll, then the exact list.
    let until_heard = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while heard.lock().unwrap().len() < 2 && std::time::Instant::now() < until_heard {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(
        *heard.lock().unwrap(),
        [SoundKind::Join, SoundKind::Join],
        "a move plays the join only"
    );
    // A real leave sounds once.
    rt.block_on(alice.voice().leave()).unwrap().unwrap();
    rt.block_on(async {
        for _ in 0..100 {
            if heard.lock().unwrap().len() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    assert_eq!(
        *heard.lock().unwrap(),
        [SoundKind::Join, SoundKind::Join, SoundKind::Leave],
        "a real leave sounds once"
    );
    drop(alice);
    drop(rt);
    drop(media);
}

/// T16: a move whose join never starts (here: a newer join of this device took the handover, so the first is
/// cancelled once its own leave answered) still ends: the pending move settles and the leave sounds, once.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_move_whose_join_is_cancelled_sounds_the_leave(cx: &mut TestAppContext) {
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tag = "cf-move-cancel";
    let (_host, alice, voice_a, voice_b) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let (host, alice, a, b) = tokio::task::spawn_blocking(move || {
            let (c, a) = call_world::voice_community(&host, &alice, &[]);
            let (b, _, _) = call_world::ds_of(&host, &alice)
                .create_channel(&c, 1, "upstairs")
                .unwrap();
            call_world::clear_session(&alice);
            (host, alice, ChannelId(a), ChannelId(b))
        })
        .await
        .unwrap();
        let client = call_world::start(&alice).await;
        call_world::connected(&client).await;
        client.voice().start();
        until(&client, "both voice channels are listed", |s| {
            s.channel(a).is_some() && s.channel(b).is_some()
        })
        .await;
        (host, client, a, b)
    });
    let alice = Rc::new(alice);
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let (heard, mut rx) = (heard.clone(), alice.state());
        rt.spawn(async move {
            let mut cue_state = voice::cues::CueState::default();
            loop {
                let now = rx.borrow_and_update().clone();
                let cues = voice::cues::voice_cues(
                    &mut cue_state,
                    &now.voice,
                    now.account.user_id,
                    &|_| false,
                    true,
                    false,
                );
                heard.lock().unwrap().extend(cues);
                if rx.changed().await.is_err() {
                    break;
                }
            }
        });
    }
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(voice_a, wa, cx));
    cx.run_until_parked();
    rt.block_on(until(&alice, "alice's media is up", |s| {
        s.voice.call.phase == CallPhase::In
            && s.voice.call.channel == Some(voice_a)
            && s.voice.call.ping_ms.is_some()
    }));
    let (_reached, release) = alice.voice().hold_next_leave();
    cx.update(|cx| voice::join(voice_b, wa, cx));
    pump(
        cx,
        &rt,
        &alice,
        "the move's leave publishes its Idle",
        |s| s.voice.call.phase == CallPhase::Idle && s.voice.call.next == Some(voice_b),
    );
    // A newer join of the device (to a channel that does not exist, so nothing it publishes ends the move) takes the
    // handover: the first join is cancelled and never starts.
    cx.update(|cx| voice::join(ChannelId([77; 16]), wa, cx));
    cx.run_until_parked();
    drop(release);
    pump(cx, &rt, &alice, "the pending move settles", |s| {
        s.voice.call.phase == CallPhase::Idle && s.voice.call.next.is_none()
    });
    rt.block_on(async {
        for _ in 0..100 {
            if heard.lock().unwrap().len() == 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    use dilla_desktop::screens::voice_settings::sounds::SoundKind;
    assert_eq!(
        *heard.lock().unwrap(),
        [SoundKind::Join, SoundKind::Leave],
        "the call really ended: the leave sounds once"
    );
    drop(alice);
    drop(rt);
    drop(media);
}

/// Call fix round B1: what a join does first about its own window's call. A call elsewhere is left before the join
/// starts, so its room's close can be waited for; a join of the call it is already in leaves nothing (it is a no-op).
#[test]
fn a_join_leaves_its_own_window_s_other_call_first() {
    let ch = VOICE;
    let other = ChannelId([99; 16]);
    let mut s = (*state(1)).clone();
    s.voice.call = OwnCall::default();
    assert_eq!(voice::own_call_before_join(&s, ch), voice::OwnFirst::Wait);
    for phase in [
        CallPhase::Joining,
        CallPhase::WaitingForRemove,
        CallPhase::In,
    ] {
        s.voice.call = OwnCall {
            phase,
            channel: Some(other),
            ..OwnCall::default()
        };
        assert_eq!(
            voice::own_call_before_join(&s, ch),
            voice::OwnFirst::Leave,
            "{phase:?}"
        );
        s.voice.call.channel = Some(ch);
        assert_eq!(
            voice::own_call_before_join(&s, ch),
            voice::OwnFirst::Nothing,
            "{phase:?}"
        );
    }
}

/// A left call's media that never ends holds the join for [`voice::HANDOVER_WAIT`] only, as a leave that never
/// answers does: the join is dropped and the window says it could not join.
#[gpui::test]
fn media_that_never_ends_drops_the_join_after_the_handover_wait(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover_after_media(id, Vec::new(), || true, start, undo, cx));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(voice::HANDOVER_WAIT + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(
        !did.started.get(),
        "no join while the other call's media is live"
    );
    assert_eq!(
        toast_in(cx, id).as_deref(),
        Some(dilla_desktop::strings::t("voice.failed")),
        "the window says the join failed"
    );
}

/// Task 28 item 2: a window that closes while another window's leave is pending starts no join.
#[gpui::test]
fn a_window_closed_before_the_handover_starts_no_join(cx: &mut TestAppContext) {
    let (w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (leave_tx, leave_rx) = answer_pair();
    let (_join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, vec![leave_rx], start, undo, cx));
    cx.run_until_parked();
    w.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.update(|cx| voice::window_closed(id, cx));
    leave_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!did.started.get(), "no join for a closed window");
}

/// Task 28 item 2: a join that lands after its window closed is left at once (else the client stays in a call with no
/// voice area, the mic closed).
#[gpui::test]
fn a_join_that_lands_after_its_window_closed_is_left(cx: &mut TestAppContext) {
    let (w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, Vec::new(), start, undo, cx));
    cx.run_until_parked();
    assert!(did.started.get(), "no other call: the join starts at once");
    w.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.update(|cx| voice::window_closed(id, cx));
    join_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.undone.get(), "the late join is left");
}

/// Task 28 item 2: a join that lands while its window is open stays.
#[gpui::test]
fn a_join_that_lands_in_an_open_window_stays(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, Vec::new(), start, undo, cx));
    join_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(did.started.get());
    assert!(!did.undone.get());
    assert_eq!(toast_in(cx, id), None);
}

/// Alice's device's flags in the voice channel's roster as `client` holds it (0 when she is not listed).
fn flags_of(client: &dilla_client::Client, voice: ChannelId, device: [u8; 16]) -> u8 {
    client
        .state()
        .borrow()
        .voice
        .participants(voice)
        .iter()
        .find(|p| p.device_id == DeviceId(device))
        .map_or(0, |p| p.flags)
}

/// e2e/voice/controls.spec.ts, "Control+Shift+M and Control+Shift+D show alice muted and deafened to bob; push to talk
/// sends only while held" (the shortcut half; push to talk is held by the tests above): in a call with bob, alice's
/// window takes Ctrl+Shift+M and bob's roster shows her muted; again, unmuted. Ctrl+Shift+D deafens her as bob sees it,
/// and again undeafens.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn control_shift_m_and_d_show_muted_and_deafened_to_the_peer(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let w = call_world("t28-mute-keys");
    cx.update(dilla_desktop::install);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    // No other call: the handover starts the join in its first turn.
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let alice_device = w.alice.state().borrow().account.device_id.unwrap().0;
    w.rt.block_on(until(&w.bob, "bob lists alice in the call", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.device_id == DeviceId(alice_device))
    }));
    // Each press reads the window's view of the call, as the shell keeps it in sync with the client.
    let sync = |cx: &mut TestAppContext| {
        let state = w.alice.state().borrow().clone();
        cx.update(|cx| voice::sync(wa, state, Some(&w.alice), cx));
        cx.run_until_parked();
    };
    let press_and_see = |cx: &mut TestAppContext, key: &str, bit: u8, on: bool, what: &str| {
        sync(cx);
        cx.simulate_keystrokes(a.into(), key);
        cx.run_until_parked();
        w.rt.block_on(until(&w.bob, what, |_| {
            (flags_of(&w.bob, w.voice, alice_device) & bit != 0) == on
        }));
        // The client's own state follows too, so the next press reads it.
        w.rt.block_on(until(&w.alice, what, |s| {
            s.voice
                .participants(w.voice)
                .iter()
                .any(|p| p.own && (p.flags & bit != 0) == on)
        }));
    };
    assert_eq!(
        flags_of(&w.bob, w.voice, alice_device) & flags::SELF_MUTE,
        0
    );
    press_and_see(
        cx,
        "ctrl-shift-m",
        flags::SELF_MUTE,
        true,
        "bob sees alice muted",
    );
    press_and_see(
        cx,
        "ctrl-shift-m",
        flags::SELF_MUTE,
        false,
        "bob sees alice unmuted",
    );
    press_and_see(
        cx,
        "ctrl-shift-d",
        flags::SELF_DEAF,
        true,
        "bob sees alice deafened",
    );
    press_and_see(
        cx,
        "ctrl-shift-d",
        flags::SELF_DEAF,
        false,
        "bob sees alice undeafened",
    );
}

/// A machine with no audio device at all: no microphone, no speaker.
struct NoAudio;

impl dilla_media::devices::AudioHost for NoAudio {
    fn list(&self) -> dilla_media::devices::DeviceList {
        dilla_media::devices::DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::InputSink,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::OutputSource,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no speaker".into()))
    }
}

/// Package 8a (beta.5 on a machine with no sound devices): the join goes through, listening, with beta.5's one notice
/// (voice.micMissing, "No microphone found. You can listen."), and stays: before, the listen-only retry failed on the
/// missing speaker too, said "Could not join voice" (MediaFailed) and left.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn no_output_device_joins_with_a_notice(cx: &mut TestAppContext) {
    let w = call_world("p8a-no-speaker");
    cx.update(dilla_desktop::install);
    cx.update(|cx| voice::use_audio_host(Arc::new(NoAudio), cx));
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    w.rt.block_on(until(
        &w.alice,
        "alice is told there is no microphone",
        |s| s.voice.notice == Some(dilla_client::state::voice::VoiceNotice::MicLost),
    ));
    // The media had its time to fail: the call stays, with the microphone notice and no other.
    std::thread::sleep(std::time::Duration::from_secs(3));
    let s = w.alice.state().borrow().clone();
    assert_eq!(s.voice.call.phase, CallPhase::In, "the call stays");
    assert_eq!(
        s.voice.notice,
        Some(dilla_client::state::voice::VoiceNotice::MicLost)
    );
    // Bob joins and sees alice in the call.
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let alice_device = s.account.device_id.unwrap();
    w.rt.block_on(until(&w.bob, "bob lists alice in the call", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.device_id == alice_device)
    }));
}

/// A window that draws `channel`'s stage from its client's state (the live tests' voice channel is the world's).
struct LiveStage {
    client: Rc<dilla_client::Client>,
    channel: ChannelId,
}

impl Render for LiveStage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.client.state().borrow().clone();
        let ch = state.channel(self.channel).cloned();
        div()
            .size_full()
            .flex()
            .children(ch.and_then(|ch| voice::stage(&ch, window, cx)))
    }
}

/// Opens a window on `client`'s stage of `channel`, its voice area synced.
fn live_stage(
    cx: &mut TestAppContext,
    client: &Rc<dilla_client::Client>,
    channel: ChannelId,
) -> VisualTestContext {
    let w = cx.add_window(|_, _| LiveStage {
        client: client.clone(),
        channel,
    });
    let id = w.window_id();
    let state = client.state().borrow().clone();
    cx.update(|cx| voice::sync(id, state, Some(client), cx));
    VisualTestContext::from_window(w.into(), cx)
}

/// Syncs `vcx`'s voice area with `client`'s newest state and draws.
fn resync(vcx: &mut VisualTestContext, client: &Rc<dilla_client::Client>) {
    let state = client.state().borrow().clone();
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), state, Some(client), cx);
        window.refresh();
    });
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Package 8b (VoiceView.tsx `personMenu`, call/volume.ts): in a live call, the person menu on bob's tile offers his
/// volume; Mute for me sets it to 0 in this device's voice settings (which the call plays at), and again puts back what it
/// was; the menu stays open meanwhile (an on/off item).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_tile_menu_sets_volume_and_mute_for_me(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let w = call_world_with_peer("p8b-menu");
    cx.update(dilla_desktop::install);
    let mut vcx = live_stage(cx, &w.alice, w.voice);
    let wa = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| voice::join(w.voice, wa, cx));
    vcx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    // Bob joins with his media (a `call-peer`). His tile follows the media session (the call group's roster, the SFU
    // room), not the instance's voice list, which may list him before alice's roster poll has read his join commit: the
    // wait is for his tile, and for his voice-list row the gains check below reads.
    let bob_media = bob_with_media(&w);
    let bob = w.bob.state().borrow().account.user_id.unwrap();
    w.rt.block_on(until(&w.alice, "alice has bob's tile", |s| {
        voice::tiles(s, w.voice)
            .iter()
            .any(|k| k.user == bob && !k.screen)
            && s.voice
                .participants(w.voice)
                .iter()
                .any(|p| p.user_id == bob)
    }));
    resync(&mut vcx, &w.alice);
    let key = vcx.update(|window, cx| {
        let ui = voice::ui_of(voice::wid(window), cx).unwrap();
        voice::tiles(&ui.state, w.voice)
            .into_iter()
            .find(|k| k.user == bob && !k.screen)
            .expect("bob's tile")
    });
    let at = vcx
        .update(|window, cx| {
            voice::ui_of(voice::wid(window), cx)
                .and_then(|u| u.menu.bounds.borrow().get(&key).copied())
        })
        .expect("bob's tile was laid out")
        .center();
    vcx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: at,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    vcx.run_until_parked();
    let volume =
        |c: &dilla_client::Client| c.voice_prefs().values().volumes.get(&bob.hex()).copied();
    assert_eq!(volume(&w.alice), None, "100 %: no entry");
    click(&mut vcx, "menu-item-mute-for-me");
    assert_eq!(volume(&w.alice), Some(0), "muted for alice");
    assert!(
        vcx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx)),
        "an on/off item keeps the menu open"
    );
    click(&mut vcx, "menu-item-mute-for-me");
    assert_eq!(volume(&w.alice), None, "back to 100 %");
    // A volume set in the menu is what the call plays bob at (the session's gains read the same values).
    vcx.update(|_, cx| voice::menu::set_volume(wa, bob, false, 150, cx));
    let s = w.alice.state().borrow().clone();
    let gains = voice::session::gains(&w.alice.voice_prefs().values(), &s);
    let bob_device = s
        .voice
        .participants(w.voice)
        .iter()
        .find(|p| p.user_id == bob)
        .unwrap()
        .device_id;
    assert_eq!(gains[&(bob_device.hex(), false)], 1.5);
    bob_media.quit();
}

/// Bob joins the call of `w` ([`call_world_with_peer`]) with his media in a `call-peer` process of its own (the frame
/// hook is process-wide).
fn bob_with_media(w: &CallWorld) -> call_world::MediaPeer {
    w.rt.block_on(async {
        w.bob
            .voice()
            .join(w.voice)
            .await
            .unwrap()
            .expect("bob joins");
        let link = w
            .bob
            .voice()
            .media()
            .borrow()
            .clone()
            .expect("a media link");
        let url = w._host.rtc_url(&link.url);
        let token = link.token.to_string();
        let first = link.epochs.borrow().clone().expect("the join epoch");
        tokio::task::spawn_blocking(move || {
            let mut m = call_world::MediaPeer::start(&url, &token, 660);
            m.epoch(&first);
            m.next("connected", std::time::Duration::from_secs(30));
            m
        })
        .await
        .unwrap()
    })
}

/// Bob is in the room and his microphone open, and his join waits before it publishes it: his media has not started.
fn hold_a_starting_media(
    cx: &mut TestAppContext,
    w: &CallWorld,
    host: &dilla_desktop::screens::voice_settings::testing::FakeHost,
) -> Rc<voice::session::MediaSession> {
    cx.update(dilla_desktop::install);
    cx.update(|cx| voice::use_audio_host(Arc::new(host.clone()), cx));
    let b = window_for(cx, &w.bob);
    let wb = b.window_id();
    let session = cx
        .update(|cx| voice::session_of(wb, cx))
        .expect("the window's media session");
    session.hold_microphone(true);
    cx.update(|cx| voice::join(w.voice, wb, cx));
    pump(cx, &w.rt, &w.bob, "bob is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    let waits = std::time::Instant::now() + CALL_WAIT;
    while !session.microphone_waits() {
        assert!(
            std::time::Instant::now() < waits,
            "bob is never in the room"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        host.inputs_open(),
        1,
        "his microphone waits to be published"
    );
    session
}

/// Alice, a moderator, takes bob out of the room with `cut`, as soon as the room lists him.
fn cut_bob(
    w: &CallWorld,
    cut: impl Fn(
        &dilla_client::features::voice_moderation::VoiceModeration,
        dilla_client::state::UserId,
    ) -> tokio::sync::oneshot::Receiver<Result<(), dilla_client::ClientError>>,
) {
    let bob = w.bob.state().borrow().account.user_id.unwrap();
    w.rt.block_on(async {
        let listed = async {
            while !matches!(cut(&w.alice.voice_moderation(), bob).await, Ok(Ok(()))) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(CALL_WAIT, listed)
            .await
            .expect("alice cuts bob out of the room")
    });
}

/// Bob is in no call, his microphone is closed, and the stage says that a moderator disconnected him, once.
fn is_out_and_told(
    w: &CallWorld,
    host: &dilla_desktop::screens::voice_settings::testing::FakeHost,
) {
    let s = w.rt.block_on(until(&w.bob, "bob is told", |s| {
        s.ring.afk_notice.as_ref().is_some_and(|n| n.reason == 5)
            && s.voice.call.phase == CallPhase::Idle
    }));
    let said = voice::stage_notice(&s, s.channel(w.voice).unwrap()).expect("a line on the stage");
    assert_eq!(said.text, "A moderator disconnected you.");
    microphone_closes(host);
    let s = w.bob.state().borrow().clone();
    assert_eq!(s.voice.call.phase, CallPhase::Idle, "nothing is joined");
    assert_eq!(s.voice.notice, None, "the stage said it already");
}

/// The microphone `host` lent is given back.
fn microphone_closes(host: &dilla_desktop::screens::voice_settings::testing::FakeHost) {
    let closed = std::time::Instant::now() + CALL_WAIT;
    while host.inputs_open() > 0 {
        assert!(
            std::time::Instant::now() < closed,
            "the microphone stays open"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A person moved while their media still started dropped out of the call, though the stage could say that they had been
/// moved (review of the voice room, Task 1.5): they join the room they were moved to, and no failure is said.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_member_moved_while_the_media_starts_joins_the_new_room(cx: &mut TestAppContext) {
    use dilla_client::state::voice::VoiceNotice;
    let w = call_world_with_upstairs("move-starting");
    let upstairs = w.upstairs.expect("a second voice channel");
    let host = dilla_desktop::screens::voice_settings::testing::FakeHost::new();
    let session = hold_a_starting_media(cx, &w, &host);
    cut_bob(&w, |m, bob| m.move_member(w.voice, bob, upstairs));
    session.hold_microphone(false);
    let failed = std::cell::Cell::new(false);
    w.rt.block_on(until(&w.bob, "bob's media is up upstairs", |s| {
        failed.set(failed.get() || s.voice.notice == Some(VoiceNotice::MediaFailed));
        s.voice.call.phase == CallPhase::In
            && s.voice.call.channel == Some(upstairs)
            && s.voice.call.ping_ms.is_some()
    }));
    assert!(!failed.get(), "a move is no failure");
}

/// As above, disconnected instead: they join nothing, the stage says why, and the microphone is closed.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_member_disconnected_while_the_media_starts_is_told_so(cx: &mut TestAppContext) {
    let w = call_world_with_upstairs("cut-starting");
    let host = dilla_desktop::screens::voice_settings::testing::FakeHost::new();
    let session = hold_a_starting_media(cx, &w, &host);
    cut_bob(&w, |m, bob| m.disconnect(w.voice, bob));
    session.hold_microphone(false);
    is_out_and_told(&w, &host);
}

/// As above, cut in the first moment, while his connection to the room is still made: LiveKit's join tried again with
/// the same token some seconds later, and he was back in the call.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_member_disconnected_as_the_media_connects_stays_out(cx: &mut TestAppContext) {
    let w = call_world_with_upstairs("cut-connecting");
    let host = dilla_desktop::screens::voice_settings::testing::FakeHost::new();
    cx.update(dilla_desktop::install);
    cx.update(|cx| voice::use_audio_host(Arc::new(host.clone()), cx));
    let wb = window_for(cx, &w.bob).window_id();
    cx.update(|cx| voice::join(w.voice, wb, cx));
    pump(cx, &w.rt, &w.bob, "bob joins", |s| {
        s.voice.call.phase == CallPhase::In
    });
    cut_bob(&w, |m, bob| m.disconnect(w.voice, bob));
    let cut = std::time::Instant::now();
    is_out_and_told(&w, &host);
    // At once: LiveKit's join gives the lost connection up, and tries the next, only after ten seconds and more.
    let took = cut.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
}

/// A start that really fails (the process's call is another's) still says "Could not join voice".
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_media_start_that_fails_is_said(cx: &mut TestAppContext) {
    let w = call_world("busy-starting");
    let router = dilla_media::transform::Router::get().expect("the dilla frame hook installs");
    let other = dilla_media::transform::CallMedia::new();
    router.begin(other.clone()).expect("no call is live");
    cx.update(dilla_desktop::install);
    let wb = window_for(cx, &w.bob).window_id();
    cx.update(|cx| voice::join(w.voice, wb, cx));
    pump(cx, &w.rt, &w.bob, "bob is told", |s| {
        s.voice.notice == Some(dilla_client::state::voice::VoiceNotice::MediaFailed)
    });
    router.end(&other);
    assert_eq!(phase_of(&w.bob), CallPhase::Idle, "out of the call");
}

/// Package 8b (Shell.tsx `onMove`): your own menu's Move to joins the other room, which moves this device there, and says
/// "You moved to {room}".
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn move_to_moves_the_member(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tag = "p8b-move";
    let (_host, alice, voice_a, voice_b) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let (host, alice, a, b) = tokio::task::spawn_blocking(move || {
            let (c, a) = call_world::voice_community(&host, &alice, &[]);
            let (b, _, _) = call_world::ds_of(&host, &alice)
                .create_channel(&c, 1, "upstairs")
                .unwrap();
            call_world::clear_session(&alice);
            (host, alice, ChannelId(a), ChannelId(b))
        })
        .await
        .unwrap();
        let client = call_world::start(&alice).await;
        call_world::connected(&client).await;
        client.voice().start();
        until(&client, "both voice channels are listed", |s| {
            s.channel(a).is_some() && s.channel(b).is_some()
        })
        .await;
        (host, client, a, b)
    });
    let alice = Rc::new(alice);
    cx.update(dilla_desktop::install);
    let mut vcx = live_stage(cx, &alice, voice_a);
    let wa = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| voice::join(voice_a, wa, cx));
    vcx.run_until_parked();
    rt.block_on(until(&alice, "alice is in the first room", |s| {
        s.voice.call.phase == CallPhase::In
            && s.voice.call.channel == Some(voice_a)
            && s.voice.participants(voice_a).iter().any(|p| p.own)
    }));
    resync(&mut vcx, &alice);
    let own = vcx.update(|window, cx| {
        let ui = voice::ui_of(voice::wid(window), cx).unwrap();
        voice::tiles(&ui.state, voice_a)
            .into_iter()
            .next()
            .expect("alice's own tile")
    });
    vcx.update(|window, cx| {
        voice::menu::open_from_key(voice::wid(window), own, cx);
        window.refresh();
    });
    vcx.run_until_parked();
    let item: &'static str = format!("menu-item-move:{}", voice_b.hex()).leak();
    click(&mut vcx, item);
    // The move's join runs on the UI's executor (the handover), so it is pumped with the clients.
    pump(cx, &rt, &alice, "alice moved to upstairs", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.channel == Some(voice_b)
    });
    let s = rt.block_on(until(&alice, "alice is listed upstairs", |s| {
        s.voice.participants(voice_b).iter().any(|p| p.own)
    }));
    assert!(
        !s.voice.participants(voice_a).iter().any(|p| p.own),
        "and no longer in the first room"
    );
    // The move may land while the first room's media is still joining (voice-4: that join failed once the instance
    // dropped this device from the old call, and its failure left the new call): the new room's media comes up, and no
    // failure is said.
    let s = rt.block_on(until(
        &alice,
        "upstairs' media is up (its ping is read)",
        |s| s.voice.call.channel == Some(voice_b) && s.voice.call.ping_ms.is_some(),
    ));
    assert_eq!(s.voice.call.phase, CallPhase::In);
    assert_ne!(
        s.voice.notice,
        Some(dilla_client::state::voice::VoiceNotice::MediaFailed)
    );
    drop(vcx);
    drop(alice);
    drop(rt);
    drop(media);
}

/// Review L m1: one call per device, the newest join wins. A handover still waiting for another window's leave is dropped
/// when a newer join starts (in any window): else both would join once the leave answered.
#[gpui::test]
fn a_newer_join_drops_an_older_waiting_handover(cx: &mut TestAppContext) {
    let (_a, a) = handover_window(cx);
    let b = cx.add_window(|_, _| Host).window_id();
    cx.update(|cx| voice::sync(b, state(2), None, cx));
    let (older, newer) = (Rc::new(Did::default()), Rc::new(Did::default()));
    let (leave_tx, leave_rx) = answer_pair();
    let (_join_a_tx, join_a_rx) = answer_pair();
    let (start, undo) = start_and_undo(&older, join_a_rx);
    cx.update(|cx| voice::handover(a, vec![leave_rx], start, undo, cx));
    cx.run_until_parked();
    // B's join finds no live call (the other window's leave already published Idle) and starts at once.
    let (_join_b_tx, join_b_rx) = answer_pair();
    let (start, undo) = start_and_undo(&newer, join_b_rx);
    cx.update(|cx| voice::handover(b, Vec::new(), start, undo, cx));
    cx.run_until_parked();
    assert!(newer.started.get());
    leave_tx.send(Ok(())).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!older.started.get(), "the older handover starts no join");
    assert_eq!(toast_in(cx, a), None, "a dropped handover says nothing");
}

/// Review L m2: a join whose answer never comes is not polled for as long as the app runs.
#[gpui::test]
fn a_join_that_never_answers_is_not_polled_forever(cx: &mut TestAppContext) {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, Vec::new(), start, undo, cx));
    cx.run_until_parked();
    assert!(did.started.get());
    cx.executor()
        .advance_clock(voice::JOIN_WAIT - std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!join_tx.is_closed(), "still waiting within the bound");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(join_tx.is_closed(), "the poll gave up on the answer");
}

/// The toast a join that answers `answer` leaves in its window, after the handover.
fn toast_after_join(
    cx: &mut TestAppContext,
    answer: Result<(), dilla_client::ClientError>,
) -> Option<String> {
    let (_w, id) = handover_window(cx);
    let did = Rc::new(Did::default());
    let (join_tx, join_rx) = answer_pair();
    let (start, undo) = start_and_undo(&did, join_rx);
    cx.update(|cx| voice::handover(id, Vec::new(), start, undo, cx));
    cx.run_until_parked();
    join_tx.send(answer).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    toast_in(cx, id)
}

fn sync_err(code: &str) -> Result<(), dilla_client::ClientError> {
    Err(dilla_client::ClientError::Sync(code.into()))
}

/// Review L I1 (shell-model.ts `joinFailureKey`): a join the person cancelled (a leave, or another join, while joining)
/// says nothing.
#[gpui::test]
fn a_cancelled_join_says_nothing(cx: &mut TestAppContext) {
    assert_eq!(toast_after_join(cx, sync_err("E_CANCELLED")), None);
}

/// Review L I1: a trust refusal says nothing in a toast; the stage's blocked notice says why.
#[gpui::test]
fn a_trust_refused_join_says_nothing(cx: &mut TestAppContext) {
    assert_eq!(toast_after_join(cx, sync_err("E_UMK_CHANGED")), None);
}

/// Review L I1: a full call says so.
#[gpui::test]
fn a_full_call_says_it_is_full(cx: &mut TestAppContext) {
    assert_eq!(
        toast_after_join(cx, sync_err("E_CALL_FULL")).as_deref(),
        Some(dilla_desktop::strings::t("voice.full"))
    );
}

#[test]
fn a_gone_voice_channel_refreshes_the_channel_list() {
    use dilla_client::ClientError;
    let sync = |c: &str| ClientError::Sync(c.into());
    assert!(voice::join_failure_refreshes(&sync("E_HTTP_404")));
    assert!(voice::join_failure_refreshes(&sync("E_NOT_FOUND")));
    assert!(!voice::join_failure_refreshes(&sync("E_CALL_FULL")));
    assert!(!voice::join_failure_refreshes(&sync("E_CANCELLED")));
    assert!(!voice::join_failure_refreshes(&ClientError::Network(
        "x".into()
    )));
}

/// Review L I1: `joinFailureKey`, code by code (shell-model.test.ts).
#[test]
fn a_join_failure_maps_as_the_web_s() {
    use dilla_client::ClientError;
    let key = |e: ClientError| voice::join_failure_key(&e);
    let sync = |c: &str| ClientError::Sync(c.into());
    assert_eq!(key(sync("E_CALL_FULL")), Some("voice.full"));
    assert_eq!(key(sync("E_CALL_SHARERS_FULL")), Some("voice.sharersFull"));
    assert_eq!(key(sync("E_CALL_IN_OTHER_TAB")), Some("voice.otherTab"));
    assert_eq!(key(sync("E_HTTP_404")), Some("voice.gone"));
    assert_eq!(key(sync("E_NOT_FOUND")), Some("voice.gone"));
    for quiet in [
        "E_CANCELLED",
        "E_ABORTED",
        "E_UMK_CHANGED",
        "E_CREDENTIAL",
        "E_DEVICE_UNLISTED",
        "E_DEVICE_REVOKED",
        "E_TIER_MISMATCH",
        "E_BINDING",
    ] {
        assert_eq!(key(sync(quiet)), None, "{quiet}");
    }
    assert_eq!(key(sync("E_NETWORK")), Some("voice.failed"));
    assert_eq!(
        key(ClientError::Network("down".into())),
        Some("voice.failed")
    );
    assert_eq!(key(ClientError::UnknownChannel), Some("voice.failed"));
}

// ---- parity (S4, lane G): the app's frame of each fixture against the web client's (parity/references/linux/voice/) ----

fn parity_fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/voice")
        .join(format!("{name}.json"))
}

macro_rules! parity {
    ($($test:ident => $name:literal $(; $why:literal)?),* $(,)?) => {$(
        #[test]
        #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
        $(#[cfg_attr(any(target_os = "linux", target_os = "macos"), ignore = $why)])?  // elsewhere the line above already ignores it
        fn $test() {
            let report = dilla_parity::screen::assert_screen(&parity_fixture($name))
                .unwrap_or_else(|e| panic!("voice/{} differs from its web reference: {e}", $name));
            println!("SCREEN voice/{}: {} text lines, chrome {:.4} %", $name, report.text_lines, report.chrome_pct);
        }
    )*};
}

parity! {
    parity_voice_stage_b => "stage-b",
}

/// The voice frames that were compared with the web's until desktop polish 1 and are GPUI references since (D1, Jonas
/// 2026-11-29): on the call's own stage the dock is gone and the top bar's chip carries its meter, so the web's frames no
/// longer hold. Each is its fixture's frame with the fixture's own steps replayed, `native/voice-<state>`.
macro_rules! native_since_polish {
    ($($test:ident => $name:literal),* $(,)?) => {$(
        #[test]
        #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
        fn $test() {
            // A GPUI reference since desktop polish 1 (Jonas 2026-11-29): `native/voice-<state>`; the closure is the
            // fixture's steps.
            let path = parity_fixture($name);
            let steps = dilla_parity::fixture::load_unchecked(&path)
                .expect("the fixture loads")
                .steps;
            dilla_parity::screen::assert_native_screen(&path, concat!("voice-", $name), |driver| {
                for step in &steps {
                    dilla_parity::screen::replay(driver, step);
                }
            })
            .unwrap_or_else(|e| panic!("voice/{} differs from its golden shot: {e}", $name));
        }
    )*};
}

native_since_polish! {
    parity_voice_stage => "stage",
    parity_voice_stage_group => "stage-group",
    parity_voice_stage_group_b => "stage-group-b",
    parity_voice_dm_call => "dm-call",
    parity_voice_stage_focused => "stage-focused",
    parity_voice_person_menu => "person-menu",
    parity_voice_moderated_markers => "moderated-markers",
}

/// VoiceChannelRow.css: a voice row's `margin: var(--list-gap) 0` stays inside its `flow-root` item, so the people list
/// starts `--list-gap` (1px) below the row, as the web's sidebar draws it (the stage-group references hold the same
/// rule); the list takes that pixel back at its end, so the next row sits where it did.
#[gpui::test]
fn the_people_list_starts_a_list_gap_under_the_row(cx: &mut TestAppContext) {
    struct Item;
    impl Render for Item {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .child(div().h(gpui::px(28.)).debug_selector(|| "row".to_owned()))
                .children(voice::channel_people(&channel(), window, cx))
                .child(div().h(gpui::px(28.)).debug_selector(|| "next".to_owned()))
        }
    }
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| Item);
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), state(3), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    let row = cx.debug_bounds("row").expect("the row");
    let people = cx.debug_bounds("voice-people").expect("the people");
    let next = cx.debug_bounds("next").expect("the next row");
    assert_eq!(
        f32::from(people.origin.y - row.bottom()),
        1.0,
        "the people start one list gap under the row"
    );
    assert_eq!(
        f32::from(next.origin.y - people.bottom()),
        -1.0,
        "the list takes the pixel back at its end (the item's own 1px bottom padding then restores it)"
    );
}

// ---- parity: the group call's GPUI-only golden shots (parity/references/linux/native/) ---------------------------------
//
// Speaking rings, camera tiles and shared-screen pixels need media, which a web reference cannot hold still (the parity
// world seeds the others of a call as `voice_state` frames only). These references are the app's own frame of
// `voice/stage-group` with `voice-sim` giving a person media, looked at by eye against the Signal design's CallTile
// (`packages/ui/src/CallTile` and the VoiceStage stories) when they were made. Remake them with `DILLA_PARITY_BLESS=1`
// after a deliberate change, and look at them again (parity/references/linux/README.md, "GPUI-only references").

/// Everybody else of the group call has media (the tiles the web shows once their streams connect).
const ALL_MEDIA: &[&str] = &["media mira", "media bjorn", "media lin", "media sam"];

fn shoot_group(golden: &str, sims: &[&str]) {
    shoot_fixture("stage-group", golden, sims)
}

fn shoot_fixture(fixture: &str, golden: &str, sims: &[&str]) {
    dilla_parity::screen::assert_native_screen(&parity_fixture(fixture), golden, |driver| {
        for sim in sims {
            let reply = driver.request(&format!("voice-sim {sim}"));
            assert_eq!(reply, "ok", "voice-sim {sim}: {reply}");
        }
    })
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// Wire 9, a GPUI-only reference (`native/voice-speaking-picture`): the group call over pictures (Ada, Mira and Björn have one,
/// Lin draws her initials), everyone with media and Mira heard speaking: her ring and the sidebar's are drawn over her picture.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_speaking_picture() {
    shoot_fixture(
        "speaking-picture",
        "voice-speaking-picture",
        &["media mira", "media bjorn", "media lin", "speaking mira"],
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_speaking() {
    // Mira is heard speaking; Björn's and Lin's tiles keep their muted and deafened marks.
    shoot_group("voice-speaking", &[ALL_MEDIA, &["speaking mira"]].concat());
}

/// The ring round a speaking person's avatar in the voice list is centred: the surface between the disc and the ring is as
/// wide on the left as on the right, and as tall above as below (Jonas, 2026-12-10, "its not centered properly"). A layout
/// that rounds the ring's half-pixel inset to a whole pixel puts it a half pixel off the disc.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the scan window is measured on the Linux layout; another platform's scale or fonts move the row"
)]
fn the_speaking_ring_in_the_voice_list_is_centred() {
    let mut driver =
        dilla_parity::Driver::launch_fixture(&parity_fixture("stage-group"), None, &[]);
    driver.wait_idle();
    for sim in [ALL_MEDIA, &["speaking mira"]].concat() {
        let reply = driver.request(&format!("voice-sim {sim}"));
        assert_eq!(reply, "ok", "voice-sim {sim}: {reply}");
    }
    driver.rest();
    driver.wait_idle();
    let shot = driver.screenshot();
    // Mira's row of the sidebar's people list in the `stage-group` fixture's Linux layout (device pixels, measured there, so
    // this window is Linux's only): the ring is `--ok`, the disc her palette blue.
    let (mut ring, mut disc) = ([u32::MAX, u32::MAX, 0, 0], [u32::MAX, u32::MAX, 0, 0]);
    let grow = |b: &mut [u32; 4], x: u32, y: u32| {
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    };
    for y in 290..380 {
        for x in 140..300 {
            let [r, g, b, _] = shot.get_pixel(x, y).0;
            if g > 240 && r > 110 && r < 140 && b > 130 && b < 150 {
                grow(&mut ring, x, y);
            } else if (b > 140 && r < 70 && g < 80) || (r == 59 && g == 69) {
                grow(&mut disc, x, y);
            }
        }
    }
    assert!(
        ring[2] > ring[0] && disc[2] > disc[0],
        "ring {ring:?}, disc {disc:?}"
    );
    // The ring paints over the disc's own edge pixels, so the gaps are compared as the ring's own offsets from the disc.
    let (left, right) = (disc[0].abs_diff(ring[0]), ring[2].abs_diff(disc[2]));
    let (top, bottom) = (disc[1].abs_diff(ring[1]), ring[3].abs_diff(disc[3]));
    assert_eq!(
        left, right,
        "ring {ring:?} is off the disc {disc:?} sideways"
    );
    assert_eq!(
        top, bottom,
        "ring {ring:?} is off the disc {disc:?} vertically"
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_panel_speaking() {
    // This device speaks: the user panel's avatar shows the ring and, on top of it, the whole status dot.
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("stage-group"),
        "user-panel-speaking",
        |driver| {
            let reply = driver.request("own-speaking on");
            assert_eq!(reply, "ok", "own-speaking on: {reply}");
        },
    )
    .unwrap_or_else(|e| panic!("native/user-panel-speaking differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_camera_tile() {
    shoot_group(
        "voice-camera-tile",
        &[ALL_MEDIA, &["camera mira test-pattern"]].concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_screen_tile() {
    shoot_group(
        "voice-screen-tile",
        &[ALL_MEDIA, &["screen sam test-pattern"]].concat(),
    );
}

// Share quality badge Task 2: one GPUI-only golden per badge state, over Sam's shared screen in the group call (the
// setting; the setting with a lower live value; an older sharer's live value only) and over this device's own share (the
// setting only). Their goldens were made with the share flow's screenshot task (Task 5) and looked at by eye.

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_badge_setting() {
    shoot_group(
        "share-badge-setting",
        &[
            ALL_MEDIA,
            &["screen sam test-pattern", "quality sam 1080p60"],
        ]
        .concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_badge_lower() {
    shoot_group(
        "share-badge-lower",
        &[
            ALL_MEDIA,
            &["screen sam test-pattern", "quality sam 1080p60/720p15"],
        ]
        .concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_badge_live_only() {
    shoot_group(
        "share-badge-live-only",
        &[
            ALL_MEDIA,
            &["screen sam test-pattern", "quality sam /720p15"],
        ]
        .concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_badge_own() {
    shoot_fixture(
        "share-no-sound",
        "share-badge-own",
        &["share ada test-pattern", "quality ada 1080p60"],
    );
}

// Share quality badge Task 3: who watches Sam's share, beside its badge (Mira and Lin: "2"), and the list of them held
// open; and Task 2's follow-up, a lower badge on a narrow film-strip tile (Mira's share beside Sam's focused one), cut
// at its end, with its watch count. Made as Task 2's are, with the share flow's Task 5.
// The DM card's has no fixture yet: `voice/dm-call` holds Ada alone in the call.

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_watching_count() {
    shoot_group(
        "share-watching-count",
        &[
            ALL_MEDIA,
            &[
                "screen sam test-pattern",
                "quality sam 1080p60",
                "watching mira sam",
                "watching lin sam",
            ],
        ]
        .concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_watching_list() {
    shoot_group(
        "share-watching-list",
        &[
            ALL_MEDIA,
            &[
                "screen sam test-pattern",
                "quality sam 1080p60",
                "watching mira sam",
                "watching lin sam",
                "watching bjorn sam",
                "watchers-open sam",
            ],
        ]
        .concat(),
    );
}

/// Fix round 1: Ada's own share tile ("Your screen") with who watches it: Mira and Lin, "2".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_watching_own() {
    shoot_group(
        "share-watching-own",
        &[
            ALL_MEDIA,
            &[
                "share ada test-pattern",
                "quality ada 1080p60",
                "watching mira ada",
                "watching lin ada",
            ],
        ]
        .concat(),
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_share_badge_strip() {
    shoot_group(
        "share-badge-strip",
        &[
            ALL_MEDIA,
            &[
                // Mira's share first: the newest share takes the stage, so Sam's is focused and hers goes to the strip.
                "screen mira test-pattern",
                "screen sam test-pattern",
                "quality mira 1080p60/720p15",
                "watching lin mira",
            ],
        ]
        .concat(),
    );
}

/// RV-3 (CallStage stories `Paused`): the call is paused by Mira's changed identity (`RefusedEpoch::Pause`). The stage
/// says `voice.paused` with the comparison in CallStage's pause notice (the pause glyph, the `--warn` edge), and no tile
/// shows media: Sam's screen tile and Mira's camera frame are gone and nobody speaks, while every person tile stays.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stage_paused() {
    shoot_group(
        "voice-stage-paused",
        &[
            ALL_MEDIA,
            &[
                "camera mira test-pattern",
                "screen sam test-pattern",
                "speaking mira",
                "paused mira",
            ],
        ]
        .concat(),
    );
}

/// The docs' call panel, seen off the call's own stage (desktop polish 1 Task 16; F6 of the voice panel): Ada joins the
/// Lounge (`voice/stage`), then opens #general. The sidebar's panel sits over Ada's user panel ("in Lounge"): the link
/// bars, "Voice connected" over "{place} · 3 ms", noise suppression and Leave, then Camera and Share. `link ada 3` reads
/// the ping, so the label is connected. The stage shot with the panel is `native_voice_panel_on_stage`.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_dock() {
    let path = parity_fixture("stage");
    let steps = dilla_parity::fixture::load_unchecked(&path)
        .expect("the fixture loads")
        .steps;
    dilla_parity::screen::assert_native_screen(&path, "voice-dock", |driver| {
        for step in &steps {
            dilla_parity::screen::replay(driver, step);
        }
        let reply = driver.request("voice-sim link ada 3");
        assert_eq!(reply, "ok", "voice-sim link ada 3: {reply}");
        driver.click("channel-general");
    })
    .unwrap_or_else(|e| panic!("native/voice-dock differs from its golden shot: {e}"));
}

/// One shot of the call panel on the call's own stage (F6): the fixture's steps are replayed when it has a join to make,
/// then each sim runs. The panel shows on the stage as everywhere (R13), so there is no click to another channel.
fn shoot_panel(fixture: &str, golden: &str, replay_steps: bool, sims: &[&str]) {
    let path = parity_fixture(fixture);
    let steps = if replay_steps {
        dilla_parity::fixture::load_unchecked(&path)
            .expect("the fixture loads")
            .steps
    } else {
        Vec::new()
    };
    dilla_parity::screen::assert_native_screen(&path, golden, |driver| {
        for step in &steps {
            dilla_parity::screen::replay(driver, step);
        }
        for sim in sims {
            let reply = driver.request(&format!("voice-sim {sim}"));
            assert_eq!(reply, "ok", "voice-sim {sim}: {reply}");
        }
    })
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// One shot of the connection statistics over the call panel (`voice-sim stats`, then the presses): the reference frames of
/// `docs/design/signal/voice-panel/png/connection-stats.png`.
fn shoot_stats(
    golden: &str,
    variant: &str,
    hold_pointer: bool,
    press: impl FnOnce(&mut dilla_parity::Driver),
) {
    let path = parity_fixture("stage");
    let steps = dilla_parity::fixture::load_unchecked(&path)
        .expect("the fixture loads")
        .steps;
    let prepare = |driver: &mut dilla_parity::Driver| {
        for step in &steps {
            dilla_parity::screen::replay(driver, step);
        }
        let reply = driver.request(&format!("voice-sim stats {variant}"));
        assert_eq!(reply, "ok", "voice-sim stats {variant}: {reply}");
        driver.wait_idle();
        press(driver);
    };
    // The plain run rests the pointer before its frame; the hover frame keeps it on the bars.
    let shot = if hold_pointer {
        dilla_parity::screen::assert_native_screen_focused(&path, golden, prepare)
    } else {
        dilla_parity::screen::assert_native_screen(&path, golden, prepare)
    };
    shot.unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// Frame 1: the pointer on the signal bars lights them and shows the four-value tooltip with "Press for more".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stats_hover() {
    shoot_stats("voice-stats-hover", "good", true, |driver| {
        driver.hover("voice-dock-bars");
        driver.wait_idle();
        driver.advance(1000);
    });
}

/// Frame 2: pressing the bars opens Connection with a good link.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stats_good() {
    shoot_stats("voice-stats-good", "good", false, |driver| {
        driver.click("voice-dock-bars");
    });
}

/// Frame 3: a weak link (248 ms, 41 ms jitter, 3.1 % loss, relayed over TCP, 3 reconnects) with the hint sentence.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stats_weak() {
    shoot_stats("voice-stats-weak", "weak", false, |driver| {
        driver.click("voice-dock-bars");
    });
}

/// Frame 4: while sharing, after Copy ("Copied. Paste it into a bug report.").
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stats_sharing_copied() {
    shoot_stats("voice-stats-sharing", "sharing", false, |driver| {
        driver.click("voice-dock-bars");
        driver.click("voice-stats-copy");
    });
}

/// The panel while the join is under way: amber bars, "Connecting…" over the place alone (`joining ada`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_panel_connecting() {
    shoot_panel("stage", "voice-panel-connecting", true, &["joining ada"]);
}

/// The panel with a weak link: "Weak connection" over "{place} · 248 ms" (`link ada 248`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_panel_weak() {
    shoot_panel("stage", "voice-panel-weak", true, &["link ada 248"]);
}

/// The panel with the Bot's music on top of it, 58px over the 95px status section (`voice/music-stage-bar`, `link ada 3`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_panel_now_playing() {
    shoot_panel(
        "music-stage-bar",
        "voice-panel-now-playing",
        false,
        &["link ada 3"],
    );
}

/// F6: the panel on the call's own stage, connected: the sidebar holds it while the stage keeps its bar and controls.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_panel_on_stage() {
    shoot_panel("stage", "voice-panel-on-stage", true, &["link ada 3"]);
}

/// Live bug T12 (Jonas 2026-12-04): in the Lounge's call (`voice/stage-group`), Ada reads #general; Mira's row under the
/// Lounge in the channel list opens Mira's person menu (her volume, Message, Mute for me, Copy username) with no stage
/// open. The row is pressed, then Shift+F10 opens the menu under it.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_sidebar_person_menu() {
    let path = parity_fixture("stage-group");
    let steps = dilla_parity::fixture::load_unchecked(&path)
        .expect("the fixture loads")
        .steps;
    dilla_parity::screen::assert_native_screen(&path, "voice-sidebar-person-menu", |driver| {
        for step in &steps {
            dilla_parity::screen::replay(driver, step);
        }
        driver.click("channel-general");
        driver.wait_idle();
        driver.click("voice-person-Mira");
        driver.press("shift-f10");
        driver.wait_idle();
    })
    .unwrap_or_else(|e| {
        panic!("native/voice-sidebar-person-menu differs from its golden shot: {e}")
    });
}

/// VoiceChannelRow.tsx fix round 2, in the app: Arrow Right on the Lounge's row enters its people, Up and Down move
/// between them, Arrow Left goes back to the row.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "needs the automation build, Linux and macOS only"
)]
fn arrow_right_enters_a_voice_row_s_people_and_left_returns() {
    let path = parity_fixture("stage-group");
    let steps = dilla_parity::fixture::load_unchecked(&path)
        .expect("the fixture loads")
        .steps;
    let mut driver = dilla_parity::Driver::launch_fixture(&path, None, &[]);
    for step in &steps {
        dilla_parity::screen::replay(&mut driver, step);
    }
    driver.click("channel-general");
    driver.wait_idle();
    // The press focused #general's row; the list's arrows reach the Lounge's (Home, then Down).
    assert_eq!(driver.focused().as_deref(), Some("focus-channel-general"));
    driver.press("home");
    for _ in 0..8 {
        if driver.focused().as_deref() == Some("focus-channel-Lounge") {
            break;
        }
        driver.press("down");
        driver.wait_idle();
    }
    assert_eq!(
        driver.focused().as_deref(),
        Some("focus-channel-Lounge"),
        "the arrows reach the Lounge's row"
    );
    driver.press("right");
    driver.wait_idle();
    let first = driver.focused().expect("a person holds the focus");
    assert!(
        first.starts_with("focus-voice-person-"),
        "Right enters the people: {first}"
    );
    driver.press("down");
    driver.wait_idle();
    let second = driver.focused().expect("a person holds the focus");
    assert!(
        second.starts_with("focus-voice-person-") && second != first,
        "Down moves to the next person: {second}"
    );
    driver.press("left");
    driver.wait_idle();
    assert_eq!(
        driver.focused().as_deref(),
        Some("focus-channel-Lounge"),
        "Left goes back to the row"
    );
    // T12 fix round 1: inside an open person menu Left is the menu's, never the list's: the focus stays in the menu, and
    // Escape closes it back to the person.
    driver.press("right");
    driver.wait_idle();
    driver.press("shift-f10");
    driver.wait_idle();
    let in_menu = driver.focused();
    assert!(
        !in_menu
            .as_deref()
            .is_some_and(|f| f.starts_with("focus-voice-person-")),
        "the menu holds the focus: {in_menu:?}"
    );
    driver.press("left");
    driver.wait_idle();
    assert_ne!(
        driver.focused().as_deref(),
        Some("focus-channel-Lounge"),
        "Left in the menu leaves the focus in it"
    );
    driver.press("escape");
    driver.wait_idle();
    assert_eq!(
        driver.focused().as_deref(),
        Some(first.as_str()),
        "Escape closes the menu back to the person"
    );
}

/// Jonas 2026-12-04 ("remove the indicator up here"): in a call the top bar carries no call chip (the room and the ping);
/// the bottom-left call panel is where the call and its ping show.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "needs the automation build, Linux and macOS only"
)]
fn the_top_bar_shows_no_call_chip_in_a_call() {
    let path = parity_fixture("stage");
    let steps = dilla_parity::fixture::load_unchecked(&path)
        .expect("the fixture loads")
        .steps;
    let mut driver = dilla_parity::Driver::launch_fixture(&path, None, &[]);
    for step in &steps {
        dilla_parity::screen::replay(&mut driver, step);
    }
    driver.wait_idle();
    assert!(
        driver.element("topbar-voice").is_none(),
        "the top bar draws a call chip"
    );
    assert!(
        driver.element("topbar-search-field").is_some(),
        "the top bar is there"
    );
}

/// The docs' blocked join (`voice/join-blocked`): Mira and Björn talk in Lounge, Mira's identity changed, and Ada's join
/// was refused before anything was sent. The stage says `voice.blockedChanged` naming Mira, offers the comparison and no
/// join. The block is the fixture loader's (`fixture/calls.rs`), since the parity world cannot change a key.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_join_blocked() {
    shoot_fixture("join-blocked", "voice-join-blocked", &[]);
}

/// Eight people with media at 1440x900 (`voice/stage-group-b`): the grid wraps. The web has no reference of it (the parity
/// world holds no media), so the wrapped grid is checked here, by eye against CallStage's grid.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_stage_wrap() {
    shoot_fixture(
        "stage-group-b",
        "voice-stage-wrap",
        &[
            "media mira",
            "media bjorn",
            "media lin",
            "media sam",
            "media eva",
            "media ola",
            "media kai",
            "speaking eva",
        ],
    );
}

/// CallTile.tsx `voiceStateWords`: a tile whose device is not heard says so beside its name, "connecting" (a roster member
/// not in the room yet), "not heard yet" (in the room and the roster, no frame verified) and "unverified stream" (in the
/// room, not in the roster); a muted person who is not heard shows the muted glyph alone (`silentByChoice`); an `ok` tile
/// says nothing. The words are session.ts `tiles()`' states.
#[gpui::test]
fn a_tile_that_is_not_heard_says_why(cx: &mut TestAppContext) {
    let mut s = (*state(5)).clone();
    // Person 1: ok. 2: connecting (roster only). 3: not heard (room and roster). 4: unverified (room only).
    let dev = |i: u8| DeviceId([100 + i; 16]);
    s.voice.sfu_remotes = [1, 3, 4].map(|i| SfuRemote::Device(dev(i))).to_vec();
    s.voice.verified_peers = [1].map(dev).into_iter().collect();
    s.voice.call.roster = [1, 2, 3]
        .map(|i| (UserId([i; 16]), dev(i), u16::from(i)))
        .to_vec();
    let cx = host(cx, Arc::new(s));
    let word = |cx: &mut VisualTestContext, i: u8| {
        cx.debug_bounds(selector(format!("voice-tile-state-{}", dev(i).hex())))
            .is_some()
    };
    assert!(!word(cx, 1), "an ok tile says nothing");
    assert!(word(cx, 2), "connecting");
    assert!(word(cx, 3), "not heard yet");
    assert!(word(cx, 4), "unverified stream");
}

/// A narrow tile's caption stays in its tile: the name gives way with an ellipsis, and what says that somebody is not heard
/// yet, or muted, stays whole. An unverified stream has its glyph alone there, so that a name can be read.
#[gpui::test]
fn a_caption_stays_in_a_narrow_tile(cx: &mut TestAppContext) {
    let mut s = (*sharing(12, &[])).clone();
    let dev = |i: u8| DeviceId([100 + i; 16]);
    // 1: verified. 2: muted. 3: not heard yet. 4: unverified. 5: unverified, with a short name. 6: connecting.
    let mut people = s.voice.participants(VOICE).to_vec();
    people[2].flags |= flags::SELF_MUTE;
    s.voice.place(VOICE, Some(VOICE.0), people);
    s.voice.verified_peers.remove(&dev(3));
    s.voice
        .call
        .roster
        .retain(|(_, d, _)| ![dev(4), dev(5)].contains(d));
    let not_there = |r: &SfuRemote| !matches!(r, SfuRemote::Device(d) if *d == dev(6));
    s.voice.sfu_remotes.retain(not_there);
    s.members.get_mut(&COMMUNITY).expect("members")[5].display = "Sam".into();
    // 7: blocked, with the chip that mutes them.
    s.blocked.insert(UserId([7; 16]));
    let wide = {
        let cx = host_stage(cx, Arc::new(s.clone()), 1000.0, 1200.0);
        let width = |cx: &mut VisualTestContext, what, i| {
            let id = format!("voice-tile-{what}-{}", dev(i).hex());
            cx.debug_bounds(selector(id)).expect("drawn").size.width
        };
        (
            [3, 6].map(|i| width(cx, "state", i)),
            width(cx, "state", 5),
            width(cx, "name", 5),
        )
    };
    let (wide, mark, sam) = wide;
    let cx = host_stage(cx, Arc::new(s), 375.0, 1200.0);
    let within = |cx: &mut VisualTestContext, id: String| {
        let tile = id.split('-').next_back().expect("a device");
        let tile = selector(format!("voice-tile-box-{tile}"));
        let tile = cx.debug_bounds(tile).expect("the tile");
        assert_eq!(tile.size.width, gpui::px(168.0));
        let at = cx.debug_bounds(selector(id.clone())).expect("it is drawn");
        assert!(
            at.left() >= tile.left() + gpui::px(8.0) && at.right() <= tile.right() - gpui::px(8.0),
            "{id}: {at:?} in {tile:?}"
        );
        at.size.width
    };
    for i in 0..8 {
        within(cx, format!("voice-tile-caption-{}", dev(i).hex()));
    }
    within(cx, format!("voice-tile-mic-off-{}", dev(2).hex()));
    for (i, whole) in [3, 6].into_iter().zip(wide) {
        let word = within(cx, format!("voice-tile-state-{}", dev(i).hex()));
        // Edges snap to whole pixels, so the same word may come out one wider or narrower.
        assert!(
            (word - whole).abs() <= gpui::px(1.0),
            "person {i}'s word: {word:?}, not {whole:?}"
        );
    }
    for i in [4, 5] {
        let glyph = within(cx, format!("voice-tile-state-{}", dev(i).hex()));
        assert!(glyph < mark / 4.0, "{i}: {glyph:?} of {mark:?}");
        cx.update(|window, _| window.activate_a11y_for_test());
        redraw(cx);
        let said = cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let mut labels = tree.nodes.iter().filter_map(|(_, n)| n.label());
            labels.any(|l| l.ends_with(", unverified stream"))
        });
        assert!(said, "a reader has the words");
    }
    let name = within(cx, format!("voice-tile-name-{}", dev(5).hex()));
    assert!((name - sam).abs() <= gpui::px(1.0), "{name:?}, not {sam:?}");
    within(cx, format!("voice-tile-blocked-mute-{}", dev(7).hex()));
}

/// A large tile's caption ends before Grid and full screen, however long the name is.
#[gpui::test]
fn a_large_tile_s_name_ends_before_its_buttons(cx: &mut TestAppContext) {
    let mut s = (*sharing(3, &[])).clone();
    let name = "Maximiliana-Alexandrina von Hohenlohe-Schillingsfuerst";
    s.members.get_mut(&COMMUNITY).expect("members")[1].display = name.into();
    let device = DeviceId([101; 16]).hex();
    let cx = host_stage(cx, Arc::new(s), 375.0, 700.0);
    let tile = selector(format!("voice-tile-box-{device}"));
    let at = cx.debug_bounds(tile).expect("the tile").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    redraw(cx);
    let caption = selector(format!("voice-tile-caption-{device}"));
    let caption = cx.debug_bounds(caption).expect("the caption");
    let grid = cx.debug_bounds("voice-tile-grid").expect("Grid");
    let gap = grid.left() - caption.right();
    assert!(
        (gpui::px(3.0)..=gpui::px(6.0)).contains(&gap),
        "{caption:?} {grid:?}"
    );
}

/// Jonas, "show both icons": a person muted and deafened shows mic-off then headphones-off, side by side, in the sidebar
/// row and on their tile; a person muted only shows mic-off alone. The row's name says both states.
#[gpui::test]
fn muted_and_deafened_shows_both_glyphs(cx: &mut TestAppContext) {
    let mut s = (*state(4)).clone();
    let both = flags::IN_CALL | flags::SELF_MUTE | flags::SELF_DEAF;
    let only = flags::IN_CALL | flags::SELF_MUTE;
    s.voice.place(
        VOICE,
        Some(VOICE.0),
        (0..4u8)
            .map(|i| VoiceParticipant {
                user_id: UserId([i; 16]),
                device_id: DeviceId([100 + i; 16]),
                flags: match i {
                    2 => both,
                    3 => only,
                    _ => flags::IN_CALL,
                },
                own: i == 0,
            })
            .collect(),
    );
    let people = voice::people(&s, &channel());
    let by = |i: u8| {
        people
            .iter()
            .find(|p| p.user == UserId([i; 16]))
            .expect("listed")
    };
    assert!(voice::person_state_label(by(2)).ends_with(", muted, deafened"));
    assert!(voice::person_state_label(by(3)).ends_with(", muted"));
    let cx = host(cx, Arc::new(s));
    type Id = fn(u8) -> String;
    let places: [(&str, Id); 2] = [
        ("person", |i| UserId([i; 16]).hex()),
        ("tile", |i| DeviceId([100 + i; 16]).hex()),
    ];
    for (place, id) in places {
        let glyph = |cx: &mut VisualTestContext, name: &str, i: u8| {
            cx.debug_bounds(selector(format!("voice-{place}-{name}-{}", id(i))))
        };
        let mic = glyph(cx, "mic-off", 2).unwrap_or_else(|| panic!("{place}: mic-off"));
        let ears = glyph(cx, "headphone-off", 2).unwrap_or_else(|| panic!("{place}: headphones"));
        assert!(
            mic.right() <= ears.left(),
            "{place}: mic-off, then headphones-off"
        );
        assert!(
            (mic.center().y - ears.center().y).abs() < gpui::px(1.0),
            "{place}: side by side"
        );
        assert!(glyph(cx, "mic-off", 3).is_some(), "{place}: muted only");
        assert!(
            glyph(cx, "headphone-off", 3).is_none(),
            "{place}: muted only shows one"
        );
    }
}

/// `silentByChoice`: a person who says they are muted and sends no camera or screen is not expected to send a frame, so
/// their not-heard tile shows the muted glyph alone; an unverified stream keeps its word whoever the person is; a stranger's
/// stream (an identity that is no device id) has a tile with the unverified word and no name.
#[gpui::test]
fn a_muted_person_who_is_not_heard_says_nothing_and_a_stranger_is_unverified(
    cx: &mut TestAppContext,
) {
    let mut s = (*state(4)).clone();
    let dev = |i: u8| DeviceId([100 + i; 16]);
    s.voice.place(
        VOICE,
        Some(VOICE.0),
        (0..4u8)
            .map(|i| VoiceParticipant {
                user_id: UserId([i; 16]),
                device_id: dev(i),
                flags: flags::IN_CALL | if i == 2 { flags::SELF_MUTE } else { 0 },
                own: i == 0,
            })
            .collect(),
    );
    // 1: not heard, unmuted. 2: not heard, muted. 3: in the room only (unverified), unmuted.
    s.voice.sfu_remotes = [1, 2, 3].map(|i| SfuRemote::Device(dev(i))).to_vec();
    s.voice
        .sfu_remotes
        .push(SfuRemote::Other("guest-7".to_owned()));
    s.voice.verified_peers.clear();
    s.voice.screen_streams.clear();
    s.voice.call.roster = [1, 2]
        .map(|i| (UserId([i; 16]), dev(i), u16::from(i)))
        .to_vec();
    let stranger = SfuRemote::Other("guest-7".to_owned()).device();
    let cx = host(cx, Arc::new(s));
    let word = |cx: &mut VisualTestContext, d: DeviceId| {
        cx.debug_bounds(selector(format!("voice-tile-state-{}", d.hex())))
            .is_some()
    };
    assert!(word(cx, dev(1)), "not heard yet");
    assert!(!word(cx, dev(2)), "muted and not heard: the glyph alone");
    assert!(word(cx, dev(3)), "unverified stream");
    assert!(word(cx, stranger), "a stranger's stream is unverified too");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_tile_states() {
    // Mira is not heard yet (in the room and the roster), Björn (muted) is connecting, Lin (deafened) is not heard but
    // says it with the glyph alone, Sam's stream is unverified; Ada's own tile is ok.
    shoot_group(
        "voice-tile-states",
        &[
            "not-heard mira",
            "connecting bjorn",
            "not-heard lin",
            "unverified sam",
        ],
    );
}

/// Task 36 (Decision D9): the now-playing bar on top of the voice stage (`voice/music-stage-bar`: Ada in the Lounge with Glenn,
/// the pinned Bot, whose player holds a playing track and two queued). The web's frame of it needs a Bot playing real audio
/// in a real call, so the bar is checked here, by eye against NowPlaying.css `.d-np--stage`: 48px, the Bot's square, the
/// bars, the title and meta over the 3px bar, the three controls and "2 up next", first in the body above the tiles.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_music_stage_bar() {
    shoot_fixture(
        "music-stage-bar",
        "music-stage-bar",
        &["media mira", "media glenn"],
    );
}

/// Soundboard plan Task 12: the picker open over Ada's call in Harbour (`voice/soundboard`: three favourites among twelve
/// sounds, the slider at 80 %, Ada the owner), beside the design's `voice-panel/png/soundboard.png` "Open".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_soundboard_open() {
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("soundboard"),
        "soundboard-open",
        |driver| {
            let reply = driver.request("sound-sim open");
            assert_eq!(reply, "ok", "sound-sim open: {reply}");
            driver.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/soundboard-open differs from its golden shot: {e}"));
}

/// The picker's empty card over Ada's call in Midgard (`voice/stage`: no sounds, Ada the owner, so "Add sound" shows),
/// beside the design's soundboard.html empty state: the body wraps inside the card, two centred lines with their spaces
/// (alpha.38 set the wrapped lines side by side, one line wider than the card reading "herecan").
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_soundboard_empty() {
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("stage"),
        "soundboard-empty",
        |driver| {
            let reply = driver.request("sound-sim open");
            assert_eq!(reply, "ok", "sound-sim open: {reply}");
            driver.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/soundboard-empty differs from its golden shot: {e}"));
}

/// A name of the most characters a name holds ("Alla ska lyda på mig nu!", `voice/soundboard-long`: "airhorn" renamed), in
/// the favourites with the pointer over it (tile 0: its star toggle and preview control show) and at rest in the server's
/// section with its star: both end in an ellipsis before the glyphs at their right (alpha.38 drew the hover controls on
/// top of the name's last letters).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_soundboard_long_name() {
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("soundboard-long"),
        "soundboard-long-name",
        |driver| {
            let reply = driver.request("sound-sim hover-0");
            assert_eq!(reply, "ok", "sound-sim hover-0: {reply}");
            driver.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/soundboard-long-name differs from its golden shot: {e}"));
}

/// Voice overlay Task 2: the overlay's view in a plain test window (the platform window is Task 3's), one golden per
/// state: two speakers, a 60-character name cut with an ellipsis, ten speakers (seven rows and "+3"), a row half faded
/// and two speakers anchored at the bottom right (rows grow upward). Nobody speaking draws nothing: asserted on the live
/// overlay (`overlay_window::nobody_speaking_draws_no_row`), not by a golden.
macro_rules! native_overlay {
    ($($test:ident => $what:literal, $golden:literal),* $(,)?) => {$(
        #[test]
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            dilla_parity::screen::assert_native_screen(
                &parity_fixture("overlay"),
                $golden,
                |driver| {
                    let reply = driver.request(concat!("overlay-sim ", $what));
                    assert_eq!(reply, "ok", "overlay-sim {}: {reply}", $what);
                    driver.wait_idle();
                },
            )
            .unwrap_or_else(|e| panic!("native/{} differs from its golden shot: {e}", $golden));
        }
    )*};
}

native_overlay! {
    native_overlay_two => "two", "overlay-two",
    native_overlay_long_name => "long", "overlay-long-name",
    native_overlay_overflow => "ten", "overlay-overflow",
    native_overlay_fade => "fade", "overlay-fade",
    native_overlay_bottom_right => "two-bottom-right", "overlay-bottom-right",
}

/// Soundboard plan Task 12: the add dialog's second step (a twelve-second file chosen, its selection trimmed to 2.4 s to
/// 6.0 s, the icon and name beside it), beside the design's `voice-panel/png/add-sound.png` "2 - Trim, icon and name".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_add_sound_trim() {
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("soundboard"),
        "add-sound-trim",
        |driver| {
            let reply = driver.request("sound-sim add");
            assert_eq!(reply, "ok", "sound-sim add: {reply}");
            // The decode runs in the background: settle until the waveform is drawn, then trim.
            std::thread::sleep(std::time::Duration::from_millis(500));
            driver.wait_idle();
            let reply = driver.request("sound-sim trim");
            assert_eq!(reply, "ok", "sound-sim trim: {reply}");
            driver.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/add-sound-trim differs from its golden shot: {e}"));
}

/// Editing a sound (voice room handoff): `sound-sim <step>` for each of `steps` over `fixture`. The focus stays where the
/// app put it, for the pictures of the name selected and of its ring.
fn shoot_sound(fixture: &str, golden: &str, steps: &[&str]) {
    dilla_parity::screen::assert_native_screen_focused(
        &parity_fixture(fixture),
        golden,
        |driver| {
            driver.rest();
            for step in steps {
                let reply = driver.request(&format!("sound-sim {step}"));
                assert_eq!(reply, "ok", "sound-sim {step}: {reply}");
                driver.wait_idle();
            }
        },
    )
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

macro_rules! native_sound {
    ($($test:ident => $golden:literal, $fixture:literal, $steps:expr),* $(,)?) => {$(
        #[test]
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            shoot_sound($fixture, $golden, &$steps);
        }
    )*};
}

// The boards Sound-Edit (the tile's menu for a holder of Manage sounds, for the uploader and for anybody else; the dialog)
// and Sound-Refusals (each answer of the instance, and an empty name).
native_sound! {
    native_sound_menu => "sound-menu", "soundboard", ["menu"],
    native_sound_menu_uploader => "sound-menu-uploader", "soundboard-uploader", ["menu"],
    native_sound_menu_other => "sound-menu-other", "soundboard-uploader", ["menu-other"],
    native_sound_edit => "sound-edit", "soundboard", ["edit"],
    native_sound_edit_icons => "sound-edit-icons", "soundboard", ["edit", "edit-icons"],
    native_sound_edit_saving => "sound-edit-saving", "soundboard", ["edit", "edit-saving"],
    native_sound_edit_full => "sound-edit-full", "soundboard", ["edit", "edit-full"],
    native_sound_edit_empty => "sound-edit-empty", "soundboard", ["edit", "edit-empty"],
    native_sound_edit_taken => "sound-edit-taken", "soundboard", ["edit", "edit-taken"],
    native_sound_edit_offline => "sound-edit-offline", "soundboard", ["edit", "edit-offline"],
    native_sound_edit_timed_out => "sound-edit-timed-out", "soundboard", ["edit", "edit-timed-out"],
    native_sound_edit_forbidden => "sound-edit-forbidden", "soundboard", ["edit", "edit-forbidden"],
    native_sound_edit_removed => "sound-edit-removed", "soundboard", ["edit", "edit-removed"],
    native_sound_edit_removed_unnamed => "sound-edit-removed-unnamed", "soundboard", ["edit", "edit-removed-unnamed"],
    native_sound_edit_changed => "sound-edit-changed", "soundboard", ["edit", "edit-changed"],
    native_sound_edit_failed => "sound-edit-failed", "soundboard", ["edit", "edit-failed"],
    native_sound_edit_unsure => "sound-edit-unsure", "soundboard", ["edit", "edit-unsure"],
}

/// #37 (desktop polish 1, Task 12): your own live share sends no sound (`voice/share-no-sound`: Ada alone in the Lounge,
/// sharing, `voice-sim share ada test-pattern`). Its tile's caption reads "LIVE Your screen", then the no-sound glyph and
/// "Sharing without sound" in `--warn`, then Add sound, which opens the application chooser.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_share_no_sound() {
    shoot_fixture(
        "share-no-sound",
        "voice-share-no-sound",
        &["share ada test-pattern"],
    );
}

/// Share flow: the share dialog and its system-picks form
/// over Ada's call (`voice/share-no-sound`), each in a fixed state (`share-sim`, `screens::share_picker::simulate`).
fn shoot_share(golden: &str, state: &str) {
    dilla_parity::screen::assert_native_screen(
        &parity_fixture("share-no-sound"),
        golden,
        |driver| {
            let reply = driver.request(&format!("share-sim {state}"));
            assert_eq!(reply, "ok", "share-sim {state}: {reply}");
        },
    )
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

macro_rules! share_shots {
    ($($test:ident => $golden:literal, $state:literal;)*) => {$(
        #[test]
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            shoot_share($golden, $state);
        }
    )*};
}

share_shots! {
    // Share flow (docs/design/signal/share/share.html, frames 1-3): the dialog opens on the Windows tab with nothing
    // selected; a window selected (its own sound, Share at once); a screen selected (No sound), and with All apps chosen.
    native_share_sound_nothing => "share-sound-nothing", "nothing";
    native_share_sound_window => "share-sound-window", "window";
    native_share_sound_screen => "share-sound-screen", "screen";
    native_share_sound_screen_all_apps => "share-sound-screen-all-apps", "screen-all-apps";
    // The quality popover, from the button at the bottom left.
    native_share_sound_quality_open => "share-sound-quality-open", "quality-open";
    // Where the system picks (GNOME on Wayland): sound and quality first, then Continue.
    native_share_system_picks => "share-system-picks", "system-picks";
}

/// Share flow (docs/design/signal/share/share-stop.html, frames 2 and 4; frame 1 is `voice-share-no-sound`): Ada shares
/// (`voice/share-no-sound`, `voice-sim share ada test-pattern`), then `prepare` points at the bar or opens Your share.
/// The pointer is not rested before the frame.
fn shoot_sharing(golden: &str, prepare: impl FnOnce(&mut dilla_parity::Driver)) {
    dilla_parity::screen::assert_native_screen_focused(
        &parity_fixture("share-no-sound"),
        golden,
        |driver| {
            let reply = driver.request("voice-sim share ada test-pattern");
            assert_eq!(reply, "ok", "voice-sim share: {reply}");
            driver.wait_idle();
            prepare(driver);
            driver.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// share-stop.html frame 2: under the pointer the bar's label turns red and reads "Stop sharing", at the same width.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_share_bar_hover() {
    shoot_sharing("voice-share-bar-hover", |driver| {
        driver.hover("voice-share");
        driver.wait_idle();
        driver.advance(1000);
    });
}

/// share-stop.html frame 4: the arrow beside the label opens Your share (the live picture, the sound, the quality, Stop).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_share_live_popover() {
    shoot_sharing("voice-share-live-popover", |driver| {
        driver.click("voice-share-quality");
    });
}

/// Moves the focus with Tab (from no focus, the pointer rested) to the element the accessibility tree names `name`;
/// answers its bounds (logical px: x, y, width, height).
fn focus_named(driver: &mut dilla_parity::Driver, name: &str) -> [f64; 4] {
    driver.rest();
    let mut seen = Vec::new();
    for _ in 0..80 {
        driver.press("tab");
        driver.wait_idle();
        let tree = driver.a11y_tree();
        let focused = tree.focused();
        let here = focused.and_then(|n| n.name()).unwrap_or("-").to_owned();
        if here == name {
            return focused
                .and_then(|n| n.bounds)
                .expect("a focused element has bounds");
        }
        seen.push(here);
    }
    panic!("Tab never reached {name}: {seen:?}");
}

/// Fix round 3 (Jonas 2026-12-04): focus reads as a ring only, never a fill, on every focusable. In the frame with the
/// element at `bounds` focused: 1px outside its edge is the `--accent` ring; 4px inside, beside its content, is not.
fn ring_only(frame: &dilla_parity::RgbaImage, bounds: [f64; 4], what: &str) {
    let scale = f64::from(frame.width()) / 1280.0;
    let at = |x: f64, y: f64| {
        let p = frame.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]))
    };
    let accent = |(r, _, b): (i32, i32, i32)| b > 150 && b > r + 40;
    let [x, y, _, h] = bounds;
    let mid = y + h / 2.0;
    assert!(
        accent(at(x - 1.0, mid)),
        "{what}: the ring around it ({:?})",
        at(x - 1.0, mid)
    );
    assert!(
        !accent(at(x + 4.0, mid)),
        "{what}: no fill inside it ({:?})",
        at(x + 4.0, mid)
    );
}

/// Shoots `golden` over `voice/share-no-sound` (after `sim`, a `share-sim` state, if any) with the element named `name`
/// focused and held, and checks that its focus is a ring only ([`ring_only`]).
fn shoot_focused(golden: &str, sim: Option<&str>, name: &str) {
    dilla_parity::screen::assert_native_screen_focused(
        &parity_fixture("share-no-sound"),
        golden,
        |driver| {
            if let Some(state) = sim {
                let reply = driver.request(&format!("share-sim {state}"));
                assert_eq!(reply, "ok", "share-sim {state}: {reply}");
            }
            let bounds = focus_named(driver, name);
            driver.wait_idle();
            ring_only(&driver.screenshot(), bounds, name);
        },
    )
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// A sound pill (the share picker's chosen No sound, a screen selected; the pills are one tab stop): a ring, no fill.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn focus_never_fills_a_clear_button() {
    shoot_focused("focus-ring-sound-toggle", Some("screen"), "No sound");
}

/// A clear icon button (the channel list's New channel) and a clear call-bar control (Camera): a ring, no fill.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn focus_never_fills_an_icon_button() {
    shoot_focused(
        "focus-ring-channel-add",
        None,
        "New channel in Midgard Crew",
    );
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn focus_never_fills_a_call_bar_control() {
    shoot_focused("focus-ring-call-bar", None, "Camera");
}

/// #37 fix round 1: the same hint on a narrow tile: Ada shares without sound while Sam's share has the stage's focus
/// (`voice/stage-group`, every other person's media there), so her share sits in the film strip. Its caption keeps "LIVE
/// Your screen", the glyph and Add sound whole; "Sharing without sound" gives way with an ellipsis.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_voice_share_no_sound_strip() {
    shoot_group(
        "voice-share-no-sound-strip",
        &[
            ALL_MEDIA,
            &["screen sam test-pattern", "share ada test-pattern"],
        ]
        .concat(),
    );
}

/// alpha.30 Task 21 (Jonas, 2026-12-10: "you need to go to afk channel if you dont transmit anything"): only transmitting
/// holds off the AFK move; the window's input does not report (there is no input path to the instance's AFK clock), and
/// a member who is muted sends nothing. The community's AFK timeout is 60 s; alice joins, her window reads the AFK
/// snapshot, and 90 s (the host's clock) later, with window input throughout and no speech, the sweep moves her.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn window_input_does_not_hold_off_the_afk_move(cx: &mut TestAppContext) {
    let tag = "t-afk-activity";
    let media = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (host, alice, community, voice) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let (host, alice, c, v) = tokio::task::spawn_blocking(move || {
            let (c, v) = call_world::voice_community(&host, &alice, &[]);
            call_world::clear_session(&alice);
            (host, alice, CommunityId(c), ChannelId(v))
        })
        .await
        .unwrap();
        let a = call_world::start(&alice).await;
        call_world::connected(&a).await;
        a.voice().start();
        until(&a, "the voice channel is listed", |s| {
            s.channel(v).is_some()
        })
        .await;
        a.server_admin()
            .set_afk(c, 60)
            .wait()
            .await
            .expect("the AFK timeout is 60 s");
        (host, Rc::new(a), c, v)
    });
    cx.update(dilla_desktop::install);
    let win = window_for(cx, &alice);
    let wa = win.window_id();
    cx.update(|cx| voice::join(voice, wa, cx));
    cx.run_until_parked();
    rt.block_on(until(&alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    // The shell syncs every new state: the window reads the community's AFK snapshot, then reports the join.
    let resync = |cx: &mut TestAppContext| {
        let s = alice.state().borrow().clone();
        cx.update(|cx| voice::sync(wa, s, Some(&alice), cx));
    };
    resync(cx);
    rt.block_on(until(&alice, "the AFK snapshot is read", |s| {
        s.ring
            .afk
            .get(&community)
            .is_some_and(|a| a.channel.is_some())
    }));
    resync(cx);
    std::thread::sleep(std::time::Duration::from_secs(1));
    // Window input is not a report: there is nothing to call, and a muted member does not speak.
    call_world::advance_clock(&host.control, 45, false);
    std::thread::sleep(std::time::Duration::from_secs(1));
    call_world::advance_clock(&host.control, 45, false);
    rt.block_on(until(
        &alice,
        "the sweep moves alice out of the call",
        |s| s.voice.call.phase == CallPhase::Idle,
    ));
    drop((win, alice, host, rt));
    // The process's call media slot goes last.
    drop(media);
}

// ---- system-wide shortcuts (desktop polish 1, #161) ------------------------------------------------------------------

/// A system-wide backend that registers every bound action as observed (the X11 observer's answer), with no thread.
struct Observed;

impl dilla_desktop::native::global_keys::Backend for Observed {
    fn register(
        &mut self,
        keys: &voice::keys::VoiceKeys,
        _: dilla_desktop::native::global_keys::Generation,
    ) -> Vec<(
        voice::keys::VoiceAction,
        dilla_desktop::native::global_keys::Registration,
    )> {
        voice::keys::VoiceAction::ALL
            .into_iter()
            .filter(|a| keys.get(*a).is_some())
            .map(|a| (a, dilla_desktop::native::global_keys::Registration::Active))
            .collect()
    }

    fn clear(&mut self) {}
}

fn observed(cx: &mut gpui::App) {
    dilla_desktop::native::global_keys::use_backend(
        Rc::new(|_, _, _| Box::new(Observed)),
        Ok(()),
        cx,
    );
}

/// What a system-wide backend observed, delivered on the UI thread.
fn observe(
    action: voice::keys::VoiceAction,
    edge: dilla_desktop::native::global_keys::Edge,
    cx: &mut gpui::App,
) {
    use dilla_desktop::native::global_keys;
    global_keys::handle(global_keys::Event::Key(action, edge), cx);
}

/// #161: while push to talk works system-wide, the window losing the focus does not let go of it (the key is still held
/// in the other app); only the observed release does. With the switch off a focus loss lets go at once (review B).
#[gpui::test]
fn focus_loss_releases_only_when_not_system_wide(cx: &mut TestAppContext) {
    use dilla_desktop::native::global_keys::{self, Edge};
    use voice::keys::VoiceAction::PushToTalk;
    let vcx = host(cx, state(2));
    let w = vcx.update(|window, _| voice::wid(window));
    // No release delay: a let-go is seen at once.
    vcx.update(|_, cx| {
        observed(cx);
        voice::set_ptt_key(w, Some(("f13".into(), 0)), cx);
    });
    let focus = stage_focus(vcx);
    vcx.update(|window, cx| focus.focus(window, cx));
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    // Off: the window deactivating lets go.
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("f13").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| voice::window_deactivated(w, cx));
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "off: released"
    );
    // On: held through the focus loss, until the observer sees the key come up.
    vcx.update(|_, cx| global_keys::set_enabled(true, cx));
    assert!(vcx.update(|_, cx| global_keys::ptt_system_wide(cx)));
    vcx.update(|_, cx| observe(PushToTalk, Edge::Pressed, cx));
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| voice::window_deactivated(w, cx));
    assert!(
        vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "on: still held in the other app"
    );
    vcx.update(|_, cx| observe(PushToTalk, Edge::Released, cx));
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "the observed release lets go"
    );
    vcx.update(|_, cx| global_keys::set_enabled(false, cx));
}

/// #161, re-review N1: a hold only the window's own key started (no system-wide Pressed edge reached it: a portal
/// trigger that differs from Dilla's key, an observer that missed it) is released when the window loses the focus, even
/// while push to talk works system-wide, since nothing would see its release in the other app.
#[gpui::test]
fn a_window_hold_without_a_global_edge_is_released_on_focus_loss(cx: &mut TestAppContext) {
    use dilla_desktop::native::global_keys::{self, Edge};
    use voice::keys::VoiceAction::PushToTalk;
    let vcx = host(cx, state(2));
    let w = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| {
        observed(cx);
        voice::set_ptt_key(w, Some(("f13".into(), 0)), cx);
        global_keys::set_enabled(true, cx);
    });
    assert!(vcx.update(|_, cx| global_keys::ptt_system_wide(cx)));
    let focus = stage_focus(vcx);
    vcx.update(|window, cx| focus.focus(window, cx));
    vcx.update(|window, _| window.activate_window());
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let press = |vcx: &mut VisualTestContext| {
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("f13").unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.run_until_parked();
    };
    press(vcx);
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| voice::window_deactivated(w, cx));
    assert!(
        !vcx.update(|_, cx| voice::ptt_sending(w, cx)),
        "no global edge reached the hold: released"
    );
    // The same key, also seen system-wide (the observer's edge after the window's own): held through the focus loss.
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    press(vcx);
    vcx.update(|_, cx| observe(PushToTalk, Edge::Pressed, cx));
    vcx.update(|_, cx| voice::window_deactivated(w, cx));
    assert!(vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| observe(PushToTalk, Edge::Released, cx));
    assert!(!vcx.update(|_, cx| voice::ptt_sending(w, cx)));
    vcx.update(|_, cx| global_keys::set_enabled(false, cx));
}

/// #161: an observed edge goes to the windows whose call is not idle, and to no other; after the switch went off, an
/// edge still in the channel reaches nobody.
#[gpui::test]
fn events_reach_only_windows_in_a_call(cx: &mut TestAppContext) {
    use dilla_desktop::native::global_keys::{self, Edge};
    use voice::keys::VoiceAction::PushToTalk;
    let vcx = host(cx, state(2));
    let in_call = vcx.update(|window, _| voice::wid(window));
    let (_, idle_cx) = vcx.add_window_view(|_, _| Host);
    let idle = idle_cx.update(|window, cx| {
        let w = voice::wid(window);
        voice::sync(w, Arc::new(AppState::default()), None, cx);
        w
    });
    idle_cx.update(|_, cx| {
        observed(cx);
        voice::set_ptt_key(in_call, Some(("f13".into(), 0)), cx);
        voice::set_ptt_key(idle, Some(("f13".into(), 0)), cx);
        global_keys::set_enabled(true, cx);
        observe(PushToTalk, Edge::Pressed, cx);
    });
    assert!(idle_cx.update(|_, cx| voice::ptt_sending(in_call, cx)));
    assert!(
        !idle_cx.update(|_, cx| voice::ptt_sending(idle, cx)),
        "an idle window's microphone stays closed"
    );
    idle_cx.update(|_, cx| {
        observe(PushToTalk, Edge::Released, cx);
        global_keys::set_enabled(false, cx);
        observe(PushToTalk, Edge::Pressed, cx);
    });
    assert!(
        !idle_cx.update(|_, cx| voice::ptt_sending(in_call, cx)),
        "off: dropped"
    );
}

/// A call of 10 tiles at 1280x800 with tile 0 focused: the film strip holds the other nine and overflows.
fn strip_of_nine(cx: &mut TestAppContext) -> &mut VisualTestContext {
    let cx = host(cx, state(10));
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    area(cx, |ui| {
        ui.focused = Some(voice::tiles(&ui.state, VOICE)[0].clone());
        ui.selected = 0;
    });
    for _ in 0..3 {
        redraw(cx);
    }
    cx
}

/// Desktop polish 2 (§3): an arrow key that selects a tile the film strip hides scrolls the strip just enough to show it:
/// the tile's right edge lands at the strip's end (less the strip's own padding), not in the middle.
#[gpui::test]
fn an_arrow_selection_reveals_its_strip_tile(cx: &mut TestAppContext) {
    let cx = strip_of_nine(cx);
    let stage = stage_focus(cx);
    cx.update(|window, cx| window.focus(&stage, cx));
    for _ in 0..9 {
        press(cx, "right");
        redraw(cx);
    }
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.selected), 9);
    let strip = cx.debug_bounds("voice-film-strip").expect("the strip");
    let tile = cx
        .debug_bounds("voice-strip-tile-8")
        .expect("the last strip tile");
    assert!(
        tile.left() >= strip.left() && tile.right() <= strip.right(),
        "the selected tile is inside the strip: {tile:?} in {strip:?}"
    );
    let gap = gpui::px(10.0);
    assert!(
        (f32::from(tile.right()) - f32::from(strip.right() - gap)).abs() <= 1.0,
        "scrolled just enough, not centred: {tile:?} in {strip:?}"
    );
    // Back to the first strip tile: the strip returns to its start, one gap inside its left edge.
    for _ in 0..8 {
        press(cx, "left");
        redraw(cx);
    }
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.selected), 1);
    assert_eq!(
        area(cx, |ui| ui.strip_scroll.offset().x),
        gpui::px(0.0),
        "the strip is back at its start"
    );
    let tile0 = cx.debug_bounds("voice-strip-tile-0").expect("tile 0");
    assert!(
        (f32::from(tile0.left()) - f32::from(strip.left() + gap)).abs() <= 1.0,
        "tile 0 sits one gap inside the left edge: {tile0:?} in {strip:?}"
    );
    press(cx, "right");
    redraw(cx);
    let before = area(cx, |ui| ui.strip_scroll.offset());
    press(cx, "left");
    redraw(cx);
    redraw(cx);
    assert_eq!(
        area(cx, |ui| ui.strip_scroll.offset()),
        before,
        "stepping back to a tile already in view leaves the strip where it is"
    );
}

/// Desktop polish 2 (§3): the main tile is not in the strip, so selecting it (by the arrows or by the pointer) scrolls
/// nothing.
#[gpui::test]
fn selecting_the_main_tile_scrolls_nothing(cx: &mut TestAppContext) {
    let cx = strip_of_nine(cx);
    let strip = cx.debug_bounds("voice-film-strip").expect("the strip");
    cx.simulate_event(gpui::ScrollEvent {
        position: strip.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(-150.0), gpui::px(0.0))),
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    redraw(cx);
    redraw(cx);
    let scrolled = area(cx, |ui| ui.strip_scroll.offset());
    assert!(scrolled.x < gpui::px(0.0), "the wheel scrolled the strip");
    // By the arrows: select tile 1, then back to the main tile 0.
    let stage = stage_focus(cx);
    cx.update(|window, cx| window.focus(&stage, cx));
    area(cx, |ui| ui.selected = 1);
    press(cx, "left");
    redraw(cx);
    assert_eq!(area(cx, |ui| ui.selected), 0);
    assert_eq!(area(cx, |ui| ui.strip_scroll.offset()), scrolled);
    // By the pointer: a click on a strip tile makes it the main tile, which is not in the strip.
    let strip = cx.debug_bounds("voice-film-strip").expect("the strip");
    let clicked = [
        "voice-strip-tile-0",
        "voice-strip-tile-1",
        "voice-strip-tile-2",
        "voice-strip-tile-3",
        "voice-strip-tile-4",
        "voice-strip-tile-5",
    ]
    .into_iter()
    .filter_map(|id| cx.debug_bounds(id))
    .find(|b| b.left() >= strip.left() + gpui::px(10.0) && b.right() <= strip.right())
    .expect("a strip tile in view");
    let before = area(cx, |ui| ui.focused.clone());
    cx.simulate_click(clicked.center(), gpui::Modifiers::none());
    redraw(cx);
    assert_ne!(
        area(cx, |ui| ui.focused.clone()),
        before,
        "the click moved the tile to the main view"
    );
    assert_eq!(area(cx, |ui| ui.strip_scroll.offset()), scrolled);
}

/// Batch 4 (T15): a person this device blocked still shares the voice channel and is still heard, so their tile says
/// "Blocked" with a chip, "Mute for me", that mutes them for you in one click. Another person's tile and the own tile have
/// neither, and pressing the chip does not also select the tile.
#[gpui::test]
fn a_blocked_persons_voice_tile_is_marked_and_mutes_for_me_in_one_click(cx: &mut TestAppContext) {
    let device = |i: u8| DeviceId([100 + i; 16]).hex();
    let marker = |i: u8| selector(format!("voice-tile-blocked-{}", device(i)));
    let chip = |i: u8| selector(format!("voice-tile-blocked-mute-{}", device(i)));
    let cx = host(cx, state(3));
    for i in 0..3 {
        assert!(
            cx.debug_bounds(marker(i)).is_none(),
            "nobody is blocked yet"
        );
    }
    let mut blocked = (*state(3)).clone();
    blocked.blocked.insert(UserId([2; 16]));
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), Arc::new(blocked), None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds(marker(2)).is_some(),
        "the blocked tile says so"
    );
    assert!(
        cx.debug_bounds(chip(2)).is_some(),
        "with its Mute for me chip"
    );
    for i in 0..2 {
        assert!(
            cx.debug_bounds(marker(i)).is_none(),
            "tile {i} is not blocked"
        );
        assert!(cx.debug_bounds(chip(i)).is_none(), "tile {i} has no chip");
    }
    let before = area(cx, |ui| ui.focused.clone());
    let at = cx.debug_bounds(chip(2)).expect("the chip").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        area(cx, |ui| ui.focused.clone()),
        before,
        "the chip's press is its own: the tile is not selected"
    );
}

/// The same chip in a live call: one press sets the person's volume to 0 in this device's voice settings (which the call
/// plays at), a second puts it back.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_blocked_persons_chip_mutes_them_for_me_in_a_live_call(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let w = call_world_with_peer("t15-chip");
    cx.update(dilla_desktop::install);
    let mut vcx = live_stage(cx, &w.alice, w.voice);
    let wa = vcx.update(|window, _| voice::wid(window));
    vcx.update(|_, cx| voice::join(w.voice, wa, cx));
    vcx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    let bob_media = bob_with_media(&w);
    let bob = w.bob.state().borrow().account.user_id.unwrap();
    w.rt.block_on(until(&w.alice, "alice has bob's tile", |s| {
        voice::tiles(s, w.voice)
            .iter()
            .any(|k| k.user == bob && !k.screen)
    }));
    w.rt.block_on(async { w.alice.blocks().block(bob).await.unwrap().unwrap() });
    resync(&mut vcx, &w.alice);
    let device = vcx.update(|window, cx| {
        voice::tiles(
            &voice::ui_of(voice::wid(window), cx).unwrap().state,
            w.voice,
        )
        .into_iter()
        .find(|k| k.user == bob && !k.screen)
        .expect("bob's tile")
        .device
    });
    let volume =
        |c: &dilla_client::Client| c.voice_prefs().values().volumes.get(&bob.hex()).copied();
    let chip = selector(format!("voice-tile-blocked-mute-{}", device.hex()));
    assert_eq!(volume(&w.alice), None, "still heard at 100 %");
    click(&mut vcx, chip);
    assert_eq!(volume(&w.alice), Some(0), "muted for alice");
    click(&mut vcx, chip);
    assert_eq!(volume(&w.alice), None, "back to 100 %");
    bob_media.quit();
}

/// The AFK row's people, as the channel list draws them under the row of `.0`.
struct AfkRowHost(Channel);

impl Render for AfkRowHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(voice::channel_people(&self.0, window, cx))
    }
}

/// Live bug T8 (Jonas 2026-12-04, "you're not visible in the AFK channel"), on a real instance: a window that has read
/// nothing of the server's AFK list draws the AFK row, and the row reads it; bob then goes AFK, op 55 brings it, and the
/// row lists him.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_afk_row_reads_the_away_list_and_lists_who_goes_away(cx: &mut TestAppContext) {
    let w = call_world("t-afk-row");
    let community = w
        .alice
        .state()
        .borrow()
        .channel(w.voice)
        .expect("the voice channel")
        .community_id;
    let builtin = |c: &Channel| {
        c.community_id == community
            && c.kind == 1
            && dilla_client::features::ring::is_builtin_afk(c.id, c.position.into(), None)
    };
    let afk =
        w.rt.block_on(until(&w.alice, "the AFK channel is listed", |s| {
            s.channels.iter().any(builtin)
        }))
        .channels
        .iter()
        .find(|c| builtin(c))
        .cloned()
        .expect("the AFK channel");
    assert!(
        !w.alice.state().borrow().ring.afk.contains_key(&community),
        "nothing has read the AFK list yet"
    );
    cx.update(dilla_desktop::install);
    let win = cx.add_window({
        let afk = afk.clone();
        move |_, _| AfkRowHost(afk)
    });
    let id = win.window_id();
    let vcx = &mut VisualTestContext::from_window(win.into(), cx);
    let resync = |vcx: &mut VisualTestContext| {
        let s = w.alice.state().borrow().clone();
        vcx.update(|window, cx| {
            voice::sync(id, s, Some(&w.alice), cx);
            window.refresh();
        });
        vcx.run_until_parked();
    };
    resync(vcx);
    w.rt.block_on(until(&w.alice, "the AFK row reads the AFK list", |s| {
        s.ring
            .afk
            .get(&community)
            .is_some_and(|a| a.channel == Some(afk.id))
    }));
    let bob = w.bob.state().borrow().account.user_id.expect("bob's id");
    w.rt.block_on(async { w.bob.ring().go_afk(community).await })
        .expect("the answer")
        .expect("bob goes AFK");
    w.rt.block_on(until(&w.alice, "op 55 lists bob away", |s| {
        s.ring.is_away(community, bob)
    }));
    resync(vcx);
    let row: &'static str = format!("voice-person-row-{}", bob.hex()).leak();
    assert!(vcx.debug_bounds(row).is_some(), "the AFK row lists bob");
    let word: &'static str = format!("voice-person-away-{}", bob.hex()).leak();
    assert!(vcx.debug_bounds(word).is_some(), "with the word away");
}

// ---- Live bug T12: the sidebar's person rows open the person menu -------------------------------------------------

/// The people under `channel()`'s row with no stage drawn: the normal case of a call while a text channel is open.
fn sidebar(cx: &mut TestAppContext, s: Arc<AppState>) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| AfkRowHost(channel()));
    cx.update(|window, cx| {
        voice::sync(voice::wid(window), s, None, cx);
        window.refresh();
    });
    cx.run_until_parked();
    cx
}

fn person_row(user: UserId) -> &'static str {
    selector(format!("voice-person-row-{}", user.hex()))
}

/// A right press and its release at `at` (GPUI's right release runs only aux-click listeners).
fn right_click(cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: at,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Right,
        position: at,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
    });
    cx.run_until_parked();
}

fn menu_is_open(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| voice::menu::is_open(voice::wid(window), cx))
}

fn row_focused(cx: &mut VisualTestContext, user: UserId) -> bool {
    cx.update(|window, cx| {
        voice::menu::row_focus(voice::wid(window), VOICE, user, cx)
            .is_some_and(|h| h.is_focused(window))
    })
}

/// Jonas (2026-12-04, a live report from the sidebar): a right-click on a person under a voice row opens their person menu,
/// with their volume and Mute for me, though no stage is open. Profile is the stage's card, so the sidebar leaves it out.
#[gpui::test]
fn a_right_click_on_a_voice_person_row_opens_their_menu(cx: &mut TestAppContext) {
    let cx = sidebar(cx, in_midgard(state(3)));
    let row = cx
        .debug_bounds(person_row(UserId([1; 16])))
        .expect("person 1's row");
    right_click(cx, row.center());
    assert!(menu_is_open(cx), "the person menu opens");
    assert!(
        cx.debug_bounds("voice-person-menu-sidebar").is_some(),
        "the sidebar draws it"
    );
    assert!(
        cx.debug_bounds("voice-person-menu-volume").is_some(),
        "their volume"
    );
    for item in [
        "menu-item-mute-for-me",
        "menu-item-message",
        "menu-item-copy",
    ] {
        assert!(cx.debug_bounds(item).is_some(), "{item} is offered");
    }
    assert!(cx.debug_bounds("menu-item-leave").is_none());
    press(cx, "escape");
    assert!(!menu_is_open(cx));
    // Profile opens their card where the menu was.
    right_click(cx, row.center());
    assert!(cx.debug_bounds("menu-item-profile").is_some());
}

/// VoiceChannelRow.tsx fix rounds 1-2: a person row is a keyboard stop (outside the Tab order); Shift+F10 opens the menu
/// under it, and Escape gives the focus back to the row. Up and Down move between the row's people.
#[gpui::test]
fn shift_f10_on_a_voice_person_row_opens_the_menu_under_it(cx: &mut TestAppContext) {
    let cx = sidebar(cx, state(3));
    let one = UserId([1; 16]);
    let row = cx.debug_bounds(person_row(one)).expect("person 1's row");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(row_focused(cx, one), "a press focuses the row");
    assert!(!menu_is_open(cx), "a left press opens nothing");
    press(cx, "shift-f10");
    assert!(menu_is_open(cx), "Shift+F10 opens the menu");
    let volume = cx
        .debug_bounds("voice-person-menu-volume")
        .expect("their volume");
    assert!(volume.top() >= row.bottom(), "the menu sits under the row");
    assert!(!row_focused(cx, one), "the menu has the focus");
    press(cx, "escape");
    assert!(!menu_is_open(cx));
    assert!(row_focused(cx, one), "the focus is back on the row");
    press(cx, "down");
    assert!(
        row_focused(cx, UserId([2; 16])),
        "Down moves to the next person"
    );
    press(cx, "up");
    press(cx, "up");
    assert!(row_focused(cx, UserId([0; 16])), "Up to the first");
}

/// Your own row offers your own menu (Mute, Deafen, Leave voice) and no volume.
#[gpui::test]
fn the_own_row_menu_has_no_volume(cx: &mut TestAppContext) {
    let cx = sidebar(cx, state(3));
    let row = cx
        .debug_bounds(person_row(UserId([0; 16])))
        .expect("the own row");
    right_click(cx, row.center());
    assert!(menu_is_open(cx));
    for item in ["menu-item-mute", "menu-item-deafen", "menu-item-leave"] {
        assert!(cx.debug_bounds(item).is_some(), "{item} is offered");
    }
    assert!(cx.debug_bounds("voice-person-menu-volume").is_none());
    assert!(cx.debug_bounds("menu-item-mute-for-me").is_none());
}

/// T12 fix round 1: with two of your devices in the call and the other one listed first, your own row still opens your
/// own menu (no volume, no Mute for me, no moderation of yourself).
#[gpui::test]
fn the_own_row_opens_the_own_menu_with_another_own_device_first(cx: &mut TestAppContext) {
    let mut s = (*state(3)).clone();
    let mut book = s.voice.participants(VOICE).to_vec();
    book.insert(
        0,
        VoiceParticipant {
            user_id: UserId([0; 16]),
            device_id: DeviceId([99; 16]),
            flags: flags::IN_CALL,
            own: false,
        },
    );
    s.voice.place(VOICE, Some(VOICE.0), book);
    let cx = sidebar(cx, Arc::new(s));
    let row = cx
        .debug_bounds(person_row(UserId([0; 16])))
        .expect("the own row");
    right_click(cx, row.center());
    assert!(menu_is_open(cx));
    assert!(
        cx.debug_bounds("menu-item-leave").is_some(),
        "your own menu"
    );
    for absent in [
        "voice-person-menu-volume",
        "menu-item-mute-for-me",
        "menu-item-block",
        "menu-item-server-mute",
    ] {
        assert!(cx.debug_bounds(absent).is_none(), "{absent} is not offered");
    }
}

/// With the stage and the sidebar both drawn for the same channel, exactly one popup opens, drawn by the surface it was
/// opened from.
#[gpui::test]
fn the_person_menu_opens_once_with_the_stage_and_the_sidebar_drawn(cx: &mut TestAppContext) {
    let cx = host(cx, state(3));
    let tiles = area(cx, |ui| voice::tiles(&ui.state, VOICE));
    let person1 = tiles
        .iter()
        .find(|k| !k.screen && k.device == DeviceId([101; 16]))
        .expect("person 1's tile");
    let tile = area(cx, |ui| ui.menu.bounds.borrow().get(person1).copied())
        .expect("person 1's tile was laid out");
    right_click(cx, tile.center());
    assert!(menu_is_open(cx));
    assert!(cx.debug_bounds("voice-person-menu-stage").is_some());
    assert!(
        cx.debug_bounds("voice-person-menu-sidebar").is_none(),
        "one popup: the stage's"
    );
    press(cx, "escape");
    let row = cx
        .debug_bounds(person_row(UserId([1; 16])))
        .expect("person 1's row");
    right_click(cx, row.center());
    assert!(menu_is_open(cx));
    assert!(cx.debug_bounds("voice-person-menu-sidebar").is_some());
    assert!(
        cx.debug_bounds("voice-person-menu-stage").is_none(),
        "one popup: the sidebar's"
    );
}

/// A full-screen tile's menu is drawn over the full-screen view: its items take the pointer.
#[gpui::test]
fn a_full_screen_tile_s_menu_is_drawn_over_it(cx: &mut TestAppContext) {
    let cx = host(cx, in_midgard(state(3)));
    let focus = stage_focus(cx);
    cx.update(|window, cx| focus.focus(window, cx));
    press(cx, "enter");
    let key = area(cx, |ui| ui.focused.clone()).expect("a focused tile");
    cx.update(|window, cx| voice::toggle_tile_fullscreen(key.clone(), window, cx));
    cx.run_until_parked();
    let middle = cx.update(|window, _| {
        let s = window.viewport_size();
        gpui::point(s.width / 2.0, s.height / 2.0)
    });
    right_click(cx, middle);
    assert!(menu_is_open(cx));
    let copy = cx.debug_bounds("menu-item-copy").expect("Copy username");
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())),
        Some(format!("@person{}", key.user.0[0])),
        "the click reached the menu, not the full-screen view under it"
    );
}

/// The menu's Profile card, opened over a full-screen person tile (a share's menu has no Profile), is above the
/// full-screen view: its Message button takes the click.
#[gpui::test]
fn the_profile_card_opens_over_a_full_screen_share(cx: &mut TestAppContext) {
    let with_community = |screens: &[u8]| in_midgard(sharing(3, screens));
    let cx = host(cx, with_community(&[]));
    let key = voice::TileKey {
        user: UserId([1; 16]),
        device: DeviceId([101; 16]),
        screen: false,
    };
    cx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
    cx.run_until_parked();
    let middle = cx.update(|window, _| {
        let s = window.viewport_size();
        gpui::point(s.width / 2.0, s.height / 2.0)
    });
    right_click(cx, middle);
    let profile = cx
        .debug_bounds("menu-item-profile")
        .expect("Profile")
        .center();
    cx.simulate_click(profile, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("voice-profile-card").is_some(), "the card");
    // GPUI prepaints deferred layers in priority order, so the topmost hitbox follows it: a click on the card's Message
    // button reaches the card only when the card is above the full-screen view, and then closes it.
    let message = cx
        .debug_bounds("profile-action-message")
        .expect("the card's Message button")
        .center();
    cx.simulate_click(message, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("voice-profile-card").is_none(),
        "the click reached the card's button, not the full-screen view over it"
    );
}

/// The layers' order: GPUI paints by `deferred` priority alone (clicks still reach a layer drawn under another), so the
/// person menu and the profile card must be above the full-screen view, and settings (8) above them.
#[test]
fn the_menu_and_the_card_are_layered_over_the_full_screen_view() {
    use voice::menu::layer;
    let [view, menu, card] =
        std::hint::black_box([layer::FULL_SCREEN_VIEW, layer::MENU, layer::PROFILE_CARD]);
    assert!(menu > view && card > view);
    assert!(menu < 8 && card < 8, "settings (8) stay above");
}

/// The sidebar menu's volume, on a real instance: the slider (a press on it, then Home and Right) and Mute for me set
/// bob's volume in this device's voice settings, with no stage open and alice in no call. It is what she hears him
/// at once she joins.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_sidebar_person_menu_sets_their_volume(cx: &mut TestAppContext) {
    // The call's media wakes the window's repaint loop from its own threads.
    cx.executor().allow_parking();
    let w = call_world_with_peer("t12-sidebar-menu");
    // Bob is in the call with his media (the voice list lists him once it is up); alice is in none yet.
    let bob_media = bob_with_media(&w);
    let bob = w.bob.state().borrow().account.user_id.unwrap();
    // The channel's voice list, as the shell reads it for the sidebar.
    w.rt.block_on(w.alice.voice().load_channel(w.voice))
        .expect("the voice list");
    w.rt.block_on(until(&w.alice, "alice lists bob in the call", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.user_id == bob)
    }));
    let channel = w
        .alice
        .state()
        .borrow()
        .channel(w.voice)
        .cloned()
        .expect("the voice channel");
    cx.update(dilla_desktop::install);
    let win = cx.add_window(move |_, _| AfkRowHost(channel));
    let mut vcx = VisualTestContext::from_window(win.into(), cx);
    resync(&mut vcx, &w.alice);
    let row = vcx
        .debug_bounds(selector(format!("voice-person-row-{}", bob.hex())))
        .expect("bob's row");
    right_click(&mut vcx, row.center());
    assert!(menu_is_open(&mut vcx));
    let volume =
        |c: &dilla_client::Client| c.voice_prefs().values().volumes.get(&bob.hex()).copied();
    assert_eq!(volume(&w.alice), None, "100 %: no entry");
    let slider = vcx
        .debug_bounds("voice-person-menu-volume")
        .expect("bob's volume");
    vcx.simulate_click(
        gpui::point(slider.left() + slider.size.width * 0.75, slider.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(
        volume(&w.alice).is_some_and(|v| v > 100 && v < 200),
        "a press three quarters along: louder than 100 %"
    );
    let pressed = volume(&w.alice).expect("the press set a volume");
    press(&mut vcx, "right");
    assert_eq!(
        volume(&w.alice),
        Some(pressed + 1),
        "an arrow moves by 1 %, off the tens"
    );
    press(&mut vcx, "home");
    assert_eq!(volume(&w.alice), Some(0), "Home: 0 %");
    press(&mut vcx, "right");
    assert_eq!(volume(&w.alice), Some(1), "one step up is 1 %");
    click(&mut vcx, "menu-item-mute-for-me");
    assert_eq!(volume(&w.alice), Some(0), "muted for alice");
    click(&mut vcx, "menu-item-mute-for-me");
    assert_eq!(volume(&w.alice), Some(1), "back to what it was");
    press(&mut vcx, "escape");

    vcx.update(|window, cx| voice::join(w.voice, voice::wid(window), cx));
    vcx.run_until_parked();
    let s = w.rt.block_on(until(&w.alice, "both are in the call", |s| {
        let there = s.voice.participants(w.voice);
        s.voice.call.phase == CallPhase::In && there.iter().any(|p| p.user_id == bob)
    }));
    assert_eq!(volume(&w.alice), Some(1), "still there in the call");
    let there = s.voice.participants(w.voice).iter();
    let device = there.clone().find(|p| p.user_id == bob).unwrap().device_id;
    let gains = voice::session::gains(&w.alice.voice_prefs().values(), &s);
    assert_eq!(gains[&(device.hex(), false)], 0.01);
    bob_media.quit();
}

/// Review focus 3: at the narrowest sidebar (192px) a 120-character title and a time line at 3599s ellipsize, so neither
/// runs under the play/pause button; the music section is 58px and the panel with it 153px (F3: reduced motion on).
#[gpui::test]
fn the_compact_row_stays_clear_of_its_controls_at_the_narrowest_sidebar(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::bot_admin::now_playing::{
        NowPlaying, NowPlayingLabels, NowPlayingVariant, PlayerTrack,
    };
    struct Narrow;
    impl Render for Narrow {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let labels = NowPlayingLabels {
                playing: "Now playing".into(),
                paused: "Paused".into(),
                stopped: "Stopped".into(),
                idle: "Nothing playing".into(),
                play: "Play".into(),
                pause: "Pause".into(),
                skip: "Skip".into(),
                stop: "Stop".into(),
                queue: "Up next".into(),
                up_next: "Up next".into(),
            };
            div().w(gpui::px(192.0)).children(voice::dock(
                move |_, _, _| {
                    Some(
                        div()
                            .debug_selector(|| "dock-music".to_owned())
                            .child(
                                NowPlaying::new("np", NowPlayingVariant::Compact, labels)
                                    .track(Some(PlayerTrack {
                                        title: "x".repeat(120).into(),
                                        duration_s: 3600.0,
                                    }))
                                    .position(3599.0)
                                    .playing(false)
                                    .bot("Bot"),
                            )
                            .into_any_element(),
                    )
                },
                window,
                cx,
            ))
        }
    }
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| Narrow);
    vcx.update(|window, cx| {
        voice::sync(voice::wid(window), state(3), None, cx);
        window.refresh();
    });
    vcx.run_until_parked();
    let toggle = vcx.debug_bounds("now-playing-toggle").expect("the toggle");
    for id in ["now-playing-title", "now-playing-time"] {
        let line = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        assert!(
            line.right() <= toggle.left(),
            "{id} ({line:?}) clear of {toggle:?}"
        );
    }
    let music = vcx.debug_bounds("dock-music").expect("the section");
    assert_eq!(f32::from(music.size.height), 58.0);
    let dock = vcx.debug_bounds("voice-dock").expect("the panel");
    assert_eq!(f32::from(dock.size.height), 153.0);
}

// ---- the overlay's controller and window (voice overlay Task 3) ------------------------------------------------------

/// The overlay's controller over the test platform: the overlay window opens as a plain PopUp window
/// (`TestOverlayWindow`), so it runs headless. Focus is the test platform's own (`activate_window`,
/// `deactivate_window`); no window is active until a test activates one.
mod overlay_window {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use dilla_client::prefs::{OverlayPrefs, Prefs};
    use dilla_client::state::{AppState, DeviceId, UserId};
    use dilla_desktop::screens::overlay::OverlaySupport;
    use dilla_desktop::screens::overlay::controller::{
        NO_LAYER_SHELL, OverlayController, TestOverlayWindow, follow_activation,
    };
    use dilla_desktop::screens::voice;
    use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    /// A device data root of its own, with the overlay switched on (`on`), and the overlay window opened as `how`.
    fn device(cx: &mut TestAppContext, how: TestOverlayWindow, on: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dilla-overlay-controller-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        cx.update(|cx| {
            dilla_desktop::install(cx);
            voice::keys::use_device(Prefs::app(&dir), cx);
            OverlayPrefs::set_on(&voice::keys::device(cx).unwrap(), on).unwrap();
            cx.set_global(how);
        });
        dir
    }

    /// The workspace's stand-in: a window whose call is `s`, telling the controller of its focus as the app's windows do.
    fn host(cx: &mut TestAppContext, s: Arc<AppState>) -> &mut VisualTestContext {
        let (_, vcx) = cx.add_window_view(|window, cx| {
            follow_activation(window, cx);
            super::Host
        });
        vcx.update(|window, cx| voice::sync(voice::wid(window), s, None, cx));
        vcx.run_until_parked();
        vcx
    }

    fn handle_of(vcx: &mut VisualTestContext) -> AnyWindowHandle {
        vcx.update(|window, _| window.window_handle())
    }

    /// The manager window (the instances list): a window of the app with no voice area.
    fn manager(cx: &mut TestAppContext, dir: &Path) -> AnyWindowHandle {
        use dilla_client::keychain::MemoryKeychain;
        let launch =
            dilla_desktop::Launch::live(Some(dir.join("root")), Arc::new(MemoryKeychain::new()));
        let handle = cx.update(|cx| {
            dilla_desktop::windows::open_manager(cx, &launch, false).expect("the manager opens")
        });
        cx.run_until_parked();
        handle.into()
    }

    fn activate(window: AnyWindowHandle, cx: &mut TestAppContext) {
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
    }

    fn overlay_open(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            let Some(handle) = OverlayController::window(cx) else {
                return false;
            };
            assert!(
                cx.windows()
                    .iter()
                    .any(|w| w.window_id() == handle.window_id()),
                "the controller's overlay is an open window"
            );
            true
        })
    }

    fn attempts(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| OverlayController::attempts(cx))
    }

    /// The rows the overlay drew last, each with whether it is fading.
    fn drawn(cx: &mut TestAppContext) -> Vec<(UserId, bool)> {
        cx.update(|cx| {
            let handle = OverlayController::window(cx).expect("the overlay");
            handle
                .read_with(cx, |v, _| {
                    v.drawn()
                        .iter()
                        .map(|r| (r.user, r.fading.is_some()))
                        .collect()
                })
                .unwrap()
        })
    }

    /// The bounds of the overlay's first row, as its window last drew it.
    fn row_bounds(cx: &mut TestAppContext) -> Option<gpui::Bounds<gpui::Pixels>> {
        let handle = cx
            .update(|cx| OverlayController::window(cx))
            .expect("the overlay");
        let mut ocx = VisualTestContext::from_window(handle.into(), cx);
        ocx.run_until_parked();
        ocx.debug_bounds("overlay-row")
    }

    /// `s` with nobody heard speaking.
    fn silent(s: &Arc<AppState>) -> Arc<AppState> {
        let mut s = (**s).clone();
        s.voice.speaking.clear();
        Arc::new(s)
    }

    #[gpui::test]
    fn overlay_opens_when_unfocused_in_call_and_closes_on_focus(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        let main = handle_of(host(cx, super::state(3)));
        assert!(
            overlay_open(cx),
            "in a call, nothing focused: the overlay shows"
        );
        assert_eq!(cx.windows().len(), 2);
        activate(main, cx);
        assert!(!overlay_open(cx), "the app has the focus: it is gone");
        assert_eq!(cx.windows().len(), 1);
        VisualTestContext::from_window(main, cx).deactivate_window();
        assert!(overlay_open(cx), "unfocused again: it shows");
        activate(main, cx);
        assert!(!overlay_open(cx));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Important 1 (review): a window of the app without a voice area (here the manager) hides the overlay too.
    #[gpui::test]
    fn focusing_the_manager_hides_the_overlay(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        host(cx, super::state(3));
        assert!(overlay_open(cx), "the workspace's call, nothing focused");
        let manager = manager(cx, &dir);
        activate(manager, cx);
        assert!(
            !overlay_open(cx),
            "the manager is in front: no overlay over it"
        );
        VisualTestContext::from_window(manager, cx).deactivate_window();
        assert!(
            overlay_open(cx),
            "no window of the app in front: it shows again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Focus moving between windows of the app never opens the overlay, not even for the moment no window is in front.
    #[gpui::test]
    fn moving_focus_between_dilla_windows_never_flashes_the_overlay(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, false);
        let main = handle_of(host(cx, super::state(3)));
        let manager = manager(cx, &dir);
        // The moment between a deactivation and the next activation: the controller is told while no window of the
        // app is in front (none is active yet here), and one comes to the front in a later update, before the next
        // tick. The open waits for that tick, and then sees the window in front. (The test platform's own deactivation
        // always runs the executor, so the moment is made this way.)
        cx.update(|cx| {
            OverlayPrefs::set_on(&voice::keys::device(cx).unwrap(), true).unwrap();
            OverlayController::sync(cx);
        });
        cx.update(|cx| {
            main.update(cx, |_, window, _| window.activate_window())
                .unwrap()
        });
        cx.run_until_parked();
        assert_eq!(attempts(cx), 0, "no open for the moment in between");
        assert!(!overlay_open(cx));
        // From one window of the app to the other and back: nothing opens.
        activate(manager, cx);
        activate(main, cx);
        assert_eq!(attempts(cx), 0);
        assert!(!overlay_open(cx));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn turning_the_setting_off_closes_the_overlay_at_once(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        host(cx, super::state(3));
        assert!(overlay_open(cx));
        // What Settings › Voice's switch does: the device's prefs, then the controller.
        cx.update(|cx| {
            OverlayPrefs::set_on(&voice::keys::device(cx).unwrap(), false).unwrap();
            OverlayController::sync(cx);
        });
        assert!(!overlay_open(cx), "closed in the same update");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn leaving_the_call_clears_the_overlay_at_once(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        let s = super::state(3);
        let vcx = host(cx, s.clone());
        assert_eq!(
            drawn(vcx),
            vec![(UserId([2; 16]), false)],
            "person 2 speaks"
        );
        // Person 2 stops: the overlay draws again at once, and the row starts to fade.
        super::put(vcx, silent(&s));
        assert_eq!(drawn(vcx), vec![(UserId([2; 16]), true)], "the row fades");
        // The call ends while it fades: no overlay window, at once.
        vcx.update(|window, cx| voice::sync(voice::wid(window), super::ended(&s), None, cx));
        assert!(!overlay_open(vcx));
        assert_eq!(vcx.update(|_, cx| cx.windows().len()), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nobody speaking draws nothing: no row, no box (this replaces Task 2's empty golden).
    #[gpui::test]
    fn nobody_speaking_draws_no_row(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        host(cx, silent(&super::state(3)));
        assert!(
            overlay_open(cx),
            "in a call, unfocused: the overlay window is up"
        );
        assert!(drawn(cx).is_empty());
        assert_eq!(row_bounds(cx), None, "no row element is drawn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A person speaking from two devices is one row, as in the voice list.
    #[gpui::test]
    fn overlay_shows_two_devices_of_one_person_as_one_row(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::PopUp, true);
        let mut s = (*super::state(3)).clone();
        let channel = super::VOICE;
        let mut people = s.voice.participants(channel).to_vec();
        let mut second = people[2].clone();
        second.device_id = DeviceId([150; 16]);
        people.push(second);
        s.voice.place(channel, Some(channel.0), people);
        s.voice.speaking.insert(DeviceId([150; 16]));
        host(cx, Arc::new(s));
        assert_eq!(drawn(cx), vec![(UserId([2; 16]), false)]);
        assert!(row_bounds(cx).is_some(), "the row is drawn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn overlay_no_layer_shell_marks_unavailable_once(cx: &mut TestAppContext) {
        let dir = device(cx, TestOverlayWindow::NoLayerShell, true);
        let main = handle_of(host(cx, super::state(3)));
        assert!(!overlay_open(cx));
        assert_eq!(
            cx.update(|cx| OverlaySupport::of(cx)),
            OverlaySupport::Unavailable(NO_LAYER_SHELL)
        );
        assert_eq!(attempts(cx), 1);
        activate(main, cx);
        VisualTestContext::from_window(main, cx).deactivate_window();
        cx.update(OverlayController::sync);
        cx.run_until_parked();
        assert_eq!(attempts(cx), 1, "never asked again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The overlay never keeps the app open: closing the last window of the app with the overlay up takes the same path
    /// as without it (here the manager's: the app quits), and no window is left.
    #[gpui::test]
    fn closing_the_last_window_with_the_overlay_open_quits_as_before(cx: &mut TestAppContext) {
        use dilla_desktop::native::NativeShell;

        let dir = device(cx, TestOverlayWindow::PopUp, true);
        let main = manager(cx, &dir);
        // The window holds a call and has no focus: the overlay shows.
        cx.update(|cx| voice::sync(main.window_id(), super::state(3), None, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "the window and the overlay");
        assert!(overlay_open(cx));
        main.update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "no window is left");
        assert!(cx.update(|cx| NativeShell::is_quitting(cx)), "the app quit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Final review I1: closing the last window of an instance while it is not focused (the overlay is up: the taskbar's
    /// "Close window") falls back as it does without the overlay. The client goes on in the background, the manager
    /// takes the window's place and the app does not quit. The overlay closes after that fallback, never as the app's
    /// last window: GPUI quits the app on Linux and Windows the moment its last window closes, from inside that close,
    /// before the manager could open (`OverlayController::emptied` counts such a close; the test platform's quit does
    /// nothing). Against a real dillad.
    #[gpui::test]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    fn closing_the_last_window_with_the_overlay_up_falls_back_like_without_it(
        cx: &mut TestAppContext,
    ) {
        use std::rc::Rc;
        use std::time::{Duration, Instant};

        use dilla_desktop::native::NativeShell;
        use dilla_desktop::screens::instances::ManagerView;
        use dilla_desktop::{AppView, Launch, windows};

        let tag = "t-overlay-close";
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let media = super::media_slot();
        let (_host, alice, voice_channel) = rt.block_on(async {
            let host =
                tokio::task::spawn_blocking(move || super::call_world::start_host_reachable(tag))
                    .await
                    .unwrap();
            let invite = host.invites.last().unwrap().clone();
            let alice = super::call_world::sign_up(&host, &invite, "alice", tag).await;
            tokio::task::spawn_blocking(move || {
                let (_, v) = super::call_world::voice_community(&host, &alice, &[]);
                super::call_world::clear_session(&alice);
                (host, alice, super::ChannelId(v))
            })
            .await
            .unwrap()
        });
        let root = alice
            .cfg
            .data_dir
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .to_path_buf();
        // The overlay is on in this device's prefs (the instance window reads them from the data root).
        OverlayPrefs::set_on(&Prefs::app(&root), true).unwrap();
        let launch = Launch::live(Some(root), alice.kc.clone());
        cx.update(|cx| {
            dilla_desktop::install(cx);
            cx.set_global(TestOverlayWindow::PopUp);
        });
        cx.executor().allow_parking();
        cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
            .expect("the instance window opens");
        let id = alice.cfg.id;
        let deadline = Instant::now() + super::CALL_WAIT;
        let (client, window) = loop {
            cx.run_until_parked();
            let shell = cx
                .windows()
                .iter()
                .filter_map(|w| w.downcast::<AppView>())
                .find(|w| {
                    w.read_with(cx, |v, _| v.screen_name() == "shell")
                        .unwrap_or(false)
                });
            if let (Some(w), Some(c)) = (shell, cx.update(|cx| windows::running_client(cx, id))) {
                break (c, AnyWindowHandle::from(w));
            }
            assert!(Instant::now() < deadline, "the shell showed");
            std::thread::sleep(Duration::from_millis(50));
        };
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1, "the instance's window only");
        super::pump(cx, &rt, &client, "the voice channel is listed", |s| {
            s.channel(voice_channel).is_some()
        });
        cx.update(|cx| voice::join(voice_channel, window.window_id(), cx));
        super::pump(cx, &rt, &client, "alice is in the call", |s| {
            s.voice.call.phase == super::CallPhase::In
        });

        // The window has no focus: the overlay shows over the call.
        VisualTestContext::from_window(window, cx).deactivate_window();
        cx.update(OverlayController::sync);
        cx.run_until_parked();
        assert!(overlay_open(cx), "the overlay is up");
        assert_eq!(cx.windows().len(), 2, "the window and the overlay");

        // Closed while unfocused.
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| OverlayController::emptied(cx)),
            0,
            "the overlay never closed as the app's last window (GPUI would have quit the app there)"
        );
        let again = cx
            .update(|cx| windows::running_client(cx, id))
            .expect("the client survives its window");
        assert!(Rc::ptr_eq(&client, &again));
        assert!(!overlay_open(cx), "the overlay went with the call");
        assert_eq!(
            cx.windows().len(),
            1,
            "the manager takes the window's place"
        );
        assert!(
            cx.windows()[0].downcast::<ManagerView>().is_some(),
            "the window left is the manager"
        );
        assert!(
            !cx.update(|cx| NativeShell::is_quitting(cx)),
            "the app did not quit"
        );
        drop((client, again));
        cx.update(windows::release_all);
        drop(media);
    }
}

// ---- Share quality badge Task 2: the badge on a screen share's tile ------------------------------------------------

fn screen_stream(i: u8) -> dilla_media::StreamKey {
    dilla_media::StreamKey {
        device: DeviceId([100 + i; 16]).hex(),
        kind: dilla_media::ShareKind::Screen,
    }
}

fn quality(height: u16, fps: u8) -> voice::frames::ShareQuality {
    voice::frames::ShareQuality { height, fps }
}

/// Whether the tile `id` (`voice-tile-{device}-screen`, `dm-tile-{device}-screen`) draws its badge.
fn badge_drawn(cx: &mut VisualTestContext, id: String) -> bool {
    cx.debug_bounds(selector(format!("{id}-badge"))).is_some()
}

fn person_name(cx: &mut VisualTestContext, i: u8) -> String {
    area(cx, |ui| {
        voice::name_of(&ui.state, Some(&channel()), UserId([i; 16]))
    })
}

fn names(cx: &mut VisualTestContext) -> Vec<String> {
    a11y_nodes(cx).into_iter().map(|(n, _, _)| n).collect()
}

/// Share quality badge Task 2: a remote share's tile shows the sharer's setting, and its accessible name says it
/// ("{name}'s screen, 1080p 60 frames per second"); the badge itself is no node and no Tab stop.
#[gpui::test]
fn the_badge_is_in_the_tiles_accessible_name(cx: &mut TestAppContext) {
    let cx = host(cx, sharing(2, &[1]));
    let tile = format!("voice-tile-{}-screen", DeviceId([101; 16]).hex());
    area(cx, |ui| {
        ui.set_test_videos(
            [(screen_stream(1), sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
        ui.set_test_share_setting(&screen_stream(1), Some(quality(1080, 60)));
    });
    redraw(cx);
    assert!(badge_drawn(cx, tile), "the share's tile draws its badge");
    let name = person_name(cx, 1);
    let names = names(cx);
    let want = format!("{name}’s screen, 1080p 60 frames per second");
    assert!(names.contains(&want), "{want:?} in {names:?}");
    assert!(
        !names.iter().any(|n| n == "1080p60"),
        "the badge is not a node of its own"
    );
}

/// A camera's tile has no badge, and its name says no quality.
#[gpui::test]
fn a_camera_tile_has_no_badge(cx: &mut TestAppContext) {
    let cx = host(cx, sharing(3, &[]));
    let bob = DeviceId([102; 16]).hex();
    let camera = dilla_media::StreamKey {
        device: bob.clone(),
        kind: dilla_media::ShareKind::Camera,
    };
    area(cx, |ui| {
        ui.set_test_videos(
            [(camera.clone(), sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
        ui.set_test_share_setting(&camera, Some(quality(1080, 60)));
    });
    redraw(cx);
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-{bob}-media")))
            .is_some(),
        "the camera shows"
    );
    assert!(!badge_drawn(cx, format!("voice-tile-{bob}")), "no badge");
    let names = names(cx);
    assert!(
        !names.iter().any(|n| n.contains("frames per second")),
        "{names:?}"
    );
}

/// The sharer's own share tile reads the chosen setting only (the height actually sent), never a live value.
#[gpui::test]
fn the_own_preview_shows_only_the_setting(cx: &mut TestAppContext) {
    let cx = host(cx, sharing_state());
    let own = DeviceId([100; 16]).hex();
    area(cx, |ui| {
        ui.set_test_own_setting(dilla_media::ShareOptions {
            fps: 60,
            ..dilla_media::ShareOptions::default()
        });
        ui.set_test_local_videos(
            [(
                dilla_media::ShareKind::Screen,
                dilla_media::RemoteFrame {
                    stream_height: 1080,
                    ..sent_frame(64, 36, 1)
                },
            )]
            .into_iter()
            .collect(),
        );
    });
    redraw(cx);
    assert!(badge_drawn(cx, format!("voice-tile-{own}-screen")));
    let badge = cx.update(|window, cx| {
        voice::share_badge(
            voice::wid(window),
            &own_stream(dilla_media::ShareKind::Screen),
            cx,
        )
    });
    assert_eq!(
        badge,
        Some(voice::frames::ShareBadge {
            setting: Some(quality(1080, 60)),
            live: None,
            lower: false,
        })
    );
    let names = names(cx);
    assert!(
        names
            .iter()
            .any(|n| n == "Your screen, 1080p 60 frames per second"),
        "{names:?}"
    );
}

/// Two people share at once: each tile says its own sharer's quality.
#[gpui::test]
fn two_sharers_show_their_own_values(cx: &mut TestAppContext) {
    let cx = host(cx, sharing(3, &[1, 2]));
    area(cx, |ui| {
        ui.set_test_videos(
            [
                (screen_stream(1), sent_frame(8, 2, 1)),
                (screen_stream(2), sent_frame(8, 2, 1)),
            ]
            .into_iter()
            .collect(),
        );
        ui.set_test_share_setting(&screen_stream(1), Some(quality(1080, 60)));
        ui.set_test_share_setting(&screen_stream(2), Some(quality(720, 30)));
    });
    redraw(cx);
    let (one, two) = (person_name(cx, 1), person_name(cx, 2));
    let names = names(cx);
    for want in [
        format!("{one}’s screen, 1080p 60 frames per second"),
        format!("{two}’s screen, 720p 30 frames per second"),
    ] {
        assert!(names.contains(&want), "{want:?} in {names:?}");
    }
}

/// The DM call box's share card shows the badge over its picture, and says it in its name.
#[gpui::test]
fn a_dm_share_card_shows_its_badge(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    cx.update(|window, cx| voice::sync(voice::wid(window), dm_state(), None, cx));
    area(cx, |ui| {
        ui.set_test_videos(
            [(screen_stream(1), sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
        ui.set_test_share_setting(&screen_stream(1), Some(quality(1440, 60)));
    });
    redraw(cx);
    redraw(cx);
    assert!(badge_drawn(
        cx,
        format!("dm-tile-{}-screen", DeviceId([101; 16]).hex())
    ));
    let names = names(cx);
    assert!(
        names
            .iter()
            .any(|n| n.ends_with("’s screen, 1440p 60 frames per second")),
        "{names:?}"
    );
}

// ---- Share quality badge Task 3: who is watching a share ------------------------------------------------------------

/// Person 1 shares a screen; the people `watchers` (by their number) watch it, each from their own device.
fn watched_by(n: u8, watchers: &[u8]) -> Arc<AppState> {
    let mut s = (*sharing(n, &[1])).clone();
    for i in watchers {
        s.voice.watching.insert(
            DeviceId([100 + i; 16]),
            dilla_client::state::voice::WatchedSet {
                user: UserId([*i; 16]),
                streams: [DeviceId([101; 16])].into_iter().collect(),
                seq: 1,
            },
        );
    }
    Arc::new(s)
}

fn share_tile() -> String {
    format!("voice-tile-{}-screen", DeviceId([101; 16]).hex())
}

/// A share's tile shows an eye and how many people watch it (the sharer never counts), and its accessible name says it
/// ("{name}'s screen, 3 watching"); nobody watching shows nothing.
#[gpui::test]
fn the_watch_count_says_how_many_watch(cx: &mut TestAppContext) {
    let cx = host(cx, watched_by(5, &[1, 2, 3, 4]));
    let pill = format!("{}-watching", share_tile());
    redraw(cx);
    assert!(
        cx.debug_bounds(selector(pill.clone())).is_some(),
        "the count shows"
    );
    let name = person_name(cx, 1);
    let spoken = names(cx);
    let want = format!("{name}’s screen, 3 watching");
    assert!(spoken.contains(&want), "{want:?} in {spoken:?}");
    // Nobody but the sharer: no count, and the name says none, once the count held 2 s (it changes at most once in 2 s).
    cx.update(|window, cx| voice::sync(voice::wid(window), watched_by(5, &[1]), None, cx));
    redraw(cx);
    assert!(
        cx.debug_bounds(selector(pill.clone())).is_some(),
        "held inside 2 s"
    );
    cx.executor().advance_clock(voice::watching::STEADY);
    cx.run_until_parked();
    redraw(cx);
    assert!(cx.debug_bounds(selector(pill)).is_none(), "hidden at 0");
    let spoken = names(cx);
    assert!(!spoken.iter().any(|n| n.contains("watching")), "{spoken:?}");
}

/// The count is one Tab stop: its keyboard focus lists the watchers, eight of them, then "+N more"; Escape closes it.
#[gpui::test]
fn the_watchers_list_shows_eight_then_more(cx: &mut TestAppContext) {
    let cx = host(cx, watched_by(12, &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11]));
    redraw(cx);
    let row = |i: usize| selector(format!("{}-watchers-row-{i}", share_tile()));
    let more = selector(format!("{}-watchers-more", share_tile()));
    assert!(cx.debug_bounds(row(0)).is_none(), "closed");
    let focus = area(cx, |ui| {
        ui.watch_focus(DeviceId([101; 16]))
            .expect("the count's focus")
    });
    cx.simulate_keystrokes("shift");
    cx.update(|window, cx| focus.focus(window, cx));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(dilla_desktop_ui::components::tooltip::SHOW_DELAY);
    cx.run_until_parked();
    redraw(cx);
    for i in 0..8 {
        assert!(cx.debug_bounds(row(i)).is_some(), "row {i}");
    }
    assert!(cx.debug_bounds(row(8)).is_none(), "eight rows at most");
    assert!(cx.debug_bounds(more).is_some(), "+2 more");
    press(cx, "escape");
    redraw(cx);
    assert!(cx.debug_bounds(row(0)).is_none(), "Escape closes it");
}

/// Fix round 1 (critical): the sharer's own share tile shows who watches it ("Your screen, 1 watching"), with its count
/// and its Tab stop: everyone watching counts, the sharer never on their own share.
#[gpui::test]
fn the_sharer_s_own_tile_shows_who_watches(cx: &mut TestAppContext) {
    let mut s = (*sharing_state()).clone();
    s.voice.watching.insert(
        DeviceId([101; 16]),
        dilla_client::state::voice::WatchedSet {
            user: UserId([1; 16]),
            streams: [DeviceId([100; 16])].into_iter().collect(),
            seq: 1,
        },
    );
    let cx = host(cx, Arc::new(s));
    redraw(cx);
    let own = DeviceId([100; 16]).hex();
    assert!(
        cx.debug_bounds(selector(format!("voice-tile-{own}-screen-watching")))
            .is_some(),
        "the own tile's count"
    );
    let spoken = names(cx);
    assert!(
        spoken.iter().any(|n| n == "Your screen, 1 watching"),
        "{spoken:?}"
    );
    assert!(
        area(cx, |ui| ui.watch_focus(DeviceId([100; 16]))).is_some(),
        "its Tab stop"
    );
}

/// Fix round 1: a DM call's share card shows its watch count over its picture, and its name says it.
#[gpui::test]
fn a_dm_share_card_shows_who_watches(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let (_, cx) = cx.add_window_view(|_, _| DmHost);
    let mut s = (*dm_state()).clone();
    // Bob shares; a second device of this person's watches it: the count shows on Bob's card.
    s.voice
        .call
        .roster
        .push((UserId([2; 16]), DeviceId([102; 16]), 2));
    s.voice.watching.insert(
        DeviceId([102; 16]),
        dilla_client::state::voice::WatchedSet {
            user: UserId([2; 16]),
            streams: [DeviceId([101; 16])].into_iter().collect(),
            seq: 1,
        },
    );
    cx.update(|window, cx| voice::sync(voice::wid(window), Arc::new(s), None, cx));
    area(cx, |ui| {
        ui.set_test_videos(
            [(screen_stream(1), sent_frame(8, 2, 1))]
                .into_iter()
                .collect(),
        );
    });
    redraw(cx);
    redraw(cx);
    let card = format!("dm-tile-{}-screen", DeviceId([101; 16]).hex());
    assert!(
        cx.debug_bounds(selector(format!("{card}-watching")))
            .is_some(),
        "the card's count"
    );
    let spoken = names(cx);
    assert!(
        spoken.iter().any(|n| n.ends_with("’s screen, 1 watching")),
        "{spoken:?}"
    );
}

/// Fix round 2 (Jonas: everyone watching counts, you included): Bob shares, Mira watches, and so do you (your window
/// told the call it watches Bob's share): your view of Bob's tile reads "2 watching", and its list names you too.
#[gpui::test]
fn you_count_when_you_watch(cx: &mut TestAppContext) {
    let cx = host(cx, watched_by(5, &[2]));
    cx.update(|window, cx| {
        voice::watching::set_told_for_tests(
            voice::wid(window),
            [DeviceId([101; 16])].into_iter().collect(),
            cx,
        )
    });
    // The count changes at most once every 2 s: shown after the hold.
    redraw(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(2100));
    cx.run_until_parked();
    redraw(cx);
    let name = person_name(cx, 1);
    let spoken = names(cx);
    let want = format!("{name}’s screen, 2 watching");
    assert!(spoken.contains(&want), "{want:?} in {spoken:?}");
    let row = |i: usize| selector(format!("{}-watchers-row-{i}", share_tile()));
    let focus = area(cx, |ui| {
        ui.watch_focus(DeviceId([101; 16]))
            .expect("the count's focus")
    });
    cx.simulate_keystrokes("shift");
    cx.update(|window, cx| focus.focus(window, cx));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(dilla_desktop_ui::components::tooltip::SHOW_DELAY);
    cx.run_until_parked();
    redraw(cx);
    assert!(cx.debug_bounds(row(1)).is_some(), "you and Mira");
    assert!(cx.debug_bounds(row(2)).is_none());
}

/// The names of the mute and deafen controls drawn in the window, in the tree's order.
fn switch_names(cx: &mut VisualTestContext) -> Vec<String> {
    const NAMES: [&str; 6] = [
        "Mute",
        "Unmute",
        "Deafen",
        "Undeafen",
        "Muted by a moderator",
        "Deafened by a moderator",
    ];
    a11y_nodes(cx)
        .into_iter()
        .map(|(name, ..)| name)
        .filter(|name| NAMES.contains(&name.as_str()))
        .collect()
}

/// The window's voice area follows an ask the test makes, as a client's.
fn asking(
    cx: &mut VisualTestContext,
) -> tokio::sync::watch::Sender<dilla_client::features::voice::MicAsk> {
    let (asks, asked) = tokio::sync::watch::channel(Default::default());
    cx.update(|window, cx| voice::follow_ask(voice::wid(window), asked, cx));
    asks
}

/// The call bar draws a mute or a deafen from the press on, with the published state still open: nobody sees an open
/// microphone after pressing mute, or presses again and opens it. It draws open only once the state is open too.
#[gpui::test]
fn the_call_bar_draws_closed_as_soon_as_it_is_asked(cx: &mut TestAppContext) {
    use dilla_client::features::voice::MicAsk;
    let vcx = host(cx, state(3));
    let asks = asking(vcx);
    assert_eq!(switch_names(vcx), ["Mute", "Deafen"], "open");
    asks.send_replace(MicAsk {
        muted: true,
        ..MicAsk::default()
    });
    assert_eq!(switch_names(vcx), ["Unmute", "Deafen"], "a mute is asked");
    asks.send_replace(MicAsk {
        deafened: true,
        ..MicAsk::default()
    });
    assert_eq!(
        switch_names(vcx),
        ["Unmute", "Undeafen"],
        "a deafen is asked"
    );
    // The other way round: the state is closed, and the ask is open again.
    let mut closed = (*state(3)).clone();
    closed.voice.self_mute = true;
    vcx.update(|window, cx| voice::sync(voice::wid(window), Arc::new(closed), None, cx));
    asks.send_replace(MicAsk::default());
    assert_eq!(
        switch_names(vcx),
        ["Unmute", "Deafen"],
        "an unmute waits for the state"
    );
}

/// A moderator's mute and deafen keep their own words and look, whatever is asked meanwhile.
#[gpui::test]
fn an_ask_leaves_a_moderators_mute_its_own_look(cx: &mut TestAppContext) {
    use dilla_client::features::voice::MicAsk;
    let mut s = (*state(3)).clone();
    s.voice.call.community = Some(COMMUNITY);
    s.voice
        .moderation
        .insert(COMMUNITY, [(UserId([0; 16]), 2)].into());
    let vcx = host(cx, Arc::new(s));
    let asks = asking(vcx);
    let moderated = ["Muted by a moderator", "Deafened by a moderator"];
    let before = switch_names(vcx);
    assert!(moderated.iter().all(|m| before.iter().any(|n| n == m)));
    asks.send_replace(MicAsk {
        muted: true,
        deafened: true,
        ptt_held: false,
    });
    assert_eq!(switch_names(vcx), before);
}

/// The DM call box: its two buttons are pressed and the own tile carries both marks, by the ask alone.
#[gpui::test]
fn the_dm_call_box_draws_closed_as_soon_as_it_is_asked(cx: &mut TestAppContext) {
    use dilla_client::features::voice::MicAsk;
    use gpui::accesskit::Toggled;
    cx.update(dilla_desktop::install);
    let (_, vcx) = cx.add_window_view(|_, _| DmHost);
    vcx.update(|window, cx| voice::sync(voice::wid(window), dm_state(), None, cx));
    let asks = asking(vcx);
    assert_eq!(toggled_of(vcx, "mute"), Some(Toggled::False));
    assert_eq!(toggled_of(vcx, "deafen"), Some(Toggled::False));
    asks.send_replace(MicAsk {
        deafened: true,
        ..MicAsk::default()
    });
    assert_eq!(toggled_of(vcx, "mute"), Some(Toggled::True));
    assert_eq!(toggled_of(vcx, "deafen"), Some(Toggled::True));
    let names: Vec<String> = a11y_nodes(vcx).into_iter().map(|(n, ..)| n).collect();
    for mark in ["muted", "deafened"] {
        assert!(names.iter().any(|n| n == mark), "{mark}: {names:?}");
    }
}

/// Your own tile's menu names what its press does: "Unmute" once a mute or a deafen is asked (that press opens the
/// microphone), as the call bar behind it.
#[gpui::test]
fn the_own_menu_names_the_press_as_soon_as_it_is_asked(cx: &mut TestAppContext) {
    use dilla_client::features::voice::MicAsk;
    let vcx = host(cx, state(3));
    let asks = asking(vcx);
    let focus = stage_focus(vcx);
    vcx.update(|window, cx| focus.focus(window, cx));
    vcx.run_until_parked();
    press(vcx, "right");
    press(vcx, "shift-f10");
    assert!(vcx.debug_bounds("menu-item-mute").is_some(), "the own menu");
    let count = |vcx: &mut VisualTestContext, word: &str| {
        a11y_nodes(vcx)
            .iter()
            .filter(|(name, ..)| name == word || name.starts_with(&format!("{word} ")))
            .count()
    };
    assert_eq!((count(vcx, "Mute"), count(vcx, "Unmute")), (2, 0));
    asks.send_replace(MicAsk {
        deafened: true,
        ..MicAsk::default()
    });
    assert_eq!((count(vcx, "Mute"), count(vcx, "Unmute")), (0, 2));
    assert_eq!((count(vcx, "Deafen"), count(vcx, "Undeafen")), (0, 2));
}

// ---- Members beside the stage: docs/design/voice-room-handoff/return-2026-12-25, one picture a board or state ----

/// `voice/stage-members` with `edit`, the simulations `sims`, and what `then` does with the window: [`beside_stage`].
struct BesideStage {
    golden: &'static str,
    /// The button that opens the pane; empty: it stays closed.
    button: &'static str,
    edit: fn(&mut serde_json::Value),
    sims: &'static [&'static str],
    then: fn(&mut dilla_parity::Driver),
}

/// The picture `golden` of the stage with a pane open (a second press on its button closes it). The picture holds
/// the focus only where `then` ends with a key.
fn beside_stage(shot: BesideStage, focused: bool) {
    let source = parity_fixture("stage-members");
    let fixture = dilla_parity::fixture::Variant::of(&source, shot.edit);
    let prepare = |driver: &mut dilla_parity::Driver| {
        for sim in shot.sims {
            let reply = driver.request(&format!("voice-sim {sim}"));
            assert_eq!(reply, "ok", "voice-sim {sim}: {reply}");
        }
        if !shot.button.is_empty() {
            driver.click(shot.button);
            driver.wait_idle();
        }
        if focused {
            driver.rest();
        }
        (shot.then)(driver);
        driver.wait_idle();
    };
    let shoot = if focused {
        dilla_parity::screen::assert_native_screen_focused(fixture.path(), shot.golden, prepare)
    } else {
        dilla_parity::screen::assert_native_screen(fixture.path(), shot.golden, prepare)
    };
    shoot.unwrap_or_else(|e| panic!("native/{} differs from its golden shot: {e}", shot.golden));
}

fn as_is(_: &mut serde_json::Value) {}
fn no_more(_: &mut dilla_parity::Driver) {}

fn window_of_size(json: &mut serde_json::Value, width: u32, height: u32) {
    json["window"] = serde_json::json!([width, height]);
}

/// The server's one call: these people in the Lounge, each with their marks ("muted", "deafened", "sharing", "moderated").
fn in_lounge(json: &mut serde_json::Value, people: &[(&str, &[&str])]) {
    let rows: Vec<serde_json::Value> = people
        .iter()
        .map(|(person, marks)| {
            let mut row = serde_json::json!({ "person": person });
            for mark in *marks {
                row[*mark] = match *mark {
                    "moderated" => 1.into(),
                    _ => true.into(),
                };
            }
            row
        })
        .collect();
    json["world"]["calls"] =
        serde_json::json!([{ "channel": "midgard/lounge", "participants": rows }]);
}

fn members_are(json: &mut serde_json::Value, people: &[&str]) {
    let server = &mut json["world"]["servers"][0];
    server["members"] = serde_json::json!(people);
    let with_role = people.contains(&"lin");
    if !with_role {
        server["roles"] = serde_json::json!([]);
    }
}

fn person<'a>(json: &'a mut serde_json::Value, id: &str) -> &'a mut serde_json::Value {
    let people = json["world"]["people"].as_array_mut().expect("people");
    people
        .iter_mut()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("nobody is `{id}`"))
}

const EIGHT: &[(&str, &[&str])] = &[
    ("mira", &[]),
    ("sam", &[]),
    ("bjorn", &["muted"]),
    ("lin", &["deafened"]),
    ("ola", &[]),
    ("eva", &["moderated"]),
    ("kai", &[]),
    ("ada", &[]),
];

fn eight(json: &mut serde_json::Value) {
    person(json, "kai")["presence"] = "online".into();
    in_lounge(json, EIGHT);
}

fn twelve_at_900(json: &mut serde_json::Value) {
    window_of_size(json, 900, 600);
    person(json, "kai")["presence"] = "online".into();
    members_are(
        json,
        &[
            "ada", "mira", "bjorn", "lin", "sam", "ola", "eva", "kai", "nor", "ivo", "tess", "una",
            "glenn",
        ],
    );
    let (own, others) = EIGHT.split_last().expect("eight people");
    let more: [(&str, &[&str]); 4] = [
        ("nor", &[]),
        ("ivo", &["muted"]),
        ("tess", &[]),
        ("una", &[]),
    ];
    in_lounge(json, &[others, &more, &[*own]].concat());
}

const FIVE: &[(&str, &[&str])] = &[
    ("mira", &[]),
    ("sam", &[]),
    ("bjorn", &["muted"]),
    ("lin", &["deafened"]),
    ("ada", &[]),
];

/// The boards' five people in the call, in a window of this size.
fn five_at(json: &mut serde_json::Value, width: u32, height: u32) {
    window_of_size(json, width, height);
    in_lounge(json, FIVE);
}

/// Eight people in the narrowest window.
fn eight_at_900(json: &mut serde_json::Value) {
    window_of_size(json, 900, 600);
    eight(json);
}

const FIVE_THERE: &[&str] = &[
    "link ada 3",
    "media mira",
    "media sam",
    "media bjorn",
    "media lin",
    "speaking mira",
];
/// And Sam shares, which makes the share large.
const SAM_SHARES: &[&str] = &[
    "link ada 3",
    "media mira",
    "media sam",
    "media bjorn",
    "media lin",
    "speaking mira",
    "screen sam test-pattern",
    "quality sam 1080p60",
];
const TWO: &[&str] = &["link ada 3", "media mira", "speaking mira"];
const EIGHT_THERE: &[&str] = &[
    "link ada 3",
    "media mira",
    "media sam",
    "media bjorn",
    "media lin",
    "media ola",
    "media eva",
    "media kai",
    "speaking mira",
];
const TWELVE_THERE: &[&str] = &[
    "link ada 3",
    "media mira",
    "media sam",
    "media bjorn",
    "media lin",
    "media ola",
    "media eva",
    "media kai",
    "media nor",
    "media ivo",
    "media tess",
    "media una",
    "speaking mira",
];

/// These lines in the chat of the Lounge's call: who, what, and "sent", "pending", "failed" or "unsure"; a minute apart
/// when somebody else writes.
fn in_chat(json: &mut serde_json::Value, lines: &[(&str, &str, &str)]) {
    // 11:04 in the pictures.
    let mut ts = 1_794_481_440u64;
    let mut before = lines.first().map_or("", |l| l.0);
    let rows: Vec<serde_json::Value> = lines
        .iter()
        .map(|(person, text, state)| {
            if *person != before {
                ts += 60;
                before = person;
            }
            serde_json::json!({ "person": person, "text": text, "ts": ts, "state": state })
        })
        .collect();
    json["world"]["calls"][0]["chat"] = rows.into();
}

/// The lines of the boards.
const TALK: &[(&str, &str, &str)] = &[
    (
        "mira",
        "anyone have the parity diff from this morning?",
        "sent",
    ),
    ("sam", "https://git.midgard.example/dilla/pulls/310", "sent"),
    ("sam", "frames are under parity/references/linux", "sent"),
    ("ada", "got it, sharing in a sec", "sent"),
];

/// The chat with the boards' lines and people, in a window of this size.
fn talk_at(json: &mut serde_json::Value, width: u32, height: u32) {
    five_at(json, width, height);
    in_chat(json, TALK);
}

/// And Sam's share, which the stage makes large.
fn talk_and_share_at(json: &mut serde_json::Value, width: u32, height: u32) {
    talk_at(json, width, height);
    json["world"]["calls"][0]["participants"][1]["sharing"] = true.into();
}

/// The person menu of `row`, from the keyboard: the press opens their card, Escape closes it and leaves the row focused.
fn menu_of(driver: &mut dilla_parity::Driver, row: &str) {
    driver.click(row);
    driver.wait_idle();
    driver.press("escape");
    driver.press("shift-f10");
}

macro_rules! beside_stage {
    ($button:literal: $($(#[$doc:meta])* $test:ident => $golden:literal, $edit:expr, $sims:expr, $then:expr, $focused:literal;)*) => {$(
        $(#[$doc])*
        #[test]
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            beside_stage(
                BesideStage { golden: $golden, button: $button, edit: $edit, sims: $sims, then: $then },
                $focused,
            );
        }
    )*};
}

beside_stage! {
    "header-members":
    /// Board Main.
    native_stage_members => "stage-members", as_is, TWO, no_more, false;
    /// S-Eight, with the keyboard on Sam's tile.
    native_stage_eight_members => "stage-eight-members", eight, EIGHT_THERE, |driver| {
        driver.click("voice-tile-own");
        driver.wait_idle();
        driver.press("escape");
        driver.press("home");
        driver.press("right");
    }, true;
    /// S-NotJoined.
    native_stage_preview_members => "stage-preview-members", |json| {
        in_lounge(json, &[("mira", &[]), ("bjorn", &["muted"])]);
    }, &[], no_more, false;
    /// N-900-Closed.
    native_stage_900 => "stage-900", eight_at_900, EIGHT_THERE,
        |driver| driver.click("header-members"), false;
    native_stage_900_members => "stage-900-members", eight_at_900, EIGHT_THERE, no_more, false;
    native_stage_900_twelve => "stage-900-twelve", twelve_at_900, TWELVE_THERE, no_more, false;
    native_stage_1024 => "stage-1024", |json| five_at(json, 1024, 640), FIVE_THERE, no_more, false;
    native_stage_1239 => "stage-1239", |json| five_at(json, 1239, 800), FIVE_THERE,
        |driver| driver.click("header-members"), false;
    native_stage_1240 => "stage-1240", |json| five_at(json, 1240, 800), FIVE_THERE, no_more, false;
    // States-Members.
    native_stage_members_loading => "stage-members-loading", |json| {
        json["members_read"] = "loading".into();
        json["world"]["calls"] = serde_json::json!([]);
    }, &[], no_more, false;
    native_stage_members_failed => "stage-members-failed", |json| {
        json["members_read"] = "failed".into();
    }, TWO, no_more, false;
    native_stage_members_alone_in_the_server => "stage-members-alone", |json| {
        members_are(json, &["ada"]);
        in_lounge(json, &[("ada", &[])]);
    }, &["link ada 3"], no_more, false;
    native_stage_members_alone_in_the_call => "stage-members-alone-in-call", |json| {
        json["world"]["calls"][0]["participants"] = serde_json::json!([{ "person": "ada" }]);
    }, &["link ada 3"], no_more, false;
    native_stage_members_nobody_there => "stage-members-nobody", |json| {
        json["world"]["calls"].as_array_mut().expect("calls").remove(0);
    }, &[], no_more, false;
    native_stage_members_private => "stage-members-private", |json| {
        let lounge = &mut json["world"]["servers"][0]["channels"][0];
        lounge["private"] = true.into();
        lounge["allow_people"] = serde_json::json!(["mira", "sam"]);
    }, TWO, no_more, false;
    native_stage_members_long_names => "stage-members-long-names", |json| {
        let mira = person(json, "mira");
        mira["display"] = "Maximiliana-Alexandrina von Hohenstein-Waldburg the Younger".into();
        mira["status"] = "reviewing the winter release, back after the call".into();
        person(json, "lin")["display"] = "Bartholomew-Christopher Featherstonehaugh-Cholmondeley".into();
        json["world"]["servers"][0]["roles"][0]["name"] = "Quartermasters of the northern fleet".into();
        in_lounge(json, &[("mira", &["muted"]), ("ada", &[])]);
    }, &["link ada 3", "media mira"], no_more, false;
    native_stage_members_marks => "stage-members-marks", |json| {
        in_lounge(json, &[
            ("mira", &[]),
            ("sam", &["sharing"]),
            ("bjorn", &["muted"]),
            ("eva", &["moderated"]),
            ("lin", &["deafened"]),
            ("ada", &[]),
        ]);
    }, &[
        "link ada 3", "media mira", "media sam", "media bjorn", "media eva", "media lin",
        "speaking mira", "screen sam test-pattern",
    ], no_more, false;
    // States-Menus.
    native_stage_row_menu_member => "stage-row-menu-member", |json| {
        json["world"]["servers"][0]["owner"] = "sam".into();
        in_lounge(json, &[("mira", &[]), ("bjorn", &[]), ("ada", &[])]);
    }, &["link ada 3", "media mira", "media bjorn"], |driver| menu_of(driver, "member-Björn"), false;
    native_stage_row_menu_moderator => "stage-row-menu-moderator", |json| {
        let server = &mut json["world"]["servers"][0];
        server["owner"] = "sam".into();
        server["roles"][0]["permissions"] =
            serde_json::json!(["mute_members", "move_members", "moderate_members", "kick_members"]);
        server["roles"][0]["members"] = serde_json::json!(["lin", "ada"]);
        in_lounge(json, &[("mira", &[]), ("bjorn", &[]), ("ada", &[])]);
    }, &["link ada 3", "media mira", "media bjorn"], |driver| menu_of(driver, "member-Björn"), false;
    native_stage_row_menu_owner => "stage-row-menu-owner", |json| {
        in_lounge(json, &[("mira", &[]), ("bjorn", &[]), ("ada", &[])]);
    }, &["link ada 3", "media mira", "media bjorn"], |driver| menu_of(driver, "member-Björn"), false;
    native_stage_row_menu_not_in_a_call => "stage-row-menu-away", |json| {
        json["world"]["servers"][0]["owner"] = "sam".into();
    }, TWO, |driver| menu_of(driver, "member-Kai"), false;
    native_stage_row_menu_own => "stage-row-menu-own", as_is, TWO, |driver| menu_of(driver, "member-Ada"), false;
}

// The chat of a call: boards States-Chat, N-1240-Chat, S-Paused.
beside_stage! {
    "header-chat":
    native_stage_chat => "stage-chat", |json| talk_at(json, 1440, 900), FIVE_THERE, no_more, false;
    /// N-1240-Chat.
    native_stage_chat_1240 => "stage-chat-1240", |json| talk_at(json, 1240, 800), FIVE_THERE, no_more, false;
    /// 224 px, the narrowest.
    native_stage_chat_900 => "stage-chat-900", |json| talk_at(json, 900, 600), FIVE_THERE, no_more, false;
    /// S-Focus.
    native_stage_chat_focus => "stage-chat-focus", |json| talk_and_share_at(json, 1440, 900), SAM_SHARES, no_more, false;
    /// N-900-Focus.
    native_stage_chat_focus_900 => "stage-chat-focus-900", |json| talk_and_share_at(json, 900, 600), SAM_SHARES, no_more, false;
    /// 448 px, the widest.
    native_stage_chat_widest => "stage-chat-widest", |json| talk_at(json, 1440, 900), FIVE_THERE, |driver| {
        driver.click("splitter-aside");
        driver.press("end");
        driver.rest();
    }, false;
    native_stage_chat_empty => "stage-chat-empty", as_is, TWO, no_more, false;
    native_stage_chat_late => "stage-chat-late", |json| {
        in_chat(json, &TALK[1..]);
        json["world"]["calls"][0]["joined_late"] = true.into();
    }, TWO, no_more, false;
    native_stage_chat_not_joined => "stage-chat-not-joined", |json| {
        in_lounge(json, &[("mira", &[]), ("bjorn", &["muted"])]);
    }, &[], no_more, false;
    native_stage_chat_paused => "stage-chat-paused", |json| {
        in_chat(json, TALK);
        json["world"]["calls"][0]["paused"] = true.into();
    }, &[], no_more, false;
    native_stage_chat_failed => "stage-chat-failed", |json| in_chat(json, &[
        TALK[0],
        ("ada", "branch is fix/winter-followups", "failed"),
        ("ada", "and the tag is not cut yet", "unsure"),
        ("ada", "on its way", "pending"),
    ]), TWO, no_more, false;
    /// Eight lines wait: Send again is dimmed, and the words at the field say why.
    native_stage_chat_busy => "stage-chat-busy", |json| {
        let mut lines = vec![("ada", "branch is fix/winter-followups", "failed")];
        lines.extend([("ada", "on its way", "pending"); 8]);
        in_chat(json, &lines);
    }, TWO, no_more, false;
    /// The failed ones at 224 px: Send again stands under why.
    native_stage_chat_failed_900 => "stage-chat-failed-900", |json| {
        window_of_size(json, 900, 600);
        in_chat(json, &[
            ("ada", "branch is fix/winter-followups", "failed"),
            ("ada", "and the tag is not cut yet", "unsure"),
        ]);
    }, TWO, no_more, false;
    native_stage_chat_long => "stage-chat-long", |json| {
        person(json, "mira")["display"] =
            "Maximiliana-Alexandrina von Hohenzollern-Sigmaringen the Elder".into();
        in_chat(json, &[
            ("mira", "https://git.midgard.example/dilla/compare/main...fix/winter-followups?expand=1&diff=split#files-changed", "sent"),
            ("ada", "thanks", "sent"),
            ("sam", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14", "sent"),
        ]);
    }, TWO, no_more, false;
    native_stage_chat_blocked => "stage-chat-blocked", |json| {
        in_chat(json, TALK);
        json["world"]["blocked"] = serde_json::json!(["sam"]);
    }, TWO, no_more, false;
    /// More than a line can hold: the words under the field, and nothing to send it with.
    native_stage_chat_too_long => "stage-chat-too-long", |json| in_chat(json, TALK), TWO, |driver| {
        driver.type_focused(&"too long ".repeat(72));
    }, false;
    /// 224 px, where its sentences take two rows.
    native_stage_chat_not_joined_900 => "stage-chat-not-joined-900", |json| {
        window_of_size(json, 900, 600);
        in_lounge(json, &[("mira", &[]), ("bjorn", &["muted"])]);
    }, &[], no_more, false;
}

beside_stage! {
    "":
    /// Two lines while the pane is closed: the dot.
    native_stage_chat_unread => "stage-chat-unread", |json| in_chat(json, &TALK[..2]), TWO, no_more, false;
    /// The pointer on another channel's row: the join in the place of its count.
    native_voice_row_hover => "voice-row-hover", as_is, TWO, |driver| {
        driver.hover("channel-Upstairs");
    }, true;
    /// And an own line that may not have been sent: the triangle beside it (board E1).
    native_stage_chat_marks => "stage-chat-marks", |json| in_chat(json, &[
        TALK[0],
        TALK[1],
        ("ada", "back in two minutes", "unsure"),
    ]), TWO, no_more, false;
}

/// S-Full: the members were open, and full screen shows the stream alone.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_stage_full_screen() {
    beside_stage(
        BesideStage {
            golden: "stage-full-screen",
            button: "header-members",
            edit: |json| {
                in_lounge(json, &[("sam", &["sharing"]), ("mira", &[]), ("ada", &[])]);
            },
            sims: &[
                "link ada 3",
                "media mira",
                "media sam",
                "screen sam test-pattern",
                "quality sam 1080p60",
            ],
            then: |driver| {
                let tree = driver.a11y_tree();
                let button = tree.find("Button", dilla_desktop::strings::t("stage.fullscreen"));
                let bounds = button
                    .and_then(|b| b.bounds)
                    .expect("a share has the button");
                let [x, y, width, height] = bounds.map(|v| v as f32);
                driver.click_at(x + width / 2.0, y + height / 2.0);
            },
        },
        false,
    );
}
