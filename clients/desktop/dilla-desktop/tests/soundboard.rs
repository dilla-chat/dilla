//! Soundboard plan Task 10: the voice panel's soundboard button, its picker, the tiles, the add dialog, and Jonas's tile
//! menu with the remove dialog (interface spec `2026-12-12-soundboard-design.md`).
//!
//! Every state is seeded the way the shipping client publishes it: the call's community and channel, the catalog the
//! client reads from the core (`SoundboardState`), the channel bits the roles area resolves, who plays what and the press
//! notice. The window's soundboard acts on a recorder (`TestSounds`) in place of a client, which answers adds and removes
//! as told. Reduced motion is on: the test clock never moves the entrances.

use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::features::roles::perm;
use dilla_client::features::soundboard::{AddError, AssetId, PlayId, RemoveError};
use dilla_client::state::roles::{CommunityAccess, OverwriteSummary, RoleSummary};
use dilla_client::state::soundboard::{Catalog, PlayNotice, Playing, SoundEntry};
use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};
use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, Member,
    UserId,
};
use dilla_desktop::screens::soundboard::{self as sb, Op, TestSounds};
use dilla_desktop::screens::voice;
use gpui::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, PlatformInput, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowId, div,
};

const VOICE: ChannelId = ChannelId([9; 16]);
const DM: ChannelId = ChannelId([10; 16]);
const GENERAL: ChannelId = ChannelId([11; 16]);
const EVERYONE: [u8; 16] = [3; 16];
const COMMUNITY: CommunityId = CommunityId([1; 16]);
const ME: UserId = UserId([0; 16]);
const OTHER: UserId = UserId([7; 16]);

fn asset(i: u8) -> AssetId {
    AssetId([i; 16])
}

fn entry(i: u8, name: &str, favourite: bool, uploader: UserId) -> SoundEntry {
    SoundEntry {
        asset: asset(i),
        name: name.to_owned(),
        icon: "megaphone".to_owned(),
        duration_ms: 2_000,
        uploader,
        suffix: 0,
        cached: true,
        bad: false,
        favourite,
    }
}

/// Seven sounds, two of them favourites. The tiles: the favourites airhorn (0) and tada (1), then every sound by name:
/// airhorn (2), applause (3), boing (4), crickets (5), drum roll (6), nope (7), tada (8).
fn sounds() -> Vec<SoundEntry> {
    vec![
        entry(1, "airhorn", true, OTHER),
        entry(2, "tada", true, OTHER),
        entry(3, "applause", false, OTHER),
        entry(4, "boing", false, OTHER),
        entry(5, "crickets", false, OTHER),
        entry(6, "drum roll", false, OTHER),
        entry(7, "nope", false, OTHER),
    ]
}

/// This device in a call in Harbour's Lounge, with `entries` in the catalog (complete). `owner`: this account owns
/// Harbour (every permission, Manage sounds included).
fn state(entries: Vec<SoundEntry>, owner: bool) -> AppState {
    let mut s = AppState::default();
    s.account.user_id = Some(ME);
    s.account.device_id = Some(DeviceId([100; 16]));
    s.communities.push(Community {
        id: COMMUNITY,
        name: "Harbour".into(),
        owner: if owner { ME } else { OTHER },
        policy_version: 0,
    });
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
    s.members.insert(
        COMMUNITY,
        vec![Member {
            user_id: ME,
            username: "ada".into(),
            display: "ada".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }],
    );
    s.voice.place(
        VOICE,
        Some(VOICE.0),
        vec![VoiceParticipant {
            user_id: ME,
            device_id: DeviceId([100; 16]),
            flags: flags::IN_CALL,
            own: true,
        }],
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(VOICE),
        community: Some(COMMUNITY),
        call_id: Some(VOICE.0),
        ..OwnCall::default()
    };
    let live_refs = entries.len() as u32;
    s.soundboard.catalogs.insert(
        COMMUNITY,
        Catalog {
            entries,
            complete: true,
            live_refs,
        },
    );
    s
}

/// The sidebar's column: room for the picker above, then the voice panel.
struct Host;

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &dilla_desktop::screens::FocusPrevious, window, cx| {
                window.focus_prev(cx)
            })
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .w(gpui::px(244.0))
                    .flex()
                    .flex_col()
                    .children(voice::dock(|_, _, _| None, window, cx)),
            )
    }
}

struct Rig<'a> {
    vcx: &'a mut VisualTestContext,
    w: WindowId,
    sounds: Rc<TestSounds>,
}

fn rig(cx: &mut TestAppContext, s: AppState) -> Rig<'_> {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| Host);
    let w = vcx.update(|window, _| voice::wid(window));
    let sounds = Rc::new(TestSounds::default());
    let rec = sounds.clone();
    vcx.update(|_, cx| sb::set_test_sounds(w, rec, cx));
    let mut r = Rig { vcx, w, sounds };
    r.put(s);
    r
}

