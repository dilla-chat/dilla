//! The shell's panels as views of their own (smooth video fix rounds 1 and 2): the sidebar (rail, channel or DM list,
//! voice panel, user panel) and the conversation (header, log, composer, aside, or a voice channel's stage in its place),
//! both drawn cached. They are drawn again when the shell itself changes (its state, a selection, a menu: every notify of
//! the shell, [`Parts::notify`]) or when a view inside them changes. A call's frame changes none of them: the pictures are
//! the window's video layer's ([`super::voice::layer`]), which the frame redraws alone.
//!
//! Each part draws through the shell ([`ShellView::render_part`]): the shell keeps its state and its handlers; a part is
//! only the boundary gpui caches at.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, Render, StyleRefinement,
    Styled, WeakEntity, Window, div,
};

use super::shell::ShellView;

/// Which panel a part draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The rail, the channel or DM list, the voice panel and the user panel.
    Sidebar,
    /// The conversation: the header, the log, the composer and the aside (or the inbox, or an empty view).
    Main,
    /// A voice channel's stage in place of the conversation: the same view as [`Part::Main`] (so the state it keeps by
    /// element id stays its own), cached as well: the call's frames redraw the window's video layer alone.
    Stage,
}

/// One panel of a shell, drawn by the shell ([`ShellView::render_part`]).
pub struct ShellPart {
    shell: WeakEntity<ShellView>,
    part: Part,
    /// How many times it was drawn (what the tests count).
    renders: u64,
}

impl Render for ShellPart {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        // What this part left the window's ledges and video layer at its last draw goes: it leaves it anew.
        dilla_desktop_ui::ledge::begin(window, cx);
        super::voice::layer::begin(super::voice::wid(window), cx.entity_id(), cx);
        let part = self.part;
        match self.shell.upgrade() {
            Some(shell) => shell.update(cx, |s, cx| s.render_part(part, window, cx)),
            None => div().into_any_element(),
        }
    }
}

/// A shell's two parts: the sidebar, and the conversation or the stage in its place.
#[derive(Clone)]
pub struct Parts {
    pub sidebar: Entity<ShellPart>,
    pub main: Entity<ShellPart>,
    /// How many times the shell itself drew (what the tests count).
    shell: std::rc::Rc<std::cell::Cell<u64>>,
}

impl Parts {
    pub fn new(shell: WeakEntity<ShellView>, cx: &mut App) -> Parts {
        let mut make = |part| {
            let shell = shell.clone();
            cx.new(|_| ShellPart {
                shell,
                part,
                renders: 0,
            })
        };
        Parts {
            sidebar: make(Part::Sidebar),
            main: make(Part::Main),
            shell: Default::default(),
        }
    }

    /// The shell drew once more.
    pub fn drew_shell(&self) {
        self.shell.set(self.shell.get() + 1);
    }

    /// How many times the shell drew.
    pub fn shell_renders(&self) -> u64 {
        self.shell.get()
    }

    /// The shell changed: every part draws again at the next frame.
    pub fn notify(&self, cx: &mut App) {
        for part in [&self.sidebar, &self.main] {
            cx.notify(part.entity_id());
        }
    }

    /// `part` drawn cached, filling the box the shell lays out for it: reused until it is notified.
    pub fn cached(&self, part: Part) -> AnyElement {
        let full = StyleRefinement::default().size_full();
        match part {
            Part::Sidebar => self.sidebar.clone().cached(full).into_any_element(),
            // The stage is the conversation's view too, cached as well: the call's pictures are the window's video
            // layer's ([`crate::screens::voice::layer`]), which a frame redraws alone.
            Part::Main | Part::Stage => self.main.clone().cached(full).into_any_element(),
        }
    }

    /// How many times each part was drawn: `(sidebar, main)` (the stage counts as the main part).
    pub fn renders(&self, cx: &App) -> (u64, u64) {
        (self.sidebar.read(cx).renders, self.main.read(cx).renders)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dilla_client::calls::CallPhase;
    use dilla_client::features::roles::perm::VIEW_CHANNEL;
    use dilla_client::state::dms::{DM_KIND_PAIR, DmSummary};
    use dilla_client::state::roles::{CommunityAccess, RoleSummary};
    use dilla_client::state::voice::{OwnCall, SfuRemote, VoiceParticipant, flags};
    use dilla_client::state::{
        AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, Member,
        Timeline, TimelineItem, TimelineItemState, UserId,
    };
    use gpui::{
        AppContext as _, Context, Entity, IntoElement, ParentElement, Render, StyleRefinement,
        Styled, TestAppContext, VisualTestContext, Window, div,
    };

    use crate::router::{Route, ServerSection};
    use crate::screens::header::AsideKind;
    use crate::screens::shell::{Clock, ShellView};
    use crate::screens::voice;
    use crate::screens::voice::layer::{self, VideoLayer};
    use crate::strings::t;

    mod chat;

    const COMMUNITY: CommunityId = CommunityId([1; 16]);
    const VOICE: ChannelId = ChannelId([9; 16]);
    const DM: ChannelId = ChannelId([5; 16]);
    const ME: UserId = UserId([0; 16]);
    const BOB: UserId = UserId([1; 16]);
    const BOB_DEVICE: DeviceId = DeviceId([101; 16]);

    /// The window's root as the app draws it ([`crate::app::AppView`]): the shell cached, the video layer over it.
    struct Root {
        shell: Entity<ShellView>,
        layer: Entity<VideoLayer>,
        /// The shell is the screen (another screen draws nothing here).
        shown: bool,
    }

    impl Render for Root {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let layer = layer::child(&self.layer, self.shown, voice::wid(window), cx);
            if !self.shown {
                return div().size_full();
            }
            div()
                .size_full()
                .child(
                    div().size_full().child(
                        self.shell
                            .clone()
                            .cached(StyleRefinement::default().size_full()),
                    ),
                )
                .children(layer)
        }
    }

