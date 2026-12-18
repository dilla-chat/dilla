//! Seasonal effects, task A3: the real components leave ledges for the effects layer (`dilla_desktop_ui::ledge`).
#![cfg(feature = "automation")]

use std::path::PathBuf;
use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::state::voice::{OwnCall, SfuRemote, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, CommunityId, DeviceId, Member, UserId,
};
use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::screens::voice;
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::ledge::{self, LedgeKind, LedgeRect, LedgeShape};
use dilla_desktop_ui::tokens::radius;
use gpui::{
    Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowId, div, px,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

/// A window drawing the real app from `name`'s fixture, with the ledge store open.
fn app<'a>(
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
fn redraw(vcx: &mut VisualTestContext, app: &Entity<AppView>) {
    vcx.update(|window, cx| {
        cx.notify(app.entity_id());
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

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
        LedgeKind::ServerIcon => shape == Circle || shape == Rounded(radius::XL),
        LedgeKind::MessageAvatar | LedgeKind::MemberAvatar => shape == Circle,
        LedgeKind::ReactionChip => shape == Rounded(radius::ROW),
    }
}

/// The voice panel's host: the sidebar's dock, as `voice.rs`'s tests draw it.
struct DockHost;

impl Render for DockHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div()
            .size_full()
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
        LedgeKind::ServerIcon,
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