impl Rig<'_> {
    fn put(&mut self, s: AppState) {
        let w = self.w;
        self.vcx.update(|window, cx| {
            voice::sync(w, Arc::new(s), None, cx);
            window.refresh();
        });
        self.vcx.run_until_parked();
    }

    fn redraw(&mut self) {
        self.vcx.update(|window, _| window.refresh());
        self.vcx.run_until_parked();
    }

    fn has(&mut self, id: &'static str) -> bool {
        self.vcx.debug_bounds(id).is_some()
    }

    fn bounds(&mut self, id: &'static str) -> gpui::Bounds<gpui::Pixels> {
        self.vcx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"))
    }

    fn click(&mut self, id: &'static str) {
        let at = self.bounds(id).center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn right_click(&mut self, id: &'static str) {
        let at = self.bounds(id).center();
        self.vcx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.vcx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        self.vcx.run_until_parked();
    }

    fn key_down(&mut self, key: &'static str, is_held: bool) {
        self.vcx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        });
        self.vcx.run_until_parked();
    }

    fn ops(&self) -> Vec<Op> {
        self.sounds.ops.borrow().clone()
    }

    fn open(&mut self) {
        self.click("voice-dock-soundboard");
        assert!(self.has("soundboard-picker"), "the picker opened");
    }

    fn ui<R>(&mut self, f: impl FnOnce(&sb::SoundboardUi) -> R) -> R {
        let w = self.w;
        self.vcx
            .update(|_, cx| f(sb::ui_of(w, cx).expect("the soundboard drew")))
    }

    fn focused(&mut self, pick: impl FnOnce(&sb::Handles) -> Option<gpui::FocusHandle>) -> bool {
        let w = self.w;
        self.vcx
            .update(|window, cx| pick(&sb::handles(w, cx)).is_some_and(|h| h.is_focused(window)))
    }

    fn focus(&mut self, pick: impl FnOnce(&sb::Handles) -> Option<gpui::FocusHandle>) {
        let w = self.w;
        self.vcx.update(|window, cx| {
            let h = pick(&sb::handles(w, cx)).expect("the handle exists");
            h.focus(window, cx);
        });
        self.redraw();
    }

    /// The (name, description, toggled) of every named node of the newest frame.
    fn nodes(&mut self) -> Vec<(String, String, Option<gpui::accesskit::Toggled>)> {
        self.vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.vcx.run_until_parked();
        self.vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window
                .a11y_tree_update()
                .expect("a frame with accessibility on");
            tree.nodes
                .iter()
                .map(|(_, n)| {
                    (
                        n.label().unwrap_or_default().to_owned(),
                        n.description().unwrap_or_default().to_owned(),
                        n.toggled(),
                    )
                })
                .collect()
        })
    }

    fn named(&mut self, name: &str) -> bool {
        self.nodes().iter().any(|(n, _, _)| n == name)
    }

    fn toast(&mut self) -> Option<String> {
        let w = self.w;
        self.vcx.update(|_, cx| {
            dilla_desktop_ui::components::toast::current_in(w, cx).map(|s| s.to_string())
        })
    }

    /// Opens the picker, then the add dialog (this account manages sounds).
    fn open_add(&mut self) {
        self.open();
        self.click("soundboard-add");
        assert!(self.has("add-sound-dialog"), "the add dialog opened");
    }

    fn load(&mut self, name: &str, bytes: Vec<u8>) {
        let w = self.w;
        let name = name.to_owned();
        self.vcx
            .update(|_, cx| sb::add::load_bytes(w, &name, bytes, cx));
        self.vcx.run_until_parked();
        self.redraw();
    }

    fn selection(&mut self) -> (u32, u32) {
        self.ui(|u| {
            let d = u.add.as_ref().expect("the add dialog");
            (d.selection.start_ms, d.selection.end_ms)
        })
    }

    fn set_name(&mut self, name: &str) {
        let w = self.w;
        let name = name.to_owned();
        self.vcx.update(|window, cx| {
            let input = sb::ui_of(w, cx)
                .and_then(|u| u.add.as_ref())
                .map(|d| d.name.clone())
                .expect("the name field");
            input.update(cx, |s, cx| s.set_value(name, window, cx));
        });
        self.redraw();
    }
}

fn tone_ogg() -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/sounds/tone.ogg",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("the 12 s fixture (tests/fixtures/sounds/make.sh)")
}

/// A WAV of `ms` of a 440 Hz tone, 48 kHz mono.
fn tone_wav(ms: u32) -> Vec<u8> {
    let n = (ms * 48) as usize;
    let samples: Vec<i16> = (0..n)
        .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 8_000.0) as i16)
        .collect();
    dilla_client::features::soundboard::clip::canonical_wav(&samples)
}

fn playing(s: &mut AppState, a: AssetId) {
    s.soundboard.playing.insert(
        ME,
        Playing {
            play_id: PlayId([42; 16]),
            asset: a,
            started: Instant::now(),
            duration: Duration::from_secs(2),
        },
    );
}

// ---- the button and the picker ---------------------------------------------------------------------------------------

/// The button is the action row's third, an equal share of it; a press opens the picker 8px above the panel and 8px in
/// from the sidebar's left edge, 380px wide, with the search focused, and reports pressed.
#[gpui::test]
fn the_button_is_third_and_opens_the_picker_with_search_focused(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    let row = r.bounds("voice-dock-actions");
    let (camera, share, sound) = (
        r.bounds("voice-dock-camera"),
        r.bounds("voice-dock-share"),
        r.bounds("voice-dock-soundboard"),
    );
    assert!(camera.right() <= share.left() && share.right() <= sound.left());
    assert_eq!(sound.right(), row.right(), "the soundboard ends the row");
    let (cw, sw) = (f32::from(camera.size.width), f32::from(sound.size.width));
    assert!((cw - sw).abs() <= 1.0, "equal shares: {cw} and {sw}");
    assert!(!r.has("soundboard-picker"));
    assert!(
        r.nodes()
            .iter()
            .any(|(n, _, t)| n == "soundboard" && *t == Some(gpui::accesskit::Toggled::False))
    );

    r.open();
    let dock = r.bounds("voice-dock");
    let picker = r.bounds("soundboard-picker");
    assert_eq!(f32::from(picker.size.width), 380.0);
    assert_eq!(
        f32::from(picker.left() - dock.left()),
        8.0,
        "8px from the left"
    );
    assert_eq!(
        f32::from(dock.top() - picker.bottom()),
        8.0,
        "8px above the panel"
    );
    assert!(r.focused(|h| h.search.clone()), "the search is focused");
    assert!(
        r.nodes()
            .iter()
            .any(|(n, _, t)| n == "soundboard" && *t == Some(gpui::accesskit::Toggled::True)),
        "the button reports pressed"
    );
    // The picker stays open after a press on a tile; the button closes it.
    r.click("soundboard-tile-3");
    assert!(r.has("soundboard-picker"));
    r.click("voice-dock-soundboard");
    assert!(!r.has("soundboard-picker"));
}

