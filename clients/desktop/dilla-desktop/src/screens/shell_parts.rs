//! The shell's panels as views of their own (smooth video fix round 1, I1): the sidebar (rail, channel or DM list, voice
//! panel, user panel), the conversation (header, log, composer, aside) and the call's stage. The sidebar and the
//! conversation are drawn cached: a frame of the call's video notifies the stage alone ([`super::voice`]'s repaint loop),
//! and the shell's re-render it causes reuses them as they were. They are drawn again when the shell itself changes (its
//! state, a selection, a menu: every notify of the shell, [`Parts::notify`]) or when a view inside them changes.
//!
//! Each part draws through the shell ([`ShellView::render_part`]): the shell keeps its state and its handlers; a part is
//! only the boundary gpui caches at.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Render,
    StyleRefinement, Styled, WeakEntity, Window, div,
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
    /// element id stays its own), drawn uncached: it is what the call's frames repaint.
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
        }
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
            Part::Main => self.main.clone().cached(full).into_any_element(),
            // The stage is drawn whenever it is notified (it is the video's own view, notified per frame).
            Part::Stage => div()
                .size_full()
                .child(self.main.clone())
                .into_any_element(),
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
    use dilla_client::state::voice::{OwnCall, SfuRemote, VoiceParticipant, flags};
    use dilla_client::state::{
        AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, Member,
        UserId,
    };
    use gpui::{TestAppContext, VisualTestContext};

    use crate::screens::shell::{Clock, ShellView};
    use crate::screens::voice;

    const COMMUNITY: CommunityId = CommunityId([1; 16]);
    const VOICE: ChannelId = ChannelId([9; 16]);

    /// A server with a text and a voice channel; the viewer is in the voice channel's call with one other person, who
    /// sends a camera.
    fn in_a_call() -> AppState {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: COMMUNITY,
            name: "Midgard".into(),
            owner: UserId([0; 16]),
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
        s.voice.verified_peers = [DeviceId([101; 16])].into_iter().collect();
        s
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

    /// Smooth video fix round 1, I1: a call's frames redraw its stage and nothing else. 30 frames on the stage draw the
    /// stage 30 times and the cached sidebar and conversation not once; a new state still draws the sidebar again.
    #[gpui::test]
    fn call_frames_redraw_the_stage_alone(cx: &mut TestAppContext) {
        cx.update(crate::install);
        let state = Arc::new(in_a_call());
        let first = state.clone();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                first,
                None,
                Some(VOICE),
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let renders =
            |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.part_renders(cx));
        let key = dilla_media::StreamKey {
            device: DeviceId([101; 16]).hex(),
            kind: dilla_media::ShareKind::Camera,
        };
        let (sidebar, stage) = renders(vcx);
        assert!(stage > 0, "the stage is drawn on the voice channel");
        for n in 1..=30 {
            vcx.update(|window, cx| {
                voice::ui_mut(voice::wid(window), cx)
                    .set_test_videos([(key.clone(), frame(n))].into_iter().collect())
            });
            vcx.run_until_parked();
        }
        let shown = vcx.update(|window, cx| {
            voice::ui_mut(voice::wid(window), cx).drawn_frames_for_tests(&key)
        });
        assert_eq!(shown, Some(30), "the newest frame is on the stage");
        let after = renders(vcx);
        assert_eq!(after.1 - stage, 30, "the stage drew once per frame");
        assert_eq!(after.0, sidebar, "the sidebar was not drawn for a frame");

        // The state changes (a channel renamed): the sidebar draws again.
        let mut renamed = in_a_call();
        renamed.channels[0].name = "lobby".into();
        shell.update(vcx, |s, cx| s.set_state(Arc::new(renamed), cx));
        vcx.run_until_parked();
        assert!(renders(vcx).0 > after.0, "a new state draws the sidebar");
    }
}