    fn item(n: usize) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("s{n}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(BOB),
            sender_device: Some(BOB_DEVICE),
            own: false,
            bot: false,
            ts: 1_794_481_700 + n as u64,
            body: format!("message {n}"),
            msg_id: None,
            seq: Some(n as u64 + 1),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    fn base() -> AppState {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: COMMUNITY,
            name: "Midgard".into(),
            owner: ME,
            policy_version: 0,
        });
        let channel = |id: ChannelId, kind: u8, name: &str, position: u32| Channel {
            id,
            community_id: COMMUNITY,
            kind,
            mode: 0,
            name: name.into(),
            topic: String::new(),
            parent_id: None,
            position,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Unsupported,
            private: false,
        };
        s.channels = vec![
            channel(ChannelId([2; 16]), 0, "general", 0),
            channel(VOICE, 1, "Lounge", 1),
        ];
        s.account.user_id = Some(ME);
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
        s
    }

    /// The viewer and Bob in `call`'s call, Bob sharing his screen.
    fn calling(mut s: AppState, call: ChannelId, community: Option<CommunityId>) -> AppState {
        s.voice.place(
            call,
            Some(call.0),
            (0..2u8)
                .map(|i| VoiceParticipant {
                    user_id: UserId([i; 16]),
                    device_id: DeviceId([100 + i; 16]),
                    flags: flags::IN_CALL | if i == 1 { flags::SCREEN } else { 0 },
                    own: i == 0,
                })
                .collect(),
        );
        s.voice.call = OwnCall {
            phase: CallPhase::In,
            channel: Some(call),
            community,
            call_id: Some(call.0),
            ..OwnCall::default()
        };
        s.voice.call.roster = vec![(BOB, BOB_DEVICE, 1)];
        s.voice.sfu_remotes = vec![SfuRemote::Device(BOB_DEVICE)];
        s.voice.verified_peers = [BOB_DEVICE].into_iter().collect();
        s.voice.screen_streams = [BOB_DEVICE].into_iter().collect();
        s
    }

    /// A server's voice channel's call.
    fn in_a_call() -> AppState {
        calling(base(), VOICE, Some(COMMUNITY))
    }

    /// A DM with Bob, its log long enough to scroll, and the DM's call.
    fn in_a_dm_call() -> AppState {
        let mut s = base();
        s.dms.list = Some(vec![DmSummary {
            id: DM,
            kind: DM_KIND_PAIR,
            members: vec![ME, BOB],
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        }]);
        s.timelines.insert(
            DM,
            Timeline {
                channel_id: DM,
                group: ChannelGroupState::Active,
                items: (0..80).map(item).collect(),
                has_earlier: false,
            },
        );
        calling(s, DM, None)
    }

    fn frame(n: u64) -> dilla_media::RemoteFrame {
        dilla_media::RemoteFrame {
            width: 8,
            height: 2,
            bgra: Arc::new(vec![9; 8 * 2 * 4]),
            frames: n,
            stream_height: 2,
        }
    }

    fn screen() -> dilla_media::StreamKey {
        dilla_media::StreamKey {
            device: BOB_DEVICE.hex(),
            kind: dilla_media::ShareKind::Screen,
        }
    }

    /// A shell on `state` in a window drawn as the app draws it, on the voice channel or at `route`.
    fn open(
        cx: &mut TestAppContext,
        state: AppState,
        route: Option<Route>,
    ) -> (Entity<ShellView>, &mut VisualTestContext) {
        let (_, shell, vcx) = open_root(cx, state, route);
        (shell, vcx)
    }

    /// [`open`], with the window's root.
    fn open_root(
        cx: &mut TestAppContext,
        state: AppState,
        route: Option<Route>,
    ) -> (Entity<Root>, Entity<ShellView>, &mut VisualTestContext) {
        cx.update(crate::install);
        let state = Arc::new(state);
        let (root, vcx) = cx.add_window_view(move |window, cx| {
            let channel = route.is_none().then_some(VOICE);
            let shell = cx.new(|cx| {
                ShellView::new(
                    state,
                    None,
                    channel,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
            });
            if let Some(route) = route {
                shell.update(cx, |s, cx| s.navigate(route, cx));
            }
            let layer = cx.new(|cx| VideoLayer::new(window, cx));
            Root {
                shell,
                layer,
                shown: true,
            }
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let shell = root.read_with(vcx, |r, _| r.shell.clone());
        (root, shell, vcx)
    }

    /// `(pictures the layer holds, images the window keeps, layer draws)`.
    fn held(vcx: &mut VisualTestContext) -> (usize, usize, u64) {
        vcx.update(|window, cx| {
            let w = voice::wid(window);
            (
                layer::slots(w, cx),
                layer::images(w, cx),
                layer::renders(w, cx),
            )
        })
    }

    /// Bob's screen's frame `frames` (none: the share stops), landing at the test's fake clock: the badges' once-a-second
    /// measure follows it, never the wall clock (a slow runner that took a second over the frames drew the layer once
    /// more for the live value, a draw these counts do not expect).
    fn send(vcx: &mut VisualTestContext, frames: Option<u64>) {
        let now = vcx.executor().now();
        vcx.update(|window, cx| {
            let videos = frames
                .map(|n| [(screen(), frame(n))].into_iter().collect())
                .unwrap_or_default();
            voice::ui_mut(voice::wid(window), cx).set_test_videos_at(videos, now)
        });
        vcx.run_until_parked();
    }

    /// `[shell, sidebar, main, video layer]` draws so far.
    fn renders(shell: &Entity<ShellView>, vcx: &mut VisualTestContext) -> [u64; 4] {
        let (s, (side, main)) =
            shell.read_with(vcx, |s, cx| (s.shell_renders(), s.part_renders(cx)));
        let layer = vcx.update(|window, cx| layer::renders(voice::wid(window), cx));
        [s, side, main, layer]
    }

    fn sixty_frames_redraw_the_video_alone(
        label: &str,
        shell: &Entity<ShellView>,
        vcx: &mut VisualTestContext,
    ) {
        // The share's first frame: the stage takes it in (its tile gains a picture).
        send(vcx, Some(1));
        send(vcx, Some(2));
        let before = renders(shell, vcx);
        for n in 3..63 {
            send(vcx, Some(n));
        }
        let after = renders(shell, vcx);
        let drawn: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        eprintln!(
            "MEASURE {label}, 60 frames: shell {} sidebar {} main {} layer {}",
            drawn[0], drawn[1], drawn[2], drawn[3]
        );
        assert_eq!(
            drawn,
            vec![0, 0, 0, 60],
            "{label}: (shell, sidebar, main, layer) draws for 60 frames"
        );
        let shown = vcx.update(|window, cx| {
            voice::ui_mut(voice::wid(window), cx).drawn_frames_for_tests(&screen())
        });
        assert_eq!(
            shown,
            Some(62),
            "{label}: the newest frame is the one drawn"
        );
    }

    /// Smooth video fix round 2 (Jonas: "only the video redraws"): on a server's stage, 60 frames of a share draw the
    /// window's video layer 60 times and the shell, its sidebar (with the voice panel) and its conversation (the stage,
    /// the members) not once.
    #[gpui::test]
    fn stage_frames_redraw_the_video_alone(cx: &mut TestAppContext) {
        let (shell, vcx) = open(cx, in_a_call(), None);
        sixty_frames_redraw_the_video_alone("stage", &shell, vcx);
    }

    /// The same in a DM's call box: the DM's log, its composer and the box are not drawn for a frame.
    #[gpui::test]
    fn dm_call_frames_redraw_the_video_alone(cx: &mut TestAppContext) {
        let (shell, vcx) = open(cx, in_a_dm_call(), Some(Route::Dm(DM)));
        sixty_frames_redraw_the_video_alone("DM call box", &shell, vcx);
    }

    /// A share starting and stopping beside a DM's log leaves the log as it was: scrolled where it was, not mounted anew,
    /// and the draft in the composer.
    #[gpui::test]
    fn a_share_keeps_the_log_and_the_draft(cx: &mut TestAppContext) {
        let (shell, vcx) = open(cx, in_a_dm_call(), Some(Route::Dm(DM)));
        let focus = shell.read_with(vcx, |s, cx| s.composer_focus(cx));
        vcx.update(|window, cx| window.focus(&focus, cx));
        vcx.simulate_input("half a thought");
        let scroll = shell.read_with(vcx, |s, _| s.log_scroll());
        scroll.set_offset(gpui::Point::new(
            gpui::Pixels::ZERO,
            gpui::Pixels::from(-120.0),
        ));
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let at = scroll.offset();
        assert!(at.y < gpui::Pixels::ZERO, "the log is scrolled: {at:?}");
        let ui = vcx
            .update(|window, cx| crate::screens::messages::ui::handle(window, cx))
            .expect("the messages area");
        let mounted = |vcx: &mut VisualTestContext| {
            ui.read_with(vcx, |u, _| {
                (!u.log.remounts((DM, true)), !u.log.remounts((DM, false)))
            })
        };
        let mount = mounted(vcx);
        assert!(mount.0 || mount.1, "the log is mounted");
        // The share's first frame, a few more, then it stops.
        for n in 1..5 {
            send(vcx, Some(n));
        }
        send(vcx, None);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(scroll.offset(), at, "the log's scroll");
        assert_eq!(mounted(vcx), mount, "the log was not mounted anew");
        assert_eq!(
            shell.read_with(vcx, |s, cx| s.composer_value(cx)),
            "half a thought",
            "the draft"
        );
    }

    /// What does change still draws the panels it shows in: someone starts speaking (the voice panel and the stage), a
    /// message comes (the conversation), a member's presence changes (the sidebar and the members).
    #[gpui::test]
    fn a_change_still_redraws_its_panels(cx: &mut TestAppContext) {
        let (shell, vcx) = open(cx, in_a_call(), None);
        let mut s = in_a_call();
        let step = |label: &str, s: &AppState, vcx: &mut VisualTestContext| {
            let before = renders(&shell, vcx);
            shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s.clone()), cx));
            vcx.run_until_parked();
            let after = renders(&shell, vcx);
            assert!(after[1] > before[1], "{label}: the sidebar draws");
            assert!(after[2] > before[2], "{label}: the conversation draws");
        };
        s.voice.speaking.insert(BOB_DEVICE);
        step("speaking", &s, vcx);
        s.timelines.insert(
            VOICE,
            Timeline {
                channel_id: VOICE,
                group: ChannelGroupState::Active,
                items: vec![item(1)],
                has_earlier: false,
            },
        );
        step("a message", &s, vcx);
        s.people
            .presence
            .entry(COMMUNITY)
            .or_default()
            .insert(BOB, dilla_client::state::members::Presence::Online);
        step("presence", &s, vcx);
    }

    /// Security review of 5f581b912: another screen than the shell (a lock, a gate, signed out) shows no picture of the
    /// call, not even the last one, and a frame does not bring one back.
    #[gpui::test]
    fn the_layer_paints_nothing_off_the_shell(cx: &mut TestAppContext) {
        let (root, _shell, vcx) = open_root(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        assert_eq!(held(vcx).0, 1, "the share's picture is in the layer");
        root.update(vcx, |r, cx| {
            r.shown = false;
            cx.notify();
        });
        vcx.run_until_parked();
        let (slots, _, drawn) = held(vcx);
        assert_eq!(slots, 0, "off the shell, the layer holds no picture");
        send(vcx, Some(3));
        send(vcx, Some(4));
        let (slots, _, now) = held(vcx);
        assert_eq!((slots, now), (0, drawn), "a frame draws no picture");
    }

    /// A device no longer verified, or gone from the room: its picture leaves the layer at its next draw, with no frame
    /// and no draw of the shell.
    #[gpui::test]
    fn a_picture_that_may_not_be_shown_goes_at_the_next_draw(cx: &mut TestAppContext) {
        for (label, change) in [
            (
                "unverified",
                (|s: &mut AppState| s.voice.verified_peers.clear()) as fn(&mut AppState),
            ),
            ("gone from the room", |s: &mut AppState| {
                s.voice.sfu_remotes.clear()
            }),
            ("the call left", |s: &mut AppState| {
                s.voice.call = OwnCall::default()
            }),
            ("the call paused", |s: &mut AppState| {
                s.voice.call.error = Some("E_HELD".into())
            }),
            ("an identity changed", |s: &mut AppState| {
                s.voice.call.error = Some("E_UMK_CHANGED".into());
                s.voice.call.changed_user = Some(BOB);
            }),
        ] {
            let (root, _shell, vcx) = open_root(cx, in_a_call(), None);
            send(vcx, Some(1));
            send(vcx, Some(2));
            assert_eq!(held(vcx).0, 1, "{label}: the picture is in the layer");
            let mut s = in_a_call();
            change(&mut s);
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx).state = Arc::new(s);
            });
            let layer = root.read_with(vcx, |r, _| r.layer.clone());
            layer.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
            assert_eq!(held(vcx).0, 0, "{label}: the picture went");
        }
    }

    /// Leaving the call: the layer holds no picture and the window keeps no image of it.
    #[gpui::test]
    fn leaving_the_call_drops_its_pictures(cx: &mut TestAppContext) {
        let (shell, vcx) = open(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        let (slots, images, _) = held(vcx);
        assert_eq!((slots, images), (1, 1), "the share is shown");
        let mut s = in_a_call();
        s.voice.call = OwnCall::default();
        shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s), cx));
        vcx.run_until_parked();
        let (slots, images, _) = held(vcx);
        assert_eq!(
            (slots, images),
            (0, 0),
            "no picture and no image after the leave"
        );
    }

    // ---- Fix round 3: the app's own root (`AppView`), every case a frame or an animation redraws ----------------------

    /// A window drawn by the app's root ([`crate::app::AppView`]) showing a shell on `state`, on the voice channel or at
    /// `route`.
    fn open_app(
        cx: &mut TestAppContext,
        state: AppState,
        route: Option<Route>,
    ) -> (
        Entity<crate::app::AppView>,
        Entity<ShellView>,
        &mut VisualTestContext,
    ) {
        cx.update(crate::install);
        let (app, vcx) = cx.add_window_view(|window, cx| {
            crate::app::AppView::new(crate::app::Launch::empty(), window, cx)
        });
        vcx.run_until_parked();
        let state = Arc::new(state);
        let shell = vcx.update(|window, cx| {
            let channel = route.is_none().then_some(VOICE);
            let shell = cx.new(|cx| {
                ShellView::new(
                    state,
                    None,
                    channel,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
            });
            if let Some(route) = route {
                shell.update(cx, |s, cx| s.navigate(route, cx));
            }
            shell
        });
        app.update(vcx, |a, cx| a.show_shell_for_tests(shell.clone(), cx));
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        (app, shell, vcx)
    }

    /// `[root, screen part, top part, shell, sidebar, main, layer]` draws so far.
    fn app_renders(
        app: &Entity<crate::app::AppView>,
        shell: &Entity<ShellView>,
        vcx: &mut VisualTestContext,
    ) -> [u64; 7] {
        let (root, body, top) = app.read_with(vcx, |a, cx| a.render_counts(cx));
        let [s, side, main, layer] = renders(shell, vcx);
        [root, body, top, s, side, main, layer]
    }

    /// The draws of `n` steps (after two to settle), each one `step`.
    fn per_steps(
        label: &str,
        app: &Entity<crate::app::AppView>,
        shell: &Entity<ShellView>,
        vcx: &mut VisualTestContext,
        n: u64,
        step: &dyn Fn(&mut VisualTestContext, u64),
    ) -> Vec<u64> {
        step(vcx, 1);
        step(vcx, 2);
        let before = app_renders(app, shell, vcx);
        for i in 3..3 + n {
            step(vcx, i);
        }
        let after = app_renders(app, shell, vcx);
        let drawn: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        eprintln!(
            "MEASURE app {label}, {n} steps: root {} screen {} top {} shell {} sidebar {} main {} layer {}",
            drawn[0], drawn[1], drawn[2], drawn[3], drawn[4], drawn[5], drawn[6]
        );
        drawn
    }

    /// Bob's screen's frame `n`.
    fn remote_frame(vcx: &mut VisualTestContext, n: u64) {
        send(vcx, Some(n));
    }

    /// An animation frame: what asked for one is drawn again, 40 ms later.
    fn animation_frame(vcx: &mut VisualTestContext, _: u64) {
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(40));
        vcx.run_until_parked();
    }

    /// Nothing but the layer (and the root, whose child it is) draws: `[root, layer]` for each step, 0 elsewhere.
    fn only_the_layer(label: &str, drawn: &[u64], n: u64) {
        assert_eq!(
            drawn[1..6],
            [0, 0, 0, 0, 0],
            "{label}: the screen, its top, the shell, the sidebar and the main part draw for no frame"
        );
        assert_eq!(drawn[6], n, "{label}: the layer draws each frame");
    }

    /// Re-review of 5f581b912: on the app's own root, 60 frames on a server's stage and in a DM's call box draw the
    /// video layer alone (and the root, which is only its frame).
    #[gpui::test]
    fn the_apps_frames_redraw_the_video_alone(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        let drawn = per_steps("stage", &app, &shell, vcx, 60, &remote_frame);
        only_the_layer("stage", &drawn, 60);
    }

    #[gpui::test]
    fn the_apps_dm_frames_redraw_the_video_alone(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_dm_call(), Some(Route::Dm(DM)));
        let drawn = per_steps("DM call box", &app, &shell, vcx, 60, &remote_frame);
        only_the_layer("DM call box", &drawn, 60);
    }

    /// Someone speaking: the meter's animation frames draw the layer alone (it draws and animates the meter).
    #[gpui::test]
    fn a_speaking_meter_redraws_the_layer_alone(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        // What enters with the call (the stage's tiles, the panel's connected bars) settles first.
        for _ in 0..100 {
            animation_frame(vcx, 0);
        }
        let mut s = in_a_call();
        s.voice.speaking.insert(BOB_DEVICE);
        shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s), cx));
        vcx.run_until_parked();
        // What the change itself starts (the panel's and the stage's transitions to the speaking person) ends.
        for _ in 0..100 {
            animation_frame(vcx, 0);
        }
        let meters =
            vcx.update(|window, cx| layer::late_slots(voice::wid(window), layer::late::METER, cx));
        assert_eq!(meters, 1, "the speaking meter is the layer's");
        let drawn = per_steps("speaking", &app, &shell, vcx, 30, &animation_frame);
        assert_eq!(
            drawn[1..6],
            [0, 0, 0, 0, 0],
            "speaking: only the layer draws"
        );
        assert!(drawn[6] >= 25, "speaking: the meter animates: {drawn:?}");
    }

    /// A tile full screen: its picture is the layer's late pass over the full-screen view; a frame draws the layer alone.
    #[gpui::test]
    fn a_full_screen_tile_redraws_the_video_alone(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        let key = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: true,
        };
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
        vcx.run_until_parked();
        let drawn = per_steps("full screen", &app, &shell, vcx, 60, &remote_frame);
        let late = vcx.update(|window, cx| {
            layer::late_slots(voice::wid(window), layer::late::FULL_SCREEN, cx)
        });
        assert_eq!(late, 1, "the full-screen picture is the layer's late pass");
        only_the_layer("full screen", &drawn, 60);
    }

    /// "Your share" open: its thumbnail is the layer's late pass over the popover; the own share's frames draw the layer
    /// alone.
    #[gpui::test]
    fn your_share_redraws_its_thumbnail_alone(cx: &mut TestAppContext) {
        let mut s = in_a_call();
        s.voice.share.screen = true;
        let (app, shell, vcx) = open_app(cx, s, None);
        let own = |vcx: &mut VisualTestContext, n: u64| {
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx).set_test_local_videos(
                    [(dilla_media::ShareKind::Screen, frame(n))]
                        .into_iter()
                        .collect(),
                )
            });
            vcx.run_until_parked();
        };
        own(vcx, 1);
        vcx.update(|window, cx| voice::open_your_share(voice::YourShareAt::Bar, None, window, cx));
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let thumbs = vcx.update(|window, cx| {
            layer::late_slots(voice::wid(window), layer::late::YOUR_SHARE, cx)
        });
        assert_eq!(thumbs, 1, "the thumbnail is the layer's");
        let drawn = per_steps("Your share", &app, &shell, vcx, 60, &own);
        only_the_layer("Your share", &drawn, 60);
    }

    /// The settings over the shell during a video call: no picture is drawn, and a frame draws nothing at all (not the
    /// root either).
    #[gpui::test]
    fn the_settings_draw_no_video_and_nothing_per_frame(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        assert_eq!(held(vcx).0, 1, "the share's picture is in the layer");
        app.update_in(vcx, |a, window, cx| {
            a.open_route(&Route::Settings(None), window, cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(
            app.read_with(vcx, |a, _| a.screen_name()),
            "settings",
            "the settings are open"
        );
        assert_eq!(held(vcx).0, 0, "no picture over the settings");
        let drawn = per_steps("settings", &app, &shell, vcx, 60, &remote_frame);
        assert_eq!(drawn, vec![0; 7], "settings: a frame draws nothing");
    }

    /// A share starting and stopping beside a DM's log, on the app's root: the log's selection and its unread line stay
    /// (the log is not mounted anew, which would clear the one and read past the other).
    #[gpui::test]
    fn a_share_keeps_the_logs_selection_and_unread_line(cx: &mut TestAppContext) {
        use crate::screens::messages::selection::{LogSelection, Pane, TextPoint, Unit};
        let mut s = in_a_dm_call();
        let marker = dilla_client::state::DividerKey {
            channel: DM,
            thread: None,
        };
        s.dividers.insert(marker, 40);
        let (_app, shell, vcx) = open_app(cx, s, Some(Route::Dm(DM)));
        let ui = vcx
            .update(|window, cx| crate::screens::messages::ui::handle(window, cx))
            .expect("the messages area");
        let point = |key: &str| TextPoint {
            key: key.into(),
            offset: 1,
        };
        let selection = LogSelection {
            channel: DM,
            pane: Pane::Log,
            anchor: point("s78"),
            head: point("s79"),
            unit: Unit::Char,
            dragging: false,
            anchor_span: 1..1,
            anchor_print: crate::screens::messages::ui::RowMemo::body_print(&item(78)),
            head_print: crate::screens::messages::ui::RowMemo::body_print(&item(79)),
        };
        ui.update(vcx, |u, _| u.selection = Some(selection));
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let kept = |vcx: &mut VisualTestContext| {
            ui.read_with(vcx, |u, _| {
                u.selection
                    .as_ref()
                    .map(|s| (s.anchor.key.clone(), s.head.key.clone()))
            })
        };
        assert_eq!(kept(vcx), Some(("s78".into(), "s79".into())));
        for n in 1..5 {
            send(vcx, Some(n));
        }
        send(vcx, None);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(
            kept(vcx),
            Some(("s78".into(), "s79".into())),
            "the selection"
        );
        let divider = shell.read_with(vcx, |sh, _| {
            sh.slot_cx().state.dividers.get(&marker).copied()
        });
        assert_eq!(divider, Some(40), "the unread line");
    }

    // ---- Share quality badge Task 2: a badge change redraws the layer alone ----------------------------------------

    /// Bob's share's setting flips between two qualities, once per step: each flip is a badge change.
    fn badge_change(vcx: &mut VisualTestContext, n: u64) {
        let setting = if n.is_multiple_of(2) {
            voice::frames::ShareQuality {
                height: 1080,
                fps: 60,
            }
        } else {
            voice::frames::ShareQuality {
                height: 720,
                fps: 30,
            }
        };
        vcx.update(|window, cx| {
            voice::ui_mut(voice::wid(window), cx).set_test_share_setting(&screen(), Some(setting))
        });
        vcx.run_until_parked();
    }

    /// Whether Bob's share's badge is drawn on the stage (`voice-tile-..`) or in the DM call box (`dm-tile-..`).
    fn badge_shown(vcx: &mut VisualTestContext, tile: &str) -> bool {
        let id: &'static str =
            Box::leak(format!("{tile}-{}-screen-badge", BOB_DEVICE.hex()).into_boxed_str());
        vcx.debug_bounds(id).is_some()
    }

    /// A badge change (at most once a second) draws the video layer, which draws the badge with the picture, and the
    /// root; not the shell, its sidebar, its conversation, nor the stage or the DM call box.
    fn a_badge_change_renders_no_panel_in(
        label: &str,
        route: Option<Route>,
        state: AppState,
        full: bool,
        cx: &mut TestAppContext,
    ) {
        let dm = route.is_some();
        let (app, shell, vcx) = open_app(cx, state, route);
        send(vcx, Some(1));
        send(vcx, Some(2));
        if full {
            let key = voice::TileKey {
                user: BOB,
                device: BOB_DEVICE,
                screen: true,
            };
            vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
            vcx.run_until_parked();
        }
        let drawn = per_steps(label, &app, &shell, vcx, 10, &badge_change);
        only_the_layer(label, &drawn, 10);
        assert_eq!(drawn[0], 10, "{label}: the root draws with the layer");
        let tile = if dm { "dm-tile" } else { "voice-tile" };
        assert!(badge_shown(vcx, tile), "{label}: the badge is drawn");
    }

    #[gpui::test]
    fn a_badge_change_renders_no_panel(cx: &mut TestAppContext) {
        a_badge_change_renders_no_panel_in("stage badge", None, in_a_call(), false, cx);
    }

    /// A press on the microphone redraws the shell's cached parts (the user panel, the call bar) by the ask alone: no state
    /// says it yet. An ask that does not come draws nothing.
    #[gpui::test]
    fn an_ask_alone_redraws_the_panels(cx: &mut TestAppContext) {
        use dilla_client::features::voice::MicAsk;
        let (_app, shell, vcx) = open_app(cx, in_a_call(), None);
        let (asks, asked) = tokio::sync::watch::channel(MicAsk::default());
        vcx.update(|window, cx| voice::follow_ask(voice::wid(window), asked, cx));
        vcx.run_until_parked();
        let before = renders(&shell, vcx);
        vcx.run_until_parked();
        assert_eq!(renders(&shell, vcx), before, "nothing asked, nothing drawn");
        asks.send_replace(MicAsk {
            muted: true,
            ..MicAsk::default()
        });
        vcx.run_until_parked();
        let after = renders(&shell, vcx);
        assert!(after[1] > before[1], "the sidebar's user panel");
        assert!(after[2] > before[2], "the stage's call bar");
    }

    #[gpui::test]
    fn a_badge_change_renders_no_panel_in_the_dm_call_box(cx: &mut TestAppContext) {
        a_badge_change_renders_no_panel_in(
            "DM call box badge",
            Some(Route::Dm(DM)),
            in_a_dm_call(),
            false,
            cx,
        );
    }

    #[gpui::test]
    fn a_badge_change_renders_no_panel_in_full_screen(cx: &mut TestAppContext) {
        a_badge_change_renders_no_panel_in("full-screen badge", None, in_a_call(), true, cx);
    }

    /// Task 2 follow-up (Jonas 2026-12-16): the feed's sampler, on a fake clock, measures Bob's share once a second. A
    /// live value that changes while the share keeps up draws the layer alone; the share starting or stopping to read
    /// lower (its tile's accessible name says "now …" then) draws the stage once per flip, never once a second.
    fn a_lower_flip_redraws_the_stage_once_in(
        label: &str,
        route: Option<Route>,
        state: AppState,
        cx: &mut TestAppContext,
    ) {
        let (_app, shell, vcx) = open_app(cx, state, route);
        let t0 = std::time::Instant::now();
        let mut frames = 1;
        let at = |vcx: &mut VisualTestContext, frames: u64, second: u64| {
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx).set_test_videos_at(
                    [(screen(), frame(frames))].into_iter().collect(),
                    t0 + std::time::Duration::from_secs(second),
                )
            });
            vcx.run_until_parked();
        };
        vcx.update(|window, cx| {
            voice::ui_mut(voice::wid(window), cx).set_test_share_setting(
                &screen(),
                Some(voice::frames::ShareQuality { height: 2, fps: 60 }),
            )
        });
        at(vcx, frames, 0);
        let main = |vcx: &mut VisualTestContext| renders(&shell, vcx)[2];
        let layer = |vcx: &mut VisualTestContext| renders(&shell, vcx)[3];
        // Live values that change (60, 58, 60, 58 fps: all keep up): the layer draws, the stage does not.
        let (before, layer_before) = (main(vcx), layer(vcx));
        for (second, fps) in [(1, 60), (2, 58), (3, 60), (4, 58)] {
            frames += fps;
            at(vcx, frames, second);
        }
        assert_eq!(main(vcx), before, "{label}: live changes draw no stage");
        assert!(layer(vcx) > layer_before, "{label}: they draw the layer");
        // Three slow seconds: lower on the third. One stage draw.
        let before = main(vcx);
        for second in 5..=7 {
            frames += 30;
            at(vcx, frames, second);
        }
        assert_eq!(main(vcx), before + 1, "{label}: lower: one stage draw");
        // Slow still (a live change only), then caught up: lower no more. One stage draw.
        let before = main(vcx);
        frames += 31;
        at(vcx, frames, 8);
        assert_eq!(main(vcx), before, "{label}: still lower: no stage draw");
        frames += 60;
        at(vcx, frames, 9);
        assert_eq!(main(vcx), before + 1, "{label}: caught up: one stage draw");
    }

    #[gpui::test]
    fn a_lower_flip_redraws_the_stage_once(cx: &mut TestAppContext) {
        a_lower_flip_redraws_the_stage_once_in("stage", None, in_a_call(), cx);
    }

    #[gpui::test]
    fn a_lower_flip_redraws_the_dm_call_box_once(cx: &mut TestAppContext) {
        a_lower_flip_redraws_the_stage_once_in(
            "DM call box",
            Some(Route::Dm(DM)),
            in_a_dm_call(),
            cx,
        );
    }

    // ---- Share quality badge Task 3: what this device watches, read from the layer -----------------------------------

    fn told(vcx: &mut VisualTestContext) -> std::collections::BTreeSet<DeviceId> {
        vcx.update(|window, cx| voice::watching::told(voice::wid(window), cx))
    }

    fn wait(vcx: &mut VisualTestContext, ms: u64) {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        vcx.run_until_parked();
    }

    /// What the layer painted is what this device watches, told once it held 2 s, on the stage, in the DM call box and
    /// full screen. Reading it draws nothing: 60 frames draw the layer alone (and the root, its frame), and the 2 s and
    /// the telling draw nothing at all.
    fn watching_comes_from_the_layer_in(
        label: &str,
        route: Option<Route>,
        state: AppState,
        full: bool,
        cx: &mut TestAppContext,
    ) {
        let (app, shell, vcx) = open_app(cx, state, route);
        send(vcx, Some(1));
        send(vcx, Some(2));
        if full {
            let key = voice::TileKey {
                user: BOB,
                device: BOB_DEVICE,
                screen: true,
            };
            vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
            vcx.run_until_parked();
        }
        let drawn = per_steps(label, &app, &shell, vcx, 60, &remote_frame);
        only_the_layer(label, &drawn, 60);
        assert!(told(vcx).is_empty(), "{label}: not before 2 s");
        let before = app_renders(&app, &shell, vcx);
        wait(vcx, 1900);
        assert!(told(vcx).is_empty(), "{label}: not at 1.9 s");
        wait(vcx, 200);
        assert_eq!(told(vcx), [BOB_DEVICE].into(), "{label}: told at 2 s");
        // Fix round 2: you count on the share you watch, so the telling draws the view of its tile once (the count goes
        // from 0 to 1): one frame, as a lower flip's (gpui draws the notified view's ancestors with it; the title bar
        // draws nothing).
        let after = app_renders(&app, &shell, vcx);
        assert_eq!(after[5], before[5] + 1, "{label}: the stage draws once");
        assert_eq!(after[2], before[2], "{label}: the title bar draws nothing");
        assert!(
            after.iter().zip(&before).all(|(a, b)| a - b <= 1),
            "{label}: one frame: {before:?} -> {after:?}"
        );
    }

    #[gpui::test]
    fn watching_comes_from_the_layer(cx: &mut TestAppContext) {
        watching_comes_from_the_layer_in("stage", None, in_a_call(), false, cx);
    }

    #[gpui::test]
    fn watching_comes_from_the_layer_in_the_dm_call_box(cx: &mut TestAppContext) {
        watching_comes_from_the_layer_in(
            "DM call box",
            Some(Route::Dm(DM)),
            in_a_dm_call(),
            false,
            cx,
        );
    }

    #[gpui::test]
    fn watching_comes_from_the_layer_in_full_screen(cx: &mut TestAppContext) {
        watching_comes_from_the_layer_in("full screen", None, in_a_call(), true, cx);
    }

    /// A minimised (hidden) window watches nothing, 2 s after it was hidden, with no draw; shown again, the next frame's
    /// picture is watched again.
    #[gpui::test]
    fn a_minimised_window_watches_nothing(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        wait(vcx, 2100);
        assert_eq!(told(vcx), [BOB_DEVICE].into());
        let before = app_renders(&app, &shell, vcx);
        vcx.simulate_visibility_change(gpui::WindowVisibility::Hidden);
        vcx.run_until_parked();
        wait(vcx, 2100);
        assert!(told(vcx).is_empty(), "minimised: watching nothing");
        assert_eq!(app_renders(&app, &shell, vcx), before, "no draw for it");
        vcx.simulate_visibility_change(gpui::WindowVisibility::Visible);
        send(vcx, Some(3));
        wait(vcx, 2100);
        assert_eq!(told(vcx), [BOB_DEVICE].into(), "shown again");
    }

    /// Fix round 1: the client forgets the set when the call ends, so a new call is told what is drawn there, the same
    /// set too, once it held 2 s.
    #[gpui::test]
    fn a_new_call_is_told_again(cx: &mut TestAppContext) {
        let (_app, shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        wait(vcx, 2100);
        let tells = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| voice::watching::tells(voice::wid(window), cx))
        };
        assert_eq!(tells(vcx), 1);
        let mut next = in_a_call();
        next.voice.call.call_id = Some([0x77; 16]);
        shell.update(vcx, |s, cx| s.set_state(Arc::new(next), cx));
        vcx.run_until_parked();
        send(vcx, Some(3));
        wait(vcx, 2100);
        assert_eq!(tells(vcx), 2, "the new call is told");
        assert_eq!(told(vcx), [BOB_DEVICE].into());
    }

    /// Fix round 2: a share that restarts under another key (Bob back on another device) is drawn under the new key,
    /// and what this device watches moves to it within the 2 s debounce: no prune is needed for the old key's count.
    #[gpui::test]
    fn a_restart_under_a_new_key_moves_the_set(cx: &mut TestAppContext) {
        let (_app, shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        wait(vcx, 2100);
        assert_eq!(told(vcx), [BOB_DEVICE].into());
        let other = DeviceId([103; 16]);
        let mut next = in_a_call();
        let call = next.voice.call.channel.expect("the call");
        next.voice.place(
            call,
            Some(call.0),
            vec![
                VoiceParticipant {
                    user_id: ME,
                    device_id: DeviceId([100; 16]),
                    flags: flags::IN_CALL,
                    own: true,
                },
                VoiceParticipant {
                    user_id: BOB,
                    device_id: other,
                    flags: flags::IN_CALL | flags::SCREEN,
                    own: false,
                },
            ],
        );
        next.voice.call.roster = vec![(BOB, other, 1)];
        next.voice.sfu_remotes = vec![SfuRemote::Device(other)];
        next.voice.verified_peers = [other].into_iter().collect();
        next.voice.screen_streams = [other].into_iter().collect();
        shell.update(vcx, |s, cx| s.set_state(Arc::new(next), cx));
        let key = dilla_media::StreamKey {
            device: other.hex(),
            kind: dilla_media::ShareKind::Screen,
        };
        for n in 1..=2 {
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx)
                    .set_test_videos([(key.clone(), frame(n))].into_iter().collect())
            });
            vcx.run_until_parked();
        }
        wait(vcx, 2100);
        assert_eq!(told(vcx), [other].into(), "the new key is watched");
    }

    /// The share no longer drawn: nothing is watched.
    #[gpui::test]
    fn no_picture_watches_nothing(cx: &mut TestAppContext) {
        let (_app, _shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        wait(vcx, 2100);
        assert_eq!(told(vcx), [BOB_DEVICE].into());
        send(vcx, None);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        wait(vcx, 2100);
        assert!(told(vcx).is_empty(), "no picture, no watching");
    }

    /// Final fixes D5 (the ruling's full-window test): the picker opened from the composer's emoji button, a custom emoji
    /// picked from it and the draft sent: the emoji's token goes out. Once with the field focused before the press, once
    /// without (the button pressed straight away).
    #[gpui::test]
    fn a_pick_from_the_emoji_button_is_sent_as_its_token(cx: &mut TestAppContext) {
        use dilla_client::state::emoji::CustomEmoji;
        let general = ChannelId([2; 16]);
        let party = [7u8; 16];
        let token = format!(
            "<:party:{}>",
            crate::screens::messages::mentions::hex16(&party)
        );
        for field_first in [true, false] {
            let mut s = base();
            s.channels[0].group = ChannelGroupState::Active;
            s.timelines.insert(
                general,
                Timeline {
                    channel_id: general,
                    group: ChannelGroupState::Active,
                    items: Vec::new(),
                    has_earlier: false,
                },
            );
            s.emoji.catalogs.insert(
                COMMUNITY,
                vec![CustomEmoji {
                    id: party,
                    name: "party".into(),
                    shown: "party".into(),
                    animated: false,
                    uploader: ME,
                    ready: None,
                    bad: false,
                }],
            );
            let route = Route::Channel {
                community: COMMUNITY,
                channel: Some(general),
            };
            let (_app, shell, vcx) = open_app(cx, s, Some(route));
            let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
            let composer = shell.read_with(vcx, |s, _| s.composer());
            vcx.update(|_, cx| {
                let sent = sent.clone();
                cx.subscribe(
                    &composer,
                    move |_, e: &crate::screens::composer::Sent, _| {
                        sent.borrow_mut().push(e.posted.clone())
                    },
                )
                .detach();
            });
            if field_first {
                let focus = shell.read_with(vcx, |s, cx| s.composer_focus(cx));
                vcx.update(|window, cx| window.focus(&focus, cx));
                vcx.run_until_parked();
            }
            let button = vcx
                .debug_bounds("composer-emoji")
                .expect("the emoji button is drawn");
            vcx.simulate_click(button.center(), gpui::Modifiers::none());
            vcx.run_until_parked();
            assert!(
                vcx.debug_bounds("emoji-grid-search").is_some(),
                "the picker is open"
            );
            vcx.simulate_input("party");
            vcx.run_until_parked();
            vcx.simulate_keystrokes("down enter");
            vcx.run_until_parked();
            assert_eq!(
                shell.read_with(vcx, |s, cx| s.composer_value(cx)),
                ":party:",
                "field first: {field_first}: the pick is in the field"
            );
            vcx.simulate_keystrokes("enter");
            vcx.run_until_parked();
            assert_eq!(
                *sent.borrow(),
                vec![token.clone()],
                "field first: {field_first}: the token went out"
            );
        }
    }

    /// Final fixes D16: a press outside the open picker that puts the focus somewhere (the composer's field) leaves it
    /// there; only a press that focuses nothing gives the focus back to the opener.
    #[gpui::test]
    fn a_press_outside_the_picker_keeps_the_focus_it_gave(cx: &mut TestAppContext) {
        let general = ChannelId([2; 16]);
        let mut s = base();
        s.channels[0].group = ChannelGroupState::Active;
        s.timelines.insert(
            general,
            Timeline {
                channel_id: general,
                group: ChannelGroupState::Active,
                items: Vec::new(),
                has_earlier: false,
            },
        );
        let route = Route::Channel {
            community: COMMUNITY,
            channel: Some(general),
        };
        let (_app, shell, vcx) = open_app(cx, s, Some(route));
        let button = vcx.debug_bounds("composer-emoji").expect("the button");
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("emoji-grid-search").is_some(), "open");
        let field = vcx.debug_bounds("composer-field").expect("the field");
        vcx.simulate_click(field.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("emoji-grid-search").is_none(), "closed");
        let focus = shell.read_with(vcx, |s, cx| s.composer_focus(cx));
        assert!(
            vcx.update(|window, _| focus.is_focused(window)),
            "the field the press focused keeps the focus"
        );
    }

    /// Final fixes D1: a viewer who opens Settings during a watched share no longer watches it: the set drops after the
    /// steady wait.
    #[gpui::test]
    fn settings_over_a_watched_share_watches_nothing(cx: &mut TestAppContext) {
        let (app, _shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        send(vcx, Some(2));
        wait(vcx, 2100);
        assert_eq!(told(vcx), [BOB_DEVICE].into());
        app.update_in(vcx, |a, window, cx| {
            a.open_route(&Route::Settings(None), window, cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        send(vcx, Some(3));
        wait(vcx, 2100);
        assert!(told(vcx).is_empty(), "in Settings, nothing is watched");
    }

    // ---- Fix round 4: the full-screen meter over its caption; late slots under the call's check -----------------------

    fn same(c: gpui::Hsla, d: gpui::Hsla) -> bool {
        (c.h - d.h).abs() < 0.01 && (c.s - d.s).abs() < 0.01 && (c.l - d.l).abs() < 0.01
    }

    /// `(bars, bars under a scrim)`: the meter's bars (`--ok` quads) over a caption's scrim, and those painted before it.
    fn meter_against_scrim(vcx: &mut VisualTestContext) -> (usize, usize) {
        let quads = vcx.update(|window, _| window.painted_quads());
        let solid = |q: &gpui::Quad| q.background.as_solid();
        let scrims: Vec<_> = quads
            .iter()
            .filter(|q| {
                solid(q).is_some_and(|c| {
                    same(c, dilla_desktop_ui::tokens::color::SCRIM_TILE) && c.a > 0.5
                })
            })
            .collect();
        let bars: Vec<_> = quads
            .iter()
            .filter(|q| {
                solid(q).is_some_and(|c| same(c, dilla_desktop_ui::tokens::color::OK) && c.a > 0.0)
            })
            .filter(|q| scrims.iter().any(|s| s.bounds.intersects(&q.bounds)))
            .collect();
        let under = bars
            .iter()
            .filter(|b| {
                scrims
                    .iter()
                    .any(|s| s.bounds.intersects(&b.bounds) && s.order > b.order)
            })
            .count();
        (bars.len(), under)
    }

    /// Bob speaking in the full-screen view: his meter paints over the caption's scrim on a full draw and on the frames
    /// that redraw the layer alone (the meter's own).
    #[gpui::test]
    fn the_full_screen_meter_stays_above_its_caption(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, in_a_call(), None);
        for _ in 0..100 {
            animation_frame(vcx, 0);
        }
        let mut s = in_a_call();
        s.voice.speaking.insert(BOB_DEVICE);
        shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s), cx));
        vcx.run_until_parked();
        let key = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: false,
        };
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(key, window, cx));
        vcx.run_until_parked();
        for _ in 0..100 {
            animation_frame(vcx, 0);
        }
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let (bars, under) = meter_against_scrim(vcx);
        assert!(bars > 0, "the meter is drawn over the caption");
        assert_eq!(under, 0, "a full draw: the meter over the scrim");
        for n in 0..6 {
            let before = app_renders(&app, &shell, vcx);
            animation_frame(vcx, 0);
            let after = app_renders(&app, &shell, vcx);
            assert_eq!(after[5], before[5], "frame {n} redraws the layer alone");
            assert!(after[6] > before[6], "frame {n} redraws the layer");
            let (bars, under) = meter_against_scrim(vcx);
            assert!(bars > 0, "frame {n}: the meter is drawn");
            assert_eq!(under, 0, "frame {n}: the meter over the scrim");
        }
    }

    /// The full-screen picture, a late slot: it goes when its device is no longer verified, when the call pauses, and
    /// off the shell.
    #[gpui::test]
    fn a_full_screen_picture_goes_when_it_may_not_be_shown(cx: &mut TestAppContext) {
        let key = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: true,
        };
        let late = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                layer::late_slots(voice::wid(window), layer::late::FULL_SCREEN, cx)
            })
        };
        for (label, change) in [
            (
                "unverified",
                (|s: &mut AppState| s.voice.verified_peers.clear()) as fn(&mut AppState),
            ),
            ("the call paused", |s: &mut AppState| {
                s.voice.call.error = Some("E_HELD".into())
            }),
        ] {
            let (_app, _shell, vcx) = open_app(cx, in_a_call(), None);
            send(vcx, Some(1));
            vcx.update(|window, cx| voice::toggle_tile_fullscreen(key.clone(), window, cx));
            vcx.run_until_parked();
            send(vcx, Some(2));
            assert_eq!(
                late(vcx),
                1,
                "{label}: the picture is the layer's late slot"
            );
            let mut s = in_a_call();
            change(&mut s);
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx).state = Arc::new(s);
            });
            send(vcx, Some(3));
            assert_eq!(late(vcx), 0, "{label}: the picture went");
        }
        let (app, _shell, vcx) = open_app(cx, in_a_call(), None);
        send(vcx, Some(1));
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(key.clone(), window, cx));
        vcx.run_until_parked();
        send(vcx, Some(2));
        assert_eq!(late(vcx), 1, "the picture is the layer's late slot");
        app.update_in(vcx, |a, window, cx| {
            a.open_route(&Route::Settings(None), window, cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(late(vcx), 0, "off the shell, the picture went");
    }

    /// "Your share"'s thumbnail, a late slot: it goes when the call pauses, and off the shell.
    #[gpui::test]
    fn your_shares_thumbnail_goes_when_it_may_not_be_shown(cx: &mut TestAppContext) {
        let shared = || {
            let mut s = in_a_call();
            s.voice.share.screen = true;
            s
        };
        let own = |vcx: &mut VisualTestContext, n: u64| {
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx).set_test_local_videos(
                    [(dilla_media::ShareKind::Screen, frame(n))]
                        .into_iter()
                        .collect(),
                )
            });
            vcx.run_until_parked();
        };
        let thumbs = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                layer::late_slots(voice::wid(window), layer::late::YOUR_SHARE, cx)
            })
        };
        let open_share = |vcx: &mut VisualTestContext| {
            own(vcx, 1);
            vcx.update(|window, cx| {
                voice::open_your_share(voice::YourShareAt::Bar, None, window, cx)
            });
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
            own(vcx, 2);
        };
        let (_app, _shell, vcx) = open_app(cx, shared(), None);
        open_share(vcx);
        assert_eq!(thumbs(vcx), 1, "the thumbnail is the layer's");
        let mut s = shared();
        s.voice.call.error = Some("E_HELD".into());
        vcx.update(|window, cx| {
            voice::ui_mut(voice::wid(window), cx).state = Arc::new(s);
        });
        own(vcx, 3);
        assert_eq!(thumbs(vcx), 0, "the call paused: the thumbnail went");
        let (app, _shell, vcx) = open_app(cx, shared(), None);
        open_share(vcx);
        assert_eq!(thumbs(vcx), 1, "the thumbnail is the layer's");
        app.update_in(vcx, |a, window, cx| {
            a.open_route(&Route::Settings(None), window, cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(thumbs(vcx), 0, "off the shell, the thumbnail went");
    }

    /// The stage in the app's window, 1240 px wide, with its aside as it comes: closed.
    fn stage_beside(cx: &mut TestAppContext) -> (Entity<ShellView>, &mut VisualTestContext) {
        let (_, shell, vcx) = open_app(cx, in_a_call(), None);
        vcx.update(|window, _| window.activate_window());
        wide(vcx, 1240.0);
        (shell, vcx)
    }

    fn wide(vcx: &mut VisualTestContext, width: f32) {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::Pixels::from(800.0)));
        redraw(vcx);
    }

    fn redraw(vcx: &mut VisualTestContext) {
        for _ in 0..2 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
    }

    /// The Members button's press, wherever the keyboard is (as a shortcut would do it).
    fn members(shell: &Entity<ShellView>, vcx: &mut VisualTestContext) {
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| s.toggle_aside(AsideKind::Members, window, cx));
        });
        redraw(vcx);
    }

    fn aside_open(vcx: &mut VisualTestContext) -> bool {
        vcx.debug_bounds("members-pane").is_some()
    }

    /// The nodes of a fresh frame: role, name, and whether the keyboard is there.
    fn tree(vcx: &mut VisualTestContext) -> Vec<(gpui::Role, String, bool)> {
        vcx.update(|window, _| window.activate_a11y_for_test());
        redraw(vcx);
        vcx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let nodes = tree.nodes.iter();
            let named = nodes.filter_map(|(id, n)| {
                let name = n.label().or(n.value())?.to_owned();
                Some((n.role(), name, *id == tree.focus))
            });
            named.collect()
        })
    }

    /// What the keyboard is on.
    fn on(vcx: &mut VisualTestContext) -> String {
        let at = tree(vcx).into_iter().find(|(_, _, focused)| *focused);
        at.map(|(_, name, _)| name).unwrap_or_default()
    }

    fn says(vcx: &mut VisualTestContext, text: &str) -> bool {
        tree(vcx).iter().any(|(_, name, _)| name == text)
    }

    /// A key goes down and up: a button acts on the way up.
    fn key(vcx: &mut VisualTestContext, key: &'static str) {
        vcx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).expect("a key");
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        redraw(vcx);
    }

    /// The keyboard is put on the stage's tiles; what it is on.
    fn on_a_tile(vcx: &mut VisualTestContext) -> String {
        let tiles = vcx.update(|window, cx| {
            let tiles = voice::tiles_focus(voice::wid(window), cx).expect("the stage drew");
            window.focus(&tiles, cx);
            tiles
        });
        redraw(vcx);
        assert!(vcx.update(|window, _| tiles.is_focused(window)));
        on(vcx)
    }

    /// The stage's aside is closed at first, and has its own state beside a text channel's.
    #[gpui::test]
    fn the_stage_starts_with_its_aside_closed(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        let general = ChannelId([2; 16]);
        let go = |vcx: &mut VisualTestContext, to: ChannelId| {
            shell.update(vcx, |s, cx| s.select(to, cx));
            redraw(vcx);
            aside_open(vcx)
        };
        assert!(!aside_open(vcx));
        assert!(go(vcx, general), "a text channel's is open at first");
        assert!(!go(vcx, VOICE));
        members(&shell, vcx);
        assert!(aside_open(vcx));
        assert!(go(vcx, general));
        members(&shell, vcx);
        assert!(!aside_open(vcx));
        assert!(go(vcx, VOICE), "as it was left");
        assert!(!go(vcx, general), "as it was left");
    }

    /// The list takes the keyboard on the row it was last on, and closing gives it back.
    #[gpui::test]
    fn members_opens_beside_the_stage_and_gives_the_focus_back(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        let tile = on_a_tile(vcx);
        members(&shell, vcx);
        let first = on(vcx);
        assert!(first.starts_with("Person 0"), "{first}");
        key(vcx, "down");
        let second = on(vcx);
        assert!(second.starts_with("Person 1"), "{second}");
        members(&shell, vcx);
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), tile);
        members(&shell, vcx);
        assert_eq!(on(vcx), second, "the row it was last on");
        // The close button in the head does the same.
        let pane = vcx.debug_bounds("members-pane").expect("the pane");
        let close =
            pane.top_right() + gpui::point(gpui::Pixels::from(-24.0), gpui::Pixels::from(22.0));
        vcx.simulate_click(close, gpui::Modifiers::none());
        redraw(vcx);
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), tile);
        // What had the keyboard is gone: the button.
        let gone = vcx.update(|window, cx| {
            let gone = cx.focus_handle();
            window.focus(&gone, cx);
            gone
        });
        members(&shell, vcx);
        assert_eq!(on(vcx), second);
        members(&shell, vcx);
        assert_eq!(on(vcx), "Members");
        drop(gone);
    }

    /// The mouse on the button moves the keyboard there first; it still goes back to what had it before.
    #[gpui::test]
    fn the_buttons_press_gives_the_keyboard_back_too(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        let tile = on_a_tile(vcx);
        let press = |vcx: &mut VisualTestContext| {
            let button = vcx.debug_bounds("header-members").expect("the button");
            vcx.simulate_click(button.center(), gpui::Modifiers::none());
            redraw(vcx);
        };
        press(vcx);
        let first = on(vcx);
        assert!(first.starts_with("Person 0"), "{first}");
        press(vcx);
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), tile);
        // From the button itself, by a key: back to the button.
        press(vcx);
        key(vcx, "escape");
        assert_eq!(on(vcx), "Members");
        key(vcx, "enter");
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), "Members");
        key(vcx, "enter");
        assert!(aside_open(vcx));
        press(vcx);
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), "Members");
        // A press that was let go beside the button opened nothing, and is forgotten.
        on_a_tile(vcx);
        let button = vcx.debug_bounds("header-members").expect("the button");
        let none = gpui::Modifiers::none();
        vcx.simulate_mouse_down(button.center(), gpui::MouseButton::Left, none);
        let beside =
            button.center() + gpui::point(gpui::Pixels::from(0.0), gpui::Pixels::from(200.0));
        vcx.simulate_mouse_up(beside, gpui::MouseButton::Left, none);
        assert!(!aside_open(vcx));
        for _ in 0..2 {
            vcx.update(|window, cx| window.focus_next(cx));
        }
        redraw(vcx);
        let next = on(vcx);
        assert!(next != tile && next != "Members", "{next}");
        members(&shell, vcx);
        members(&shell, vcx);
        assert_eq!(on(vcx), next);
    }

    /// `s` with all that a text channel's list waits for: who is there, and who can see the channel.
    fn listed(mut s: AppState) -> AppState {
        let everyone = [0x50; 16];
        // A read names everybody who is a member: here all of them offline.
        let off = dilla_client::state::members::Presence::Offline;
        let offline = s.members[&COMMUNITY].iter().map(|m| (m.user_id, off));
        s.people.presence.insert(COMMUNITY, offline.collect());
        s.roles.roles.insert(
            COMMUNITY,
            vec![RoleSummary {
                id: everyone,
                name: "@everyone".to_owned(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow: VIEW_CHANNEL,
                deny: 0,
                members: 0,
            }],
        );
        let access = CommunityAccess {
            loaded: true,
            everyone_id: Some(everyone),
            ..CommunityAccess::default()
        };
        s.roles.access.insert(COMMUNITY, access);
        s.roles.overwrites.insert(COMMUNITY, Default::default());
        s
    }

    /// `s` with nobody read of the server's people.
    fn unread(mut s: AppState) -> AppState {
        s.members.clear();
        s
    }

    fn become_of(shell: &Entity<ShellView>, s: AppState, vcx: &mut VisualTestContext) {
        shell.update(vcx, |shell, cx| shell.set_state(Arc::new(s), cx));
        redraw(vcx);
    }

    /// The list with the keyboard loses all its people, in the whole app, in a call and outside one: the keyboard stays
    /// in the pane on something that is drawn, Tab goes on from there, and it is on a row when they are back.
    #[gpui::test]
    fn a_list_that_empties_keeps_the_keyboard(cx: &mut TestAppContext) {
        let general = ChannelId([2; 16]);
        let inside = || listed(in_a_call());
        let outside = || {
            let mut s = listed(in_a_call());
            s.voice = Default::default();
            s
        };
        for (world, channel) in [
            (inside as fn() -> AppState, general),
            (outside, general),
            // In a call the list beside its stage always has the people of the call.
            (outside, VOICE),
        ] {
            let (_, shell, vcx) = open_app(cx, world(), None);
            vcx.update(|window, _| window.activate_window());
            wide(vcx, 1240.0);
            if channel == VOICE {
                members(&shell, vcx);
            } else {
                shell.update(vcx, |s, cx| s.select(channel, cx));
                vcx.update(|window, cx| {
                    crate::screens::members::take_focus(voice::wid(window), channel, cx);
                });
                redraw(vcx);
            }
            assert!(on(vcx).starts_with("Person 0"), "{}", on(vcx));
            become_of(&shell, unread(world()), vcx);
            assert_eq!(on(vcx), t("members.loading"));
            become_of(&shell, world(), vcx);
            assert!(on(vcx).starts_with("Person 0"), "{}", on(vcx));
            key(vcx, "down");
            assert!(on(vcx).starts_with("Person 1"), "{}", on(vcx));
            // Whoever goes on with Tab meanwhile is left there.
            become_of(&shell, unread(world()), vcx);
            key(vcx, "shift-tab");
            assert_eq!(on(vcx), t("members.close"));
            become_of(&shell, world(), vcx);
            assert_eq!(on(vcx), t("members.close"));
            key(vcx, "tab");
            assert!(on(vcx).starts_with("Person 0"), "{}", on(vcx));
        }
    }

    /// The list beside a stage was to have the keyboard, and another channel's list is drawn instead: that one leaves the
    /// keyboard where it is.
    #[gpui::test]
    fn the_wish_for_the_keyboard_goes_with_its_list(cx: &mut TestAppContext) {
        let general = ChannelId([2; 16]);
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, listed(in_a_call()), vcx);
        on_a_tile(vcx);
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.toggle_aside(AsideKind::Members, window, cx);
                s.select(general, cx);
            });
        });
        redraw(vcx);
        let rows = tree(vcx);
        let rows = rows.iter().filter(|(_, n, _)| n.starts_with("Person "));
        assert!(rows.count() >= 2, "the text channel's list is there");
        assert!(!on(vcx).starts_with("Person "), "{}", on(vcx));
        // Opened while nobody is read, and closed again.
        let (shell, vcx) = stage_beside(cx);
        let mut nobody = unread(in_a_call());
        nobody.voice = Default::default();
        become_of(&shell, nobody, vcx);
        for _ in 0..2 {
            vcx.update(|window, cx| window.focus_next(cx));
        }
        let before = on(vcx);
        members(&shell, vcx);
        assert_eq!(on(vcx), t("members.loading"));
        members(&shell, vcx);
        assert_eq!(on(vcx), before);
        shell.update(vcx, |s, cx| s.select(general, cx));
        become_of(&shell, listed(in_a_call()), vcx);
        assert_eq!(on(vcx), before);
    }

    /// The mouse closes the list while the keyboard is elsewhere, by the title bar's button or the one in the list's
    /// head: the keyboard stays where it is.
    #[gpui::test]
    fn closing_by_the_mouse_leaves_the_keyboard_elsewhere(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        for by_head in [false, true] {
            // Opened from another control than the tile that has the keyboard at the press.
            on_a_tile(vcx);
            for _ in 0..2 {
                vcx.update(|window, cx| window.focus_next(cx));
            }
            redraw(vcx);
            let from = on(vcx);
            members(&shell, vcx);
            let tile = on_a_tile(vcx);
            assert_ne!(from, tile);
            let at = if by_head {
                let pane = vcx.debug_bounds("members-pane").expect("the pane");
                pane.top_right() + gpui::point(gpui::Pixels::from(-24.0), gpui::Pixels::from(22.0))
            } else {
                vcx.debug_bounds("header-members")
                    .expect("the button")
                    .center()
            };
            vcx.simulate_click(at, gpui::Modifiers::none());
            redraw(vcx);
            assert!(!aside_open(vcx));
            assert_eq!(on(vcx), tile, "by the head's button: {by_head}");
        }
    }

    /// A window that gets narrow closes the stage's aside once, and says so; one opened there stays.
    #[gpui::test]
    fn under_1024_the_aside_closes_itself_once(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        on_a_tile(vcx);
        members(&shell, vcx);
        assert!(!says(vcx, "Members closed"));
        wide(vcx, 1000.0);
        assert!(!aside_open(vcx));
        assert!(says(vcx, "Members closed"));
        assert_eq!(on(vcx), "Members");
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        members(&shell, vcx);
        assert!(aside_open(vcx), "opened by hand");
        wide(vcx, 950.0);
        assert!(aside_open(vcx));
        assert!(!says(vcx, "Members closed"), "said once");
        wide(vcx, 1100.0);
        assert!(aside_open(vcx));
        wide(vcx, 1000.0);
        assert!(!aside_open(vcx), "once per crossing");
    }

    /// The close waits for a question that is open in the list.
    #[gpui::test]
    fn a_narrow_window_does_not_close_an_open_question(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        members(&shell, vcx);
        let ask = |vcx: &mut VisualTestContext, on: bool| {
            vcx.update(|window, cx| {
                let target = on.then_some((COMMUNITY, BOB));
                crate::screens::members::ask_for_tests(voice::wid(window), target, cx);
            });
        };
        ask(vcx, true);
        wide(vcx, 1000.0);
        assert!(aside_open(vcx), "a question is open");
        ask(vcx, false);
        redraw(vcx);
        assert!(!aside_open(vcx));
        assert!(says(vcx, "Members closed"));
    }

    const UPSTAIRS: ChannelId = ChannelId([10; 16]);

    /// The viewer owns the server of the call, and there is another voice channel.
    fn moderated_call() -> AppState {
        let mut s = listed(in_a_call());
        let access = s.roles.access.get_mut(&COMMUNITY).expect("listed");
        *access = CommunityAccess {
            top: u32::MAX,
            owner: true,
            kick_members: true,
            ban_members: true,
            moderate_members: true,
            manage_roles: true,
            mute_members: true,
            move_members: true,
            ..access.clone()
        };
        let mut upstairs = s.channel(VOICE).expect("the voice channel").clone();
        upstairs.id = UPSTAIRS;
        upstairs.name = "Upstairs".into();
        s.channels.push(upstairs);
        s
    }

    /// The sidebar says how many are online as the member list beside it does, and nothing where that is not known.
    #[gpui::test]
    fn the_sidebar_and_the_list_agree(cx: &mut TestAppContext) {
        use dilla_client::state::ConnectionStatus;
        use dilla_client::state::members::Presence;
        let (shell, vcx) = stage_beside(cx);
        let mut s = moderated_call();
        s.connection.status = ConnectionStatus::Online;
        let crowd = s.members.get_mut(&COMMUNITY).expect("members");
        for i in 2..9u8 {
            let mut m = crowd[1].clone();
            m.user_id = UserId([i; 16]);
            m.display = format!("Person {i}");
            m.kind = u8::from(i == 8);
            crowd.push(m);
        }
        let there = |n: u8| match n {
            5 => Presence::Idle,
            6 => Presence::Dnd,
            7 => Presence::Offline,
            _ => Presence::Online,
        };
        let read = (0..9u8).map(|n| (UserId([n; 16]), there(n)));
        s.people.presence.insert(COMMUNITY, read.collect());
        become_of(&shell, s.clone(), vcx);
        members(&shell, vcx);
        // The rows of people who are there, as they are read out.
        let listed = |vcx: &mut VisualTestContext| {
            let words = [", online", ", idle", ", do not disturb"];
            let said = tree(vcx).into_iter().map(|(_, name, _)| name);
            let there = said.filter(|name| words.iter().any(|w| name.contains(w)));
            let people: std::collections::BTreeSet<String> = there
                .filter(|name| name.starts_with("Person ") && !name.starts_with("Person 8"))
                .collect();
            people.len()
        };
        assert_eq!(listed(vcx), 7);
        assert!(vcx.debug_bounds("7 online").is_some());
        // Someone goes.
        let read = s.people.presence.get_mut(&COMMUNITY).expect("read");
        read.insert(UserId([4; 16]), Presence::Offline);
        become_of(&shell, s.clone(), vcx);
        assert_eq!(listed(vcx), 6);
        assert!(vcx.debug_bounds("6 online").is_some());
        // Not connected, and not read: no number, and no other in its place.
        let mut off = s.clone();
        off.connection.status = ConnectionStatus::Connecting;
        let there = s.clone();
        let mut unread = s;
        unread.people.presence.clear();
        // From before the last ready.
        let mut stale = there;
        stale.connection.readies += 1;
        for state in [off, unread, stale] {
            become_of(&shell, state, vcx);
            for n in ["0 online", "1 online", "6 online"] {
                assert!(vcx.debug_bounds(n).is_none(), "{n}");
            }
        }
    }

    /// Opening a server asks who is there, once: the member list and the next draws share that read.
    #[gpui::test]
    fn an_open_server_asks_once_who_is_there(cx: &mut TestAppContext) {
        use crate::screens::members::FailingReads;
        use dilla_client::state::ConnectionStatus;
        cx.update(|cx| cx.set_global(FailingReads::default()));
        let (shell, vcx) = stage_beside(cx);
        let asked = |vcx: &mut VisualTestContext| {
            redraw(vcx);
            vcx.update(|_, cx| cx.global::<FailingReads>().0)
        };
        let mut s = moderated_call();
        s.connection.status = ConnectionStatus::Connecting;
        become_of(&shell, s.clone(), vcx);
        assert_eq!(asked(vcx), 0, "not connected");
        s.connection.status = ConnectionStatus::Online;
        become_of(&shell, s.clone(), vcx);
        assert_eq!(asked(vcx), 1);
        members(&shell, vcx);
        assert_eq!(asked(vcx), 1, "the list shares it");
        members(&shell, vcx);
        // Nobody says whether somebody who joins is online: it is asked anew, with the list closed.
        let crowd = s.members.get_mut(&COMMUNITY).expect("members");
        let mut new = crowd[1].clone();
        new.user_id = UserId([90; 16]);
        crowd.push(new);
        become_of(&shell, s.clone(), vcx);
        assert_eq!(asked(vcx), 2, "somebody joined");
        s.connection.readies += 1;
        become_of(&shell, s.clone(), vcx);
        assert_eq!(asked(vcx), 3, "a new connection");
        // Left and joined again, with the same people in it.
        let mut left = s.clone();
        left.communities.clear();
        become_of(&shell, left, vcx);
        assert_eq!(asked(vcx), 3);
        become_of(&shell, s, vcx);
        assert_eq!(asked(vcx), 4, "joined again");
    }

    /// Home asks who is there of the people in its list, in as few servers as they are in, once.
    #[gpui::test]
    fn home_asks_once_for_the_people_in_its_list(cx: &mut TestAppContext) {
        use crate::screens::members::{FailingReads, asked_for_tests};
        use dilla_client::state::ConnectionStatus;
        use dilla_client::state::members::Presence as Wire;
        cx.update(|cx| cx.set_global(FailingReads::default()));
        let mut s = in_a_dm_call();
        s.connection.status = ConnectionStatus::Online;
        let [ann, cy, someone] = [80, 81, 82].map(|n| UserId([n; 16]));
        let list = s.dms.list.as_mut().expect("a list");
        for (n, other) in [ann, cy].into_iter().enumerate() {
            let mut dm = list[0].clone();
            dm.id = ChannelId([80 + n as u8; 16]);
            dm.members = vec![ME, other];
            list.push(dm);
        }
        let (of, server) = (s.members[&COMMUNITY][1].clone(), s.communities[0].clone());
        let servers = [60, 61, 62, 63].map(|n| CommunityId([n; 16]));
        // Bob is in the first server of all, and nobody else of the list.
        for (id, people) in
            servers
                .into_iter()
                .zip([vec![cy], vec![someone], vec![ann, cy, someone], vec![ann]])
        {
            s.communities.push(dilla_client::state::Community {
                id,
                ..server.clone()
            });
            let member = |user_id| dilla_client::state::members::Member {
                user_id,
                ..of.clone()
            };
            s.members
                .insert(id, people.into_iter().map(member).collect());
        }
        let (_, shell, vcx) = open_app(cx, s.clone(), Some(Route::Dms));
        redraw(vcx);
        let asked = |vcx: &mut VisualTestContext| {
            redraw(vcx);
            vcx.update(|window, cx| {
                let n = cx.global::<FailingReads>().0;
                (asked_for_tests(voice::wid(window), cx), n)
            })
        };
        let few = [COMMUNITY, servers[2]].into_iter().collect();
        assert_eq!(asked(vcx), (few, 2));
        // Ready again, with Home open and no member list: it is asked anew, and the answers are shown.
        let known = |s: &AppState| crate::screens::dms::home::presence_anywhere(s, cy);
        s.people
            .presence
            .insert(servers[2], [(cy, Wire::Online)].into());
        assert_eq!(known(&s), Some(Wire::Online));
        s.connection.readies += 1;
        become_of(&shell, s.clone(), vcx);
        assert_eq!(known(&s), None);
        assert_eq!(asked(vcx).1, 4, "a new connection");
        s.people
            .presence_ready
            .insert(servers[2], s.connection.readies);
        assert_eq!(known(&s), Some(Wire::Online));
        become_of(&shell, s, vcx);
        assert_eq!(asked(vcx).1, 4);
    }

    /// How many are in a channel stands in one column, in the call one is in and in the others.
    #[gpui::test]
    fn the_voice_counts_stand_in_one_column(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        let mut s = moderated_call();
        let someone = VoiceParticipant {
            user_id: UserId([90; 16]),
            device_id: DeviceId([120; 16]),
            flags: flags::IN_CALL,
            own: false,
        };
        s.voice.place(UPSTAIRS, Some([77; 16]), vec![someone]);
        become_of(&shell, s, vcx);
        let right =
            |vcx: &mut VisualTestContext, id: &'static str| vcx.debug_bounds(id).expect(id).right();
        let own = right(vcx, "channel-Lounge-count");
        assert_eq!(right(vcx, "channel-Upstairs-count"), own);
        // And is read out with the row.
        let names: Vec<String> = tree(vcx).into_iter().map(|(_, name, _)| name).collect();
        assert!(
            names.iter().any(|n| n == "Upstairs, 1 in voice"),
            "{names:?}"
        );
        // The join stands over it, not beside it.
        let join = vcx.debug_bounds("voice-join-Upstairs").expect("the join");
        assert!(join.left() < own && own <= join.right());
    }

    fn right_click(at: gpui::Point<gpui::Pixels>, vcx: &mut VisualTestContext) {
        vcx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Right,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        redraw(vcx);
    }

    fn press_item(id: &'static str, vcx: &mut VisualTestContext) {
        let item = vcx.debug_bounds(id).expect(id);
        vcx.simulate_click(item.center(), gpui::Modifiers::none());
        redraw(vcx);
    }

    /// Where Bob's tile is, not his screen's.
    fn bobs_tile(vcx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
        let key = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: false,
        };
        let bounds = vcx.update(|window, cx| {
            let ui = voice::ui_mut(voice::wid(window), cx);
            ui.menu.bounds.borrow().get(&key).copied()
        });
        bounds.expect("Bob's tile was laid out").center()
    }

    fn dialogs(vcx: &mut VisualTestContext) -> usize {
        let dialog =
            |role: &gpui::Role| matches!(role, gpui::Role::Dialog | gpui::Role::AlertDialog);
        tree(vcx).iter().filter(|(r, _, _)| dialog(r)).count()
    }

    /// Kick from a tile asks its question though the member list was never drawn; the question takes the keyboard, and
    /// Escape gives it back to the tile.
    #[gpui::test]
    fn a_moderation_question_opens_from_a_tile_with_the_pane_closed(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        assert!(!aside_open(vcx));
        let tile = bobs_tile(vcx);
        right_click(tile, vcx);
        press_item("menu-item-kick", vcx);
        assert_eq!(dialogs(vcx), 1);
        let first = on(vcx);
        assert!(
            !first.is_empty() && !first.starts_with("Person 1"),
            "{first}"
        );
        key(vcx, "escape");
        assert_eq!(dialogs(vcx), 0);
        assert!(on(vcx).starts_with("Person 1"), "{}", on(vcx));
        // Edit roles is a question too.
        right_click(tile, vcx);
        press_item("menu-item-roles", vcx);
        assert_eq!(dialogs(vcx), 1);
    }

    /// A member's row beside the stage has the menu of their tile, with their volume and the rooms to move them to.
    #[gpui::test]
    fn a_row_beside_the_stage_has_the_menu_of_the_tile(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        members(&shell, vcx);
        let items = |vcx: &mut VisualTestContext| {
            assert!(vcx.debug_bounds("voice-person-menu-volume").is_some());
            let all = tree(vcx).into_iter();
            let item = |role: &gpui::Role| {
                matches!(role, gpui::Role::MenuItem | gpui::Role::MenuItemCheckBox)
            };
            all.filter(|(r, _, _)| item(r))
                .map(|(_, name, _)| name)
                .collect::<Vec<_>>()
        };
        let tile = bobs_tile(vcx);
        right_click(tile, vcx);
        let of_tile = items(vcx);
        key(vcx, "escape");
        let row: &'static str = Box::leak(format!("member-row-{}", BOB.hex()).into_boxed_str());
        let row = vcx.debug_bounds(row).expect("Bob's row").center();
        right_click(row, vcx);
        assert_eq!(items(vcx), of_tile);
        assert!(of_tile.len() > 10, "{of_tile:?}");
        let to: &'static str =
            Box::leak(format!("menu-item-mod-move:{}", UPSTAIRS.hex()).into_boxed_str());
        press_item(to, vcx);
        assert!(vcx.debug_bounds(to).is_none(), "chosen: the menu closes");
        // Profile opens the list's card, and the keyboard is in it.
        right_click(row, vcx);
        press_item("menu-item-profile", vcx);
        assert!(vcx.debug_bounds("members-profile-card").is_some());
        let in_card = vcx.update(|window, cx| {
            let card = crate::screens::members::card_focus_for_tests(voice::wid(window), cx);
            card.is_some_and(|(_, items)| items[0].is_focused(window))
        });
        assert!(in_card, "on its first button");
        key(vcx, "escape");
        assert!(vcx.debug_bounds("members-profile-card").is_none());
        assert!(aside_open(vcx), "Escape closed the card alone");
        assert!(on(vcx).starts_with("Person 1"), "{}", on(vcx));
    }

    /// `moderated_call`, without Bob in the call.
    fn bob_left() -> AppState {
        let mut s = moderated_call();
        let mut there = s.voice.participants(VOICE).to_vec();
        there.retain(|p| p.user_id != BOB);
        s.voice.place(VOICE, Some(VOICE.0), there);
        s
    }

    /// The menu of Bob's row beside the stage, open; the list shows him in the call or not.
    fn menu_of_bobs_row(vcx: &mut VisualTestContext) {
        let row: &'static str = Box::leak(format!("member-row-{}", BOB.hex()).into_boxed_str());
        let row = vcx.debug_bounds(row).expect("Bob's row").center();
        right_click(row, vcx);
    }

    /// Down to the item `name` of an open menu.
    fn down_to(name: &str, vcx: &mut VisualTestContext) {
        for _ in 0..20 {
            if on(vcx) == name {
                return;
            }
            key(vcx, "down");
        }
        panic!("no item {name}");
    }

    /// The keyboard is on Warn as the person joins the call and gets Server mute before it: Enter still warns.
    #[gpui::test]
    fn an_item_keeps_the_keyboard_when_others_come_before_it(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, bob_left(), vcx);
        members(&shell, vcx);
        menu_of_bobs_row(vcx);
        assert!(vcx.debug_bounds("menu-item-server-mute").is_none());
        down_to("Warn member", vcx);
        become_of(&shell, moderated_call(), vcx);
        assert!(vcx.debug_bounds("menu-item-server-mute").is_some());
        assert_eq!(on(vcx), "Warn member");
        key(vcx, "enter");
        assert_eq!(dialogs(vcx), 1);
        assert!(says(vcx, "Warn Person 1 in Midgard"), "{:?}", tree(vcx));
    }

    /// The keyboard is on Disconnect as the person leaves: it stands on no item, and Enter does nothing until an arrow
    /// moves it to one.
    #[gpui::test]
    fn an_item_that_goes_leaves_the_keyboard_on_none(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        members(&shell, vcx);
        let before = on(vcx);
        assert!(before.starts_with("Person 0"), "{before}");
        menu_of_bobs_row(vcx);
        key(vcx, "escape");
        assert_eq!(on(vcx), before, "Escape gives it back");
        menu_of_bobs_row(vcx);
        down_to("Disconnect", vcx);
        become_of(&shell, bob_left(), vcx);
        assert!(vcx.debug_bounds("menu-item-disconnect").is_none());
        assert_eq!(on(vcx), "actions for Person 1", "the menu itself");
        for enter in ["enter", "space"] {
            key(vcx, enter);
            assert_eq!(dialogs(vcx), 0);
            assert!(vcx.debug_bounds("menu-item-warn").is_some(), "still open");
        }
        key(vcx, "down");
        assert_eq!(on(vcx), "Profile");
        // The same for the volume, which goes with the call.
        become_of(&shell, moderated_call(), vcx);
        key(vcx, "up");
        assert_eq!(on(vcx), "User volume");
        become_of(&shell, bob_left(), vcx);
        assert_eq!(on(vcx), "actions for Person 1");
        key(vcx, "escape");
        assert!(vcx.debug_bounds("menu-item-warn").is_none());
        assert_eq!(on(vcx), before);
    }

    /// The volume is a stop of the menu: up from the first item, left and right change it, down leaves it.
    #[gpui::test]
    fn the_menus_volume_is_reached_with_the_arrows(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        let tile = bobs_tile(vcx);
        right_click(tile, vcx);
        assert_eq!(on(vcx), "Profile", "it opens on its first item");
        let value = |vcx: &mut VisualTestContext| {
            vcx.update(|window, _| {
                let tree = window.a11y_tree_update().expect("a tree");
                let node = tree.nodes.iter().find(|(id, _)| *id == tree.focus);
                let (_, node) = node.expect("the focus");
                assert_eq!(node.role(), gpui::Role::Slider);
                node.numeric_value().expect("a value")
            })
        };
        key(vcx, "up");
        assert_eq!(on(vcx), "User volume");
        assert_eq!(value(vcx), 100.0);
        for (pressed, now) in [
            ("left", 99.0),
            ("right", 100.0),
            ("right", 101.0),
            ("pageup", 111.0),
            ("pagedown", 101.0),
            ("home", 0.0),
            ("end", 200.0),
            ("enter", 200.0),
        ] {
            key(vcx, pressed);
            assert_eq!(on(vcx), "User volume", "{pressed}");
            assert_eq!(value(vcx), now, "{pressed}");
        }
        key(vcx, "down");
        assert_eq!(on(vcx), "Profile");
        key(vcx, "up");
        key(vcx, "up");
        assert!(
            on(vcx).starts_with("Ban "),
            "round to the last: {}",
            on(vcx)
        );
    }

    /// A menu whose person is gone is closed, and does not come back with them.
    #[gpui::test]
    fn a_menu_goes_with_its_person(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        let tile = bobs_tile(vcx);
        right_click(tile, vcx);
        assert!(vcx.debug_bounds("menu-item-kick").is_some());
        become_of(&shell, bob_left(), vcx);
        become_of(&shell, moderated_call(), vcx);
        assert!(vcx.debug_bounds("menu-item-kick").is_none(), "a tile's");
        members(&shell, vcx);
        menu_of_bobs_row(vcx);
        assert!(vcx.debug_bounds("menu-item-kick").is_some());
        let mut gone = bob_left();
        let all = gone.members.get_mut(&COMMUNITY).expect("members");
        all.retain(|m| m.user_id != BOB);
        become_of(&shell, gone, vcx);
        become_of(&shell, moderated_call(), vcx);
        assert!(vcx.debug_bounds("menu-item-kick").is_none(), "a row's");
    }

    /// Profile in the sidebar's menu opens the person's card, with no stage and no member list of theirs drawn.
    #[gpui::test]
    fn profile_from_the_sidebar_opens_a_card(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        shell.update(vcx, |s, cx| s.select(UPSTAIRS, cx));
        redraw(vcx);
        let row: &'static str =
            Box::leak(format!("voice-person-row-{}", BOB.hex()).into_boxed_str());
        let row = vcx.debug_bounds(row).expect("Bob's row in the sidebar");
        right_click(row.center(), vcx);
        press_item("menu-item-profile", vcx);
        assert!(vcx.debug_bounds("members-profile-card").is_some());
        let of = vcx
            .update(|window, cx| crate::screens::members::floating_card_of(voice::wid(window), cx));
        assert_eq!(of, Some(BOB));
        // The card's buttons go the menu's way: Edit roles asks, and the card is gone.
        press_item("profile-action-roles", vcx);
        assert!(vcx.debug_bounds("members-profile-card").is_none());
        assert_eq!(dialogs(vcx), 1);
    }

    /// Ctrl+Shift+P shows and hides the members beside a stage and in a text channel: the list takes the keyboard, and
    /// closing gives it back. A held press acts once. Nothing while a question is open, nor outside a server.
    #[gpui::test]
    fn ctrl_shift_p_opens_and_closes_members(cx: &mut TestAppContext) {
        let press = |vcx: &mut VisualTestContext| key(vcx, "ctrl-shift-p");
        let (_, shell, vcx) = open_app(cx, moderated_call(), None);
        vcx.update(|window, _| window.activate_window());
        wide(vcx, 1240.0);
        let tile = on_a_tile(vcx);
        press(vcx);
        assert!(aside_open(vcx));
        assert!(on(vcx).starts_with("Person "), "{}", on(vcx));
        press(vcx);
        assert!(!aside_open(vcx));
        assert_eq!(on(vcx), tile);
        // A key held down repeats its press.
        for _ in 0..4 {
            vcx.simulate_keystrokes("ctrl-shift-p");
        }
        redraw(vcx);
        assert!(aside_open(vcx), "once");
        key(vcx, "ctrl-shift-p");
        assert!(aside_open(vcx), "the last of the repeats, and the release");
        press(vcx);
        assert!(!aside_open(vcx));
        // A text channel, whose list is open at first, from inside the composer.
        shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
        redraw(vcx);
        assert!(aside_open(vcx));
        let composer = vcx.update(|window, cx| {
            let field = shell.read(cx).composer_focus(cx);
            window.focus(&field, cx);
            field
        });
        redraw(vcx);
        vcx.simulate_input("half a thought");
        press(vcx);
        assert!(!aside_open(vcx));
        assert!(
            vcx.update(|window, _| composer.is_focused(window)),
            "it stays"
        );
        press(vcx);
        assert!(aside_open(vcx));
        assert!(on(vcx).starts_with("Person "), "{}", on(vcx));
        press(vcx);
        assert!(!aside_open(vcx));
        assert!(vcx.update(|window, _| composer.is_focused(window)), "back");
        assert_eq!(
            shell.read_with(vcx, |s, cx| s.composer_value(cx)),
            "half a thought"
        );
        // A question is open.
        let ask = |vcx: &mut VisualTestContext, on: bool| {
            vcx.update(|window, cx| {
                let target = on.then_some((COMMUNITY, BOB));
                crate::screens::members::ask_for_tests(voice::wid(window), target, cx);
            });
            redraw(vcx);
        };
        ask(vcx, true);
        press(vcx);
        assert!(!aside_open(vcx), "a question is open");
        ask(vcx, false);
        press(vcx);
        assert!(aside_open(vcx));
        // Outside a server, and back.
        for route in [Route::Dms, Route::Activity] {
            shell.update(vcx, |s, cx| s.navigate(route, cx));
            redraw(vcx);
            press(vcx);
            shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
            redraw(vcx);
            assert!(aside_open(vcx), "nothing outside a server");
        }
    }

    /// A tile that fills the window hides the list, so the keys do nothing there.
    #[gpui::test]
    fn ctrl_shift_p_does_nothing_in_full_screen(cx: &mut TestAppContext) {
        let (_, vcx) = stage_beside(cx);
        let tile = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: true,
        };
        on_a_tile(vcx);
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile.clone(), window, cx));
        redraw(vcx);
        key(vcx, "ctrl-shift-p");
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile, window, cx));
        redraw(vcx);
        assert!(!aside_open(vcx));
    }

    /// An open menu goes when the list takes the keyboard: a tile's gives it back to the tile first, so hiding the list
    /// comes back there. The list's own menu and card go with the list.
    #[gpui::test]
    fn ctrl_shift_p_closes_an_open_menu(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        become_of(&shell, moderated_call(), vcx);
        on_a_tile(vcx);
        let menu = |vcx: &mut VisualTestContext| vcx.debug_bounds("menu-item-copy").is_some();
        let tile = bobs_tile(vcx);
        right_click(tile, vcx);
        assert!(menu(vcx));
        key(vcx, "ctrl-shift-p");
        assert!(aside_open(vcx) && !menu(vcx));
        assert!(on(vcx).starts_with("Person 0, "), "{}", on(vcx));
        key(vcx, "ctrl-shift-p");
        assert!(!aside_open(vcx) && !menu(vcx));
        assert!(on(vcx).starts_with("Person 1"), "{}", on(vcx));
        // The list's own.
        let before = on_a_tile(vcx);
        for card in [false, true] {
            key(vcx, "ctrl-shift-p");
            menu_of_bobs_row(vcx);
            if card {
                press_item("menu-item-profile", vcx);
                assert!(vcx.debug_bounds("members-profile-card").is_some());
            }
            key(vcx, "ctrl-shift-p");
            assert!(!aside_open(vcx) && !menu(vcx));
            assert!(vcx.debug_bounds("members-profile-card").is_none());
            assert_eq!(on(vcx), before, "card: {card}");
        }
    }

    /// Someone who chose a pane's chord for a voice key has it for that alone.
    #[gpui::test]
    fn a_persons_own_chord_wins_over_members(cx: &mut TestAppContext) {
        an_own_chord_wins(["ctrl-shift-p", "cmd-shift-p"], aside_open, cx);
    }

    /// `chords`: a pane's, and its twin; `open`: whether that pane is.
    fn an_own_chord_wins(
        chords: [&'static str; 2],
        open: fn(&mut VisualTestContext) -> bool,
        cx: &mut TestAppContext,
    ) {
        use voice::keys::{MUTE_HANDLED, ToggleDeafen, VoiceKeys, sync};
        thread_local! {
            static DEAFENED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        let (_, _, vcx) = open_app(cx, in_a_call(), None);
        vcx.update(|window, cx| {
            window.activate_window();
            cx.on_action(|_: &ToggleDeafen, _| DEAFENED.with(|n| n.set(n.get() + 1)));
        });
        wide(vcx, 1240.0);
        on_a_tile(vcx);
        for deafen in [false, true] {
            let chord = || chords[0].to_owned();
            let keys = if deafen {
                VoiceKeys {
                    deafen: chord(),
                    ..VoiceKeys::default()
                }
            } else {
                VoiceKeys {
                    mute: chord(),
                    ..VoiceKeys::default()
                }
            };
            vcx.update(|_, cx| sync(keys, cx));
            MUTE_HANDLED.with(|n| n.set(0));
            DEAFENED.with(|n| n.set(0));
            for (pressed, twin) in [(chords[0], 1), (chords[1], 2)] {
                key(vcx, pressed);
                assert_eq!(
                    MUTE_HANDLED.with(|n| n.get()),
                    if deafen { 0 } else { twin }
                );
                assert_eq!(DEAFENED.with(|n| n.get()), if deafen { twin } else { 0 });
                assert!(!open(vcx));
            }
        }
        // Push to talk: held it opens the microphone, let go it closes it.
        vcx.update(|window, cx| {
            sync(VoiceKeys::default(), cx);
            voice::set_ptt_key(voice::wid(window), Some((chords[0].into(), 0)), cx);
        });
        let sends = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| voice::ptt_sending(voice::wid(window), cx))
        };
        vcx.simulate_keystrokes(chords[0]);
        assert!(sends(vcx));
        assert!(!open(vcx));
        key(vcx, chords[0]);
        assert!(!sends(vcx));
        assert!(!open(vcx));
        // Given up, the keys are the list's again.
        vcx.update(|window, cx| voice::set_ptt_key(voice::wid(window), None, cx));
        key(vcx, chords[0]);
        assert!(open(vcx));
    }

    /// One dialog, wherever it was asked from and whatever else is drawn.
    #[gpui::test]
    fn the_question_is_drawn_once(cx: &mut TestAppContext) {
        let (app, shell, vcx) = open_app(cx, moderated_call(), None);
        vcx.update(|window, _| window.activate_window());
        wide(vcx, 1240.0);
        members(&shell, vcx);
        assert!(aside_open(vcx));
        let ask = |vcx: &mut VisualTestContext, on: bool| {
            vcx.update(|window, cx| {
                let target = on.then_some((COMMUNITY, BOB));
                crate::screens::members::ask_for_tests(voice::wid(window), target, cx);
            });
            redraw(vcx);
        };
        ask(vcx, true);
        assert_eq!(dialogs(vcx), 1, "with the list open");
        ask(vcx, false);
        assert_eq!(dialogs(vcx), 0);
        for section in [ServerSection::Members, ServerSection::Bans] {
            app.update_in(vcx, |a, window, cx| {
                let route = Route::ServerSettings {
                    community: COMMUNITY,
                    section: Some(section),
                };
                a.open_route(&route, window, cx)
            });
            redraw(vcx);
            let before = dialogs(vcx);
            ask(vcx, true);
            assert_eq!(dialogs(vcx), before + 1, "in Server settings");
            ask(vcx, false);
        }
    }

    /// The aside stays when a tile takes the stage, goes while one fills the window, and comes back.
    #[gpui::test]
    fn the_aside_stays_when_a_tile_takes_the_focus_and_goes_in_full_screen(
        cx: &mut TestAppContext,
    ) {
        let (shell, vcx) = stage_beside(cx);
        members(&shell, vcx);
        on_a_tile(vcx);
        key(vcx, "enter");
        assert!(aside_open(vcx));
        let tile = voice::TileKey {
            user: BOB,
            device: BOB_DEVICE,
            screen: true,
        };
        vcx.update(|window, cx| voice::toggle_tile_fullscreen(tile, window, cx));
        redraw(vcx);
        assert!(!aside_open(vcx));
        key(vcx, "escape");
        assert!(aside_open(vcx), "as it was");
    }

    /// Escape in the list goes to its button and leaves the list open; there it does nothing more.
    #[gpui::test]
    fn escape_in_the_stage_s_aside_moves_to_its_button(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        members(&shell, vcx);
        // A card or a menu in the list takes the first one.
        key(vcx, "enter");
        assert!(vcx.debug_bounds("members-profile-card").is_some());
        key(vcx, "escape");
        assert!(vcx.debug_bounds("members-profile-card").is_none());
        assert!(on(vcx).starts_with("Person 0"));
        for _ in 0..2 {
            key(vcx, "escape");
            assert!(aside_open(vcx));
            assert_eq!(on(vcx), "Members");
        }
    }

    /// The aside is a named region, and has its splitter in a window of 1024 px or more.
    #[gpui::test]
    fn the_aside_is_named_and_the_splitter_is_there_from_1024(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        let splitter = "resize the side panel";
        assert!(!says(vcx, splitter));
        members(&shell, vcx);
        assert!(says(vcx, splitter));
        let region = |(role, name, _): &(gpui::Role, String, bool)| {
            *role == gpui::Role::Complementary && name == "members"
        };
        assert!(tree(vcx).iter().any(region));
        wide(vcx, 1024.0);
        assert!(aside_open(vcx) && says(vcx, splitter));
        wide(vcx, 1023.0);
        members(&shell, vcx);
        assert!(aside_open(vcx) && !says(vcx, splitter));
    }

    /// The AFK page has neither the button nor the aside.
    #[gpui::test]
    fn the_afk_page_has_no_members_button(cx: &mut TestAppContext) {
        let (shell, vcx) = stage_beside(cx);
        members(&shell, vcx);
        assert!(vcx.debug_bounds("header-members").is_some());
        let mut s = in_a_call();
        let afk = dilla_client::state::ring::AfkSnapshot {
            channel: Some(VOICE),
            ..Default::default()
        };
        s.ring.afk.insert(COMMUNITY, afk);
        shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s), cx));
        redraw(vcx);
        assert!(vcx.debug_bounds("header-members").is_none());
        assert!(!aside_open(vcx));
    }

    /// Somebody's voice going up and down draws no row of the list again; that they began to speak does.
    #[cfg(feature = "test-hooks")]
    #[gpui::test]
    fn a_talking_call_does_not_redraw_the_list(cx: &mut TestAppContext) {
        use crate::screens::redraws::{Panel, draws};
        let (shell, vcx) = stage_beside(cx);
        members(&shell, vcx);
        let drawn = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| draws(voice::wid(window), Panel::Members, cx))
        };
        let settle = |vcx: &mut VisualTestContext| {
            for _ in 0..100 {
                animation_frame(vcx, 0);
            }
        };
        settle(vcx);
        let quiet = drawn(vcx);
        let mut s = in_a_call();
        s.voice.speaking.insert(BOB_DEVICE);
        shell.update(vcx, |sh, cx| sh.set_state(Arc::new(s), cx));
        vcx.run_until_parked();
        settle(vcx);
        let speaking = drawn(vcx);
        assert!(speaking > quiet, "the row says so");
        for _ in 0..60 {
            animation_frame(vcx, 0);
        }
        assert_eq!(drawn(vcx), speaking);
    }
}