/// Deafened, you would not hear what you play: the button is disabled.
#[gpui::test]
fn the_button_is_disabled_while_deafened(cx: &mut TestAppContext) {
    let mut s = state(sounds(), false);
    s.voice.self_deaf = true;
    let mut r = rig(cx, s);
    assert!(r.has("voice-dock-soundboard"));
    r.click("voice-dock-soundboard");
    assert!(!r.has("soundboard-picker"));
    assert!(!r.ui(|u| u.open));
}

/// A DM or group DM call has no soundboard: the panel shows camera and share only.
#[gpui::test]
fn no_button_in_a_dm_call(cx: &mut TestAppContext) {
    let mut s = state(Vec::new(), false);
    s.voice.place(
        DM,
        Some(DM.0),
        vec![VoiceParticipant {
            user_id: ME,
            device_id: DeviceId([100; 16]),
            flags: flags::IN_CALL,
            own: true,
        }],
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(DM),
        community: None,
        call_id: Some(DM.0),
        ..OwnCall::default()
    };
    let mut r = rig(cx, s);
    assert!(r.has("voice-dock"), "the panel is up");
    assert!(r.has("voice-dock-share"));
    assert!(!r.has("voice-dock-soundboard"));
    let row = r.bounds("voice-dock-actions");
    assert_eq!(r.bounds("voice-dock-share").right(), row.right());
}

/// Typing filters both sections by name.
#[gpui::test]
fn typing_filters_both_sections(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    assert!(r.has("soundboard-tile-8"));
    r.vcx.simulate_input("ta");
    r.vcx.run_until_parked();
    assert_eq!(r.ui(|u| u.query.clone()), "ta");
    assert!(r.has("soundboard-favourites"), "tada is a favourite");
    assert!(r.has("soundboard-tile-0") && r.has("soundboard-tile-1"));
    assert!(!r.has("soundboard-tile-2"), "tada, once in each section");
    assert!(r.named("play tada"));
    r.vcx.simulate_input("x");
    r.vcx.run_until_parked();
    assert!(!r.has("soundboard-tile-0"), "nothing is called tax");
    assert!(!r.has("soundboard-favourites"));
}

/// The favourites section is hidden when nothing is starred.
#[gpui::test]
fn favourites_hidden_when_none(cx: &mut TestAppContext) {
    let plain: Vec<SoundEntry> = sounds()
        .into_iter()
        .map(|mut e| {
            e.favourite = false;
            e
        })
        .collect();
    let mut r = rig(cx, state(plain, false));
    r.open();
    assert!(!r.has("soundboard-favourites"));
    assert!(r.has("soundboard-sounds"));
    assert!(r.has("soundboard-tile-6") && !r.has("soundboard-tile-7"));
}

/// `f` on the focused tile stars it, and stars a starred one off.
#[gpui::test]
fn f_toggles_favourite(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.focus(|h| h.grid.clone());
    r.press("f");
    r.press("right right right");
    r.press("f");
    assert_eq!(
        r.ops(),
        vec![
            Op::Favourite(asset(1), false),
            Op::Favourite(asset(3), true)
        ],
        "airhorn unstarred, applause starred"
    );
}

/// A press plays the sound to the call; a second press on the playing tile stops it; its name says so.
#[gpui::test]
fn a_press_plays_and_a_second_press_stops(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.click("soundboard-tile-3");
    assert_eq!(r.ops(), vec![Op::Play(asset(3))]);
    // The client published the press: applause plays here.
    let mut s = state(sounds(), false);
    playing(&mut s, asset(3));
    r.put(s);
    assert!(r.named("stop applause"));
    r.click("soundboard-tile-3");
    assert_eq!(r.ops(), vec![Op::Play(asset(3)), Op::Stop]);
    // Another tile replaces it.
    r.click("soundboard-tile-4");
    assert_eq!(r.ops().last(), Some(&Op::Play(asset(4))));
}

/// The grid is one Tab stop: Tab from the search lands on it, the arrows move (two to a row, across the sections),
/// Tab leaves it.
#[gpui::test]
fn the_grid_is_one_tab_stop_with_arrows(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.press("tab");
    assert!(r.focused(|h| h.grid.clone()), "Tab lands on the grid");
    assert_eq!(r.ui(|u| u.selected), 0);
    r.press("right");
    assert_eq!(r.ui(|u| u.selected), 1);
    r.press("down");
    assert_eq!(
        r.ui(|u| u.selected),
        3,
        "down into the server's sounds, same column"
    );
    r.press("down");
    assert_eq!(r.ui(|u| u.selected), 5, "two to a row");
    r.press("up up");
    assert_eq!(r.ui(|u| u.selected), 1);
    r.press("tab");
    assert!(
        !r.focused(|h| h.grid.clone()),
        "a second Tab leaves the grid"
    );
}

/// A refused press says why under the grid for 3 s.
#[gpui::test]
fn cooldown_notice_shows_for_3s(cx: &mut TestAppContext) {
    let mut s = state(sounds(), false);
    s.soundboard.notice = Some((PlayNotice::Cooldown, Instant::now()));
    let mut r = rig(cx, s);
    r.open();
    assert!(r.has("soundboard-notice"));
    assert!(r.named("Wait a moment before playing another sound."));
    let mut s = state(sounds(), false);
    s.soundboard.notice = Some((
        PlayNotice::Cooldown,
        Instant::now() - Duration::from_millis(3_000),
    ));
    r.put(s);
    assert!(!r.has("soundboard-notice"), "gone after 3 s");
}

/// No sounds yet: the pads tile, the line and its explanation, and "Add sound" only for those allowed to add.
#[gpui::test]
fn empty_state_with_and_without_add(cx: &mut TestAppContext) {
    for (owner, add) in [(true, true), (false, false)] {
        let mut r = rig(cx, state(Vec::new(), owner));
        r.open();
        assert!(r.has("soundboard-empty"));
        assert!(!r.has("soundboard-arriving"));
        assert!(!r.has("soundboard-search"), "the empty card alone");
        assert_eq!(r.has("soundboard-add"), add, "owner {owner}");
        assert!(r.named("No sounds yet"));
    }
}

/// While references live and the catalog is not complete, the "arriving" line takes the place of "No sounds yet".
#[gpui::test]
fn arriving_line_while_incomplete(cx: &mut TestAppContext) {
    let mut s = state(Vec::new(), false);
    s.soundboard.catalogs.insert(
        COMMUNITY,
        Catalog {
            entries: Vec::new(),
            complete: false,
            live_refs: 2,
        },
    );
    let mut r = rig(cx, s);
    r.open();
    assert!(r.has("soundboard-arriving"));
    assert!(!r.has("soundboard-empty"));
    assert!(r.named("Sounds are on their way. They arrive when another member is online."));
}

/// The roles slice as the client reads it for Harbour (the access, @everyone's id, the roles and the overwrites, all
/// read): @everyone may view, connect, speak and use the soundboard. `deny`: Lounge carries an overwrite that denies Use
/// soundboard to @everyone.
fn seed_roles(s: &mut AppState, deny: bool) {
    s.roles.roles.insert(
        COMMUNITY,
        vec![RoleSummary {
            id: EVERYONE,
            name: "@everyone".into(),
            color: 0,
            position: 0,
            hoist: false,
            mentionable: false,
            allow: perm::VIEW_CHANNEL | perm::CONNECT | perm::SPEAK | perm::USE_SOUNDBOARD,
            deny: 0,
            members: 1,
        }],
    );
    s.roles.access.insert(
        COMMUNITY,
        CommunityAccess {
            loaded: true,
            everyone_id: Some(EVERYONE),
            ..CommunityAccess::default()
        },
    );
    let overwrites = s.roles.overwrites.entry(COMMUNITY).or_default();
    if deny {
        overwrites.insert(
            VOICE,
            vec![OverwriteSummary {
                kind: 0,
                target_id: EVERYONE,
                allow: 0,
                deny: perm::USE_SOUNDBOARD,
            }],
        );
    }
}

/// #general, a text channel of Harbour, open in the shell: the threads area holds its bits (and only its), as the shell
/// publishes them for the open channel.
fn open_general(s: &mut AppState) {
    s.channels.push(Channel {
        id: GENERAL,
        community_id: COMMUNITY,
        kind: 0,
        mode: 0,
        name: "general".into(),
        topic: String::new(),
        parent_id: None,
        position: 1,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::Active,
        private: false,
    });
    s.threads
        .channel_bits
        .insert(GENERAL, u64::from(perm::PERM_ALL));
}

/// A channel overwrite that denies Use soundboard, arriving while the picker is open, disables every tile.
#[gpui::test]
fn a_denied_overwrite_while_open_disables_the_tiles(cx: &mut TestAppContext) {
    let mut s = state(sounds(), false);
    seed_roles(&mut s, false);
    let mut r = rig(cx, s);
    r.open();
    let mut s = state(sounds(), false);
    seed_roles(&mut s, true);
    r.put(s);
    assert!(r.has("soundboard-picker"), "the picker stays");
    r.click("soundboard-tile-3");
    r.focus(|h| h.grid.clone());
    r.press("enter");
    assert!(r.ops().is_empty(), "no play: {:?}", r.ops());
}

/// Review I1: the tiles follow the call channel's permissions, not the channel open in the shell. Use soundboard denied
/// in Lounge while #general (where everything is allowed) is open: the tiles are disabled. Allowed in Lounge: they play.
#[gpui::test]
fn the_call_channel_denied_while_another_channel_is_open_disables_the_tiles(
    cx: &mut TestAppContext,
) {
    let mut s = state(sounds(), false);
    seed_roles(&mut s, true);
    open_general(&mut s);
    let mut r = rig(cx, s);
    r.open();
    r.click("soundboard-tile-3");
    r.focus(|h| h.grid.clone());
    r.press("enter");
    assert!(r.ops().is_empty(), "no play: {:?}", r.ops());
    // The overwrite lifted: the same press plays.
    let mut s = state(sounds(), false);
    seed_roles(&mut s, false);
    open_general(&mut s);
    r.put(s);
    r.click("soundboard-tile-3");
    assert_eq!(r.ops(), vec![Op::Play(asset(3))]);
}

/// Review Focus 4: a held Enter's repeats are not presses.
#[gpui::test]
fn a_held_enter_sends_one_play(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.focus(|h| h.grid.clone());
    r.key_down("enter", false);
    r.key_down("enter", true);
    r.key_down("enter", true);
    assert_eq!(r.ops(), vec![Op::Play(asset(1))]);
}

/// Escape closes the picker and gives the focus back to the button.
#[gpui::test]
fn esc_closes_and_focus_returns_to_the_button(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.press("escape");
    assert!(!r.has("soundboard-picker"));
    assert!(r.focused(|h| h.button.clone()), "the button has the focus");
}

// ---- the add dialog --------------------------------------------------------------------------------------------------

/// A file that cannot be read keeps step 1 and says so.
#[gpui::test]
fn add_dialog_unreadable_file_message(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    assert!(!r.has("soundboard-picker"), "the dialog stands over it");
    assert!(r.has("add-sound-drop") && r.has("add-sound-choose"));
    r.load("notes.mp3", b"this is not audio".to_vec());
    assert!(r.has("add-sound-unreadable"));
    assert!(r.named("This file can’t be read as audio."));
    assert!(r.has("add-sound-drop"), "still step 1");
    assert!(!r.has("add-sound-wave"));
}

/// A file of 10 s or less starts fully selected; a longer one with its first 10 s. The name starts as the file's.
#[gpui::test]
fn a_long_file_starts_with_its_first_10s(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    assert!(r.has("add-sound-wave"));
    assert_eq!(r.selection(), (0, 10_000));
    let name = r.ui(|u| u.add.as_ref().map(|d| d.name.clone()).unwrap());
    let typed = r.vcx.update(|_, cx| name.read(cx).value().to_string());
    assert_eq!(typed, "tone");
    r.click("add-sound-replace");
    assert!(r.has("add-sound-drop"));
    r.load("short.wav", tone_wav(2_000));
    let (start, end) = r.selection();
    assert_eq!(start, 0);
    assert!((1_990..=2_000).contains(&end), "all of it: {end}");
}

/// Review M3: "Replace" lets the decoded file go and stops its preview; so does a newer file decoded over it.
#[gpui::test]
fn replacing_the_file_stops_its_preview_and_lets_its_samples_go(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("short.wav", tone_wav(2_000));
    assert!(r.ui(|u| u.add.as_ref().unwrap().has_samples()));
    r.click("add-sound-play");
    assert!(
        matches!(r.ops().last(), Some(Op::PreviewClip(_))),
        "{:?}",
        r.ops()
    );
    r.click("add-sound-replace");
    assert_eq!(r.ops().last(), Some(&Op::StopPreview));
    assert!(!r.ui(|u| u.add.as_ref().unwrap().has_samples()));
    // A newer file over a previewing one.
    r.load("short.wav", tone_wav(2_000));
    r.click("add-sound-play");
    let before = r.ops().len();
    r.load("other.wav", tone_wav(1_000));
    assert_eq!(r.ops()[before..], [Op::StopPreview]);
    assert!(
        r.ui(|u| u.add.as_ref().unwrap().has_samples()),
        "the new file"
    );
    // A file that cannot be read lets the previous one go too.
    r.load("notes.mp3", b"this is not audio".to_vec());
    assert!(r.has("add-sound-unreadable"));
    assert!(!r.ui(|u| u.add.as_ref().unwrap().has_samples()));
}

/// The handles are sliders: the arrows move them 0.1 s, with Shift 1 s.
#[gpui::test]
fn handles_move_0_1s_and_1s_with_shift(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.focus(|h| h.start.clone());
    r.press("right");
    assert_eq!(r.selection(), (100, 10_000));
    r.press("shift-right");
    assert_eq!(r.selection(), (1_100, 10_000));
    r.focus(|h| h.end.clone());
    r.press("left");
    assert_eq!(r.selection(), (1_100, 9_900));
    r.press("shift-left");
    assert_eq!(r.selection(), (1_100, 8_900));
    assert!(r.named("start") && r.named("end"));
}

/// Selection too long: the note turns to the warning and "Add sound" is disabled.
#[gpui::test]
fn too_long_turns_warn_and_disables_add(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    assert!(r.named("Levelled to voice loudness when added."));
    r.focus(|h| h.end.clone());
    r.press("right");
    assert_eq!(r.selection(), (0, 10_100));
    assert!(r.named("Shorten the selection to 10 seconds or less."));
    assert!(!r.named("Levelled to voice loudness when added."));
    r.click("add-sound-submit");
    assert!(
        !r.ops().iter().any(|o| matches!(o, Op::Add { .. })),
        "no add: {:?}",
        r.ops()
    );
    assert!(r.has("add-sound-dialog"));
}

/// Review Focus 2: a name is taken after NFC, trimming and case folding.
#[gpui::test]
fn the_name_check_folds_case_and_nfc(cx: &mut TestAppContext) {
    let mut cat = sounds();
    cat.push(entry(8, "Café", false, OTHER));
    let mut r = rig(cx, state(cat, true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    assert!(!r.has("add-sound-taken"));
    // An upper-case, decomposed (e + U+0301) spelling with spaces around it.
    r.set_name("  CAFE\u{301} ");
    assert!(r.has("add-sound-taken"));
    r.click("add-sound-submit");
    assert!(!r.ops().iter().any(|o| matches!(o, Op::Add { .. })));
    r.set_name("AIRHORN");
    assert!(r.has("add-sound-taken"));
    r.set_name("cafeteria");
    assert!(!r.has("add-sound-taken"));
    r.click("add-sound-submit");
    assert!(
        r.ops()
            .iter()
            .any(|o| matches!(o, Op::Add { name, .. } if name == "cafeteria"))
    );
}

/// Review M5: the 24-character limit counts the name after NFC and trimming, not the field as typed.
#[gpui::test]
fn the_name_limit_counts_after_trimming_and_nfc(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    // 25 characters: refused.
    r.set_name("abcdefghijklmnopqrstuvwxy");
    r.click("add-sound-submit");
    assert!(!r.ops().iter().any(|o| matches!(o, Op::Add { .. })));
    // 24 characters with spaces around them, the last one decomposed (e + U+0301): 28 as typed, 24 after NFC and trim.
    r.set_name("  abcdefghijklmnopqrstuve\u{301} ");
    r.click("add-sound-submit");
    assert!(
        r.ops()
            .iter()
            .any(|o| matches!(o, Op::Add { name, .. } if name == "abcdefghijklmnopqrstuv\u{e9}")),
        "{:?}",
        r.ops()
    );
}

/// A refused add keeps the dialog with what was entered and says why.
#[gpui::test]
fn limit_error_keeps_the_dialog_with_its_message(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.add.set(Err(AddError::Limit));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.click("add-sound-submit");
    assert!(
        r.ops()
            .iter()
            .any(|o| matches!(o, Op::Add { name, duration_ms, icon } if name == "tone" && *duration_ms == 10_000 && icon == "megaphone"))
    );
    assert!(r.has("add-sound-dialog"), "the dialog stays");
    assert!(r.has("add-sound-error"));
    assert!(r.named("This server already has 48 sounds."));
    assert_eq!(r.selection(), (0, 10_000), "what was entered stays");
    assert!(!r.ui(|u| u.add.as_ref().unwrap().adding));
}

/// Final review I2: an add refused because this device's clock ran ahead keeps the dialog with the clock line.
#[gpui::test]
fn clock_error_keeps_the_dialog_with_the_clock_line(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.add.set(Err(AddError::Clock));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.click("add-sound-submit");
    assert!(r.has("add-sound-dialog"), "the dialog stays");
    assert!(r.has("add-sound-error"));
    assert!(r.named(
        "This device’s clock was ahead when it signed in, so the sound wasn’t added. Check the clock, then try again later."
    ));
}

/// Task 12 M1 (add-sound.png): the header's close button closes the dialog, as Cancel does, and nothing is added. A
/// new sound starts with the megaphone.
#[gpui::test]
fn the_header_close_button_closes_the_add_dialog(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    assert!(r.has("add-sound-close"));
    r.load("tone.ogg", tone_ogg());
    assert_eq!(r.ui(|u| u.add.as_ref().unwrap().icon), "megaphone");
    r.click("add-sound-close");
    assert!(!r.has("add-sound-dialog"));
    assert!(!r.ops().iter().any(|o| matches!(o, Op::Add { .. })));
}

/// Added: the dialog closes, the picker is open again with the new sound flashed once, and a toast says so.
#[gpui::test]
fn added_closes_flashes_and_toasts(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.add.set(Ok(asset(99)));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.set_name("vuvuzela");
    r.click("add-sound-submit");
    assert!(!r.has("add-sound-dialog"));
    assert!(r.has("soundboard-picker"), "the picker is open again");
    assert_eq!(r.toast().as_deref(), Some("Added vuvuzela"));
    assert_eq!(r.ui(|u| u.flash.map(|f| f.0)), Some(asset(99)));
    // The catalog brings it: it is in its place in the list.
    let mut cat = sounds();
    cat.push(entry(99, "vuvuzela", false, ME));
    r.put(state(cat, true));
    assert!(r.named("play vuvuzela"));
}

/// Review M4: after an add the picker that opens again holds the focus, so Escape closes it.
#[gpui::test]
fn after_an_add_escape_closes_the_picker(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.add.set(Ok(asset(99)));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.set_name("vuvuzela");
    r.click("add-sound-submit");
    assert!(r.has("soundboard-picker"));
    r.redraw();
    r.press("escape");
    assert!(!r.has("soundboard-picker"), "Escape closed it");
    assert!(r.focused(|h| h.button.clone()), "the button has the focus");
}

/// Review M4: an add answered while this device is in another community's call does not open the picker there.
#[gpui::test]
fn an_add_answered_in_another_call_opens_no_picker(cx: &mut TestAppContext) {
    const OTHER_COMMUNITY: CommunityId = CommunityId([2; 16]);
    const OTHER_VOICE: ChannelId = ChannelId([12; 16]);
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.add.set(Ok(asset(99)));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    r.set_name("vuvuzela");
    // Now in a call of another community (the dialog, for Harbour, stays until its answer).
    let mut s = state(sounds(), true);
    s.communities.push(Community {
        id: OTHER_COMMUNITY,
        name: "Quay".into(),
        owner: ME,
        policy_version: 0,
    });
    s.voice.call.channel = Some(OTHER_VOICE);
    s.voice.call.community = Some(OTHER_COMMUNITY);
    s.voice.call.call_id = Some(OTHER_VOICE.0);
    r.put(s);
    r.click("add-sound-submit");
    assert!(
        r.ops().iter().any(|o| matches!(o, Op::Add { .. })),
        "{:?}",
        r.ops()
    );
    assert!(!r.has("add-sound-dialog"), "the dialog closed");
    assert!(!r.has("soundboard-picker"), "no picker in the other call");
    assert!(!r.ui(|u| u.open));
}

/// The icon popover: the arrows move, Enter picks and closes, Escape closes; focus goes back to the icon button.
#[gpui::test]
fn icon_popover_arrows_enter_esc(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open_add();
    r.load("tone.ogg", tone_ogg());
    assert_eq!(r.ui(|u| u.add.as_ref().unwrap().icon), "megaphone");
    r.click("add-sound-icon");
    assert!(r.has("add-sound-icon-popover"));
    assert!(r.has("add-sound-icon-check"), "24 icons");
    r.press("right");
    r.press("enter");
    assert!(!r.has("add-sound-icon-popover"));
    assert_eq!(r.ui(|u| u.add.as_ref().unwrap().icon), "bell");
    assert!(r.focused(|h| h.icon.clone()));
    r.click("add-sound-icon");
    r.press("down");
    r.press("escape");
    assert!(!r.has("add-sound-icon-popover"));
    assert!(r.has("add-sound-dialog"), "Escape closed the popover only");
    assert_eq!(r.ui(|u| u.add.as_ref().unwrap().icon), "bell");
    assert!(r.focused(|h| h.icon.clone()));
}

// ---- the tile menu and removal ---------------------------------------------------------------------------------------

/// The tile menu opens by a right-click and by Shift+F10 on the focused tile; Escape closes it and focus returns to the
/// tile.
#[gpui::test]
fn the_tile_menu_opens_by_right_click_and_by_shift_f10_and_esc_returns_focus(
    cx: &mut TestAppContext,
) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.right_click("soundboard-tile-4");
    assert!(r.has("menu-item-soundboard-menu-favourite"));
    assert_eq!(r.ui(|u| u.menu.as_ref().map(|m| m.asset)), Some(asset(4)));
    r.press("escape");
    assert!(!r.has("menu-item-soundboard-menu-favourite"));
    assert!(r.has("soundboard-picker"), "Escape closed the menu only");
    assert!(r.focused(|h| h.grid.clone()), "focus is back on the tiles");
    assert_eq!(r.ui(|u| u.selected), 4, "on the tile");
    r.press("right");
    r.press("shift-f10");
    assert!(r.has("menu-item-soundboard-menu-preview"));
    assert_eq!(r.ui(|u| u.menu.as_ref().map(|m| m.asset)), Some(asset(5)));
    r.press("escape");
    assert!(!r.has("menu-item-soundboard-menu-preview"));
    assert!(r.focused(|h| h.grid.clone()));
}

/// The items, in order: Favourite (or Unfavourite), Preview, a divider, Remove sound.
#[gpui::test]
fn the_menu_items_are_favourite_preview_divider_remove_in_order(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open();
    r.right_click("soundboard-tile-3");
    let fav = r.bounds("menu-item-soundboard-menu-favourite");
    let preview = r.bounds("menu-item-soundboard-menu-preview");
    let remove = r.bounds("menu-item-soundboard-menu-remove");
    assert!(fav.bottom() <= preview.top());
    let tight = f32::from(preview.top() - fav.bottom());
    let divided = f32::from(remove.top() - preview.bottom());
    assert!(
        divided >= tight + 8.0,
        "a divider before Remove sound: {divided} after {tight}"
    );
    let names: Vec<String> = r.nodes().into_iter().map(|n| n.0).collect();
    for name in ["Favourite", "Preview", "Remove sound"] {
        assert!(names.iter().any(|n| n == name), "{name}");
    }
    r.press("escape");
    // A favourite's menu offers Unfavourite.
    r.right_click("soundboard-tile-0");
    assert!(r.named("Unfavourite"));
    assert!(!r.named("Favourite"));
}

/// "Remove sound" shows to the sound's uploader and to holders of Manage sounds; for everyone else neither it nor the
/// divider is there.
#[gpui::test]
fn remove_shows_only_for_the_uploader_and_manage_sounds(cx: &mut TestAppContext) {
    for (owner, uploader, shown) in [
        (true, OTHER, true),
        (false, ME, true),
        (false, OTHER, false),
    ] {
        let mut cat = sounds();
        cat[2].uploader = uploader;
        let mut r = rig(cx, state(cat, owner));
        r.open();
        r.right_click("soundboard-tile-3");
        assert!(r.has("menu-item-soundboard-menu-preview"));
        assert_eq!(
            r.has("menu-item-soundboard-menu-remove"),
            shown,
            "owner {owner}, uploaded by me {}",
            uploader == ME
        );
        if !shown {
            let preview = r.bounds("menu-item-soundboard-menu-preview");
            let fav = r.bounds("menu-item-soundboard-menu-favourite");
            assert!(fav.top() < preview.top(), "Preview is the last item");
        }
    }
}

/// Preview plays the sound to this device only: no play goes to the call.
#[gpui::test]
fn preview_plays_locally_and_sends_no_play(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-preview");
    assert_eq!(r.ops(), vec![Op::PreviewSound(asset(3))]);
    assert!(
        !r.has("menu-item-soundboard-menu-preview"),
        "the menu closed"
    );
}

/// How long a press may take while a clip write is held open (the client crate's star-press test has the same bound): a
/// press that waits for the held write never returns within it.
const UI_BOUND: Duration = Duration::from_secs(5);

/// A tile's preview control reads the clip off the UI thread: pressed while a download writes to the clip store, whose
/// connection a read waits for, the press returns at once and the sound starts when the clip is read. The store is a
/// lock here, held until the press has returned or [`UI_BOUND`] has passed.
#[gpui::test]
fn a_preview_pressed_during_a_clip_write_does_not_wait_for_it(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), false));
    r.open();
    let store = Arc::new(Mutex::new(()));
    let read_from = store.clone();
    *r.sounds.clips.borrow_mut() = Arc::new(move |_| {
        let _connection = read_from.lock().unwrap();
        Some(Arc::from(vec![1i16; 4]))
    });
    let tile = r.bounds("soundboard-tile-3");
    r.vcx
        .simulate_mouse_move(tile.center(), None, Modifiers::none());
    r.redraw();
    let (held_tx, held) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let write = std::thread::spawn(move || {
        let _connection = store.lock().unwrap();
        held_tx.send(()).unwrap();
        released.recv_timeout(UI_BOUND).is_ok()
    });
    held.recv().unwrap();
    // The control at the tile's right. The events go to the window directly: `simulate_click` would also run the
    // background work, on this thread.
    let at = gpui::point(
        tile.right() - gpui::px(sb::m::TILE_PAD_X + sb::m::TILE_CONTROL / 2.0),
        tile.center().y,
    );
    r.vcx.update(|window, cx| {
        let down = MouseDownEvent {
            position: at,
            click_count: 1,
            ..Default::default()
        };
        let up = MouseUpEvent {
            position: at,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    });
    let before = r.ops();
    let _ = release.send(());
    assert!(
        write.join().unwrap(),
        "a preview press waited for a clip write"
    );
    assert_eq!(before, vec![Op::PreviewSound(asset(3))]);
    r.vcx.run_until_parked();
    assert_eq!(
        r.ops(),
        vec![Op::PreviewSound(asset(3)), Op::PreviewStarted(4)],
        "the sound starts once its clip is read"
    );
}

/// The remove dialog's copy, word for word (Jonas, 2026-12-13).
#[gpui::test]
fn the_remove_dialog_has_the_exact_copy(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-remove");
    assert!(r.has("soundboard-remove-confirm"));
    let nodes = r.nodes();
    let has = |s: &str| nodes.iter().any(|(n, d, _)| n == s || d == s);
    assert!(has("Remove applause?"), "the title");
    assert!(
        has("It is removed for everyone in Harbour. This can’t be undone."),
        "the body"
    );
    assert!(has("Cancel"));
    assert!(has("Remove sound"));
    assert!(r.ops().is_empty(), "nothing removed yet");
}

/// Confirming removes the sound; the toast says so. A copy of it playing here, this device's own included, is stopped by
/// the client's remove when it succeeds (`Soundboard::remove`), so the dialog sends no stop of its own.
#[gpui::test]
fn confirming_remove_stops_a_playing_sound_and_toasts(cx: &mut TestAppContext) {
    let mut s = state(sounds(), true);
    playing(&mut s, asset(3));
    let mut r = rig(cx, s);
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-remove");
    r.click("soundboard-remove-confirm");
    assert_eq!(r.ops(), vec![Op::Remove(asset(3))]);
    assert!(!r.has("soundboard-remove-confirm"), "the dialog closed");
    assert_eq!(r.toast().as_deref(), Some("Removed applause"));
}

/// A failed removal keeps the dialog, with the error line under the body: a refused one (403) says so in its own line
/// (Task 10 M1), any other failure the generic one.
#[gpui::test]
fn a_failed_remove_keeps_the_dialog_with_its_error(cx: &mut TestAppContext) {
    let mut r = rig(cx, state(sounds(), true));
    r.sounds.remove.set(Err(RemoveError::Forbidden));
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-remove");
    r.click("soundboard-remove-confirm");
    assert_eq!(r.ops(), vec![Op::Remove(asset(3))]);
    assert!(r.has("soundboard-remove-confirm"), "the dialog stays");
    assert!(r.named("You can no longer remove this sound."));
    assert!(!r.named("That didn’t work. Try again."));
    assert!(r.toast().is_none());

    let mut r = rig(cx, state(sounds(), true));
    r.sounds.remove.set(Err(RemoveError::Other));
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-remove");
    r.click("soundboard-remove-confirm");
    assert!(r.named("That didn’t work. Try again."));
}

/// Review M2: a removal that fails leaves this device's own playing copy playing.
#[gpui::test]
fn a_failed_remove_does_not_stop_the_sound(cx: &mut TestAppContext) {
    let mut s = state(sounds(), true);
    playing(&mut s, asset(3));
    let mut r = rig(cx, s);
    r.sounds.remove.set(Err(RemoveError::Other));
    r.open();
    r.right_click("soundboard-tile-3");
    r.click("menu-item-soundboard-menu-remove");
    r.click("soundboard-remove-confirm");
    assert_eq!(r.ops(), vec![Op::Remove(asset(3))], "no stop");
    assert!(r.has("soundboard-remove-confirm"), "the dialog stays");
}

/// At 48 live references "Add sound" is disabled, with the cap line next to it.
#[gpui::test]
fn at_48_sounds_add_is_disabled_with_the_cap_line(cx: &mut TestAppContext) {
    let mut s = state(sounds(), true);
    s.soundboard.catalogs.get_mut(&COMMUNITY).unwrap().live_refs = 48;
    let mut r = rig(cx, s);
    r.open();
    assert!(r.has("soundboard-add-cap"));
    assert!(r.named("48 of 48 sounds. Remove one to add another."));
    r.click("soundboard-add");
    assert!(!r.has("add-sound-dialog"), "disabled");
    // Under the cap it is not there.
    r.put(state(sounds(), true));
    assert!(!r.has("soundboard-add-cap"));
}
