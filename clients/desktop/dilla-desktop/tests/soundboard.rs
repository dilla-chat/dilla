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
use dilla_client::features::soundboard::{AddError, AssetId, EditError, PlayId, RemoveError};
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
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    PlatformInput, TestAppContext, VisualTestContext, WindowId,
};

#[path = "support/panel.rs"]
mod panel;

const VOICE: ChannelId = ChannelId([9; 16]);
const DM: ChannelId = ChannelId([10; 16]);
const GENERAL: ChannelId = ChannelId([11; 16]);
const EVERYONE: [u8; 16] = [3; 16];
const COMMUNITY: CommunityId = CommunityId([1; 16]);
const ME: UserId = UserId([0; 16]);
const OTHER: UserId = UserId([7; 16]);
const MIRA: UserId = UserId([8; 16]);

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
        edit_rev: 0,
        editor: None,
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
            editable: true,
            removed: Default::default(),
        },
    );
    s
}

struct Rig<'a> {
    vcx: &'a mut VisualTestContext,
    w: WindowId,
    sounds: Rc<TestSounds>,
}

fn rig(cx: &mut TestAppContext, s: AppState) -> Rig<'_> {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| panel::Host::default());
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
        panel::has(self.vcx, id)
    }

    fn bounds(&mut self, id: &'static str) -> gpui::Bounds<gpui::Pixels> {
        self.vcx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"))
    }

    fn click(&mut self, id: &'static str) {
        panel::click(self.vcx, id);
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

    /// Enter on the focused button: a button is pressed when the key comes up.
    fn enter(&mut self) {
        self.key_down("enter", false);
        self.vcx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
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
        let node = |n: &gpui::accesskit::Node| {
            (
                n.label().unwrap_or_default().to_owned(),
                n.description().unwrap_or_default().to_owned(),
                n.toggled(),
            )
        };
        let tree = panel::a11y(self.vcx);
        tree.nodes.iter().map(|(_, n)| node(n)).collect()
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

    /// The name field of the open dialog.
    fn name_field(&mut self) -> gpui::Entity<gpui_component::input::InputState> {
        self.ui(|u| {
            let add = u.add.as_ref().map(|d| d.name.clone());
            add.or_else(|| u.edit.as_ref().map(|d| d.fields.name.clone()))
                .expect("the name field")
        })
    }

    fn set_name(&mut self, name: &str) {
        let name = name.to_owned();
        let input = self.name_field();
        self.vcx.update(|window, cx| {
            input.update(cx, |s, cx| s.set_value(name, window, cx));
        });
        self.redraw();
    }

    /// The name as it stands in the open dialog's field.
    fn typed(&mut self) -> String {
        let input = self.name_field();
        self.vcx.update(|_, cx| input.read(cx).value().to_string())
    }

    fn type_in(&mut self, text: &str) {
        self.vcx.simulate_input(text);
        self.vcx.run_until_parked();
    }

    fn paste(&mut self, text: &str) {
        let item = gpui::ClipboardItem::new_string(text.to_owned());
        self.vcx.update(|_, cx| cx.write_to_clipboard(item));
        self.press("secondary-v");
    }

    /// The first node called `name` in the newest frame.
    fn node(&mut self, name: &str) -> gpui::accesskit::Node {
        self.found(name).1
    }

    /// The buttons called `name` in the newest frame.
    fn nodes_called(&mut self, name: &str) -> Vec<gpui::accesskit::Node> {
        let nodes = panel::a11y(self.vcx).nodes.into_iter().map(|(_, n)| n);
        let button = |n: &gpui::accesskit::Node| n.role() == gpui::accesskit::Role::Button;
        nodes
            .filter(|n| button(n) && n.label() == Some(name))
            .collect()
    }

    fn found(&mut self, name: &str) -> (gpui::accesskit::NodeId, gpui::accesskit::Node) {
        let nodes = panel::a11y(self.vcx).nodes;
        let found = nodes.into_iter().find(|(_, n)| n.label() == Some(name));
        found.unwrap_or_else(|| panic!("{name} is there"))
    }

    /// Opens the picker, the menu of `tile` and its remove dialog.
    fn open_remove(&mut self, tile: &'static str) {
        self.open();
        self.right_click(tile);
        self.click("menu-item-soundboard-menu-remove");
        assert!(self.ui(|u| u.remove.is_some()), "the remove dialog opened");
    }

    /// Opens the picker and the edit dialog of tile `index`, with F2.
    fn open_edit(&mut self, index: usize) {
        self.open();
        self.focus(|h| h.grid.clone());
        self.press(&vec!["right"; index].join(" "));
        assert_eq!(self.ui(|u| u.selected), index);
        self.press("f2");
        assert!(self.has("edit-sound-dialog"), "the edit dialog opened");
    }

    /// The edits asked for: the version each was made on, its name and its icon.
    fn edits(&self) -> Vec<(u64, String, String)> {
        let edit = |op| match op {
            Op::Edit {
                base_rev,
                name,
                icon,
                ..
            } => Some((base_rev, name, icon)),
            _ => None,
        };
        self.ops().into_iter().filter_map(edit).collect()
    }
}

/// A server of Sam's sounds, with Mira in it; "applause" (tile 3) is 2.1 s long. This account may change them all.
fn named() -> AppState {
    named_with(|_| ())
}

fn named_with(change: impl FnOnce(&mut Vec<SoundEntry>)) -> AppState {
    let mut cat = sounds();
    cat[2].duration_ms = 2_100;
    change(&mut cat);
    let mut s = state(cat, true);
    let me = s.members[&COMMUNITY][0].clone();
    for (user_id, name) in [(OTHER, "Sam"), (MIRA, "Mira")] {
        s.members.get_mut(&COMMUNITY).unwrap().push(Member {
            user_id,
            username: name.to_lowercase(),
            display: name.into(),
            ..me.clone()
        });
    }
    s
}

/// [`named`] after "applause" was removed; `by`: who did it, once that is known.
fn removed(by: Option<UserId>) -> AppState {
    let mut s = named_with(|cat| {
        cat.remove(2);
    });
    let catalog = s.soundboard.catalogs.get_mut(&COMMUNITY).unwrap();
    catalog.removed.extend(by.map(|by| (asset(3), by)));
    s
}

/// [`named`] after `editor` made "applause" "rim shot" with the lightning icon, its version 4.
fn changed(editor: Option<UserId>) -> AppState {
    named_with(|cat| {
        cat[2].name = "rim shot".into();
        cat[2].icon = "zap".into();
        cat[2].edit_rev = 4;
        cat[2].editor = editor;
    })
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
            editable: true,
            removed: Default::default(),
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
    // 25 characters: the field takes 24.
    r.set_name("abcdefghijklmnopqrstuvwxy");
    r.redraw();
    assert_eq!(r.typed(), "abcdefghijklmnopqrstuvwx");
    // 24 characters with spaces around them, the last one decomposed (e + U+0301): 28 as typed, 24 after NFC and trim.
    r.set_name("  abcdefghijklmnopqrstuvwe\u{301} ");
    r.click("add-sound-submit");
    assert!(
        r.ops()
            .iter()
            .any(|o| matches!(o, Op::Add { name, .. } if name == "abcdefghijklmnopqrstuvw\u{e9}")),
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

// ---- the edit dialog -------------------------------------------------------------------------------------------------

const EDIT: &str = "menu-item-soundboard-menu-edit";

/// Whoever may change the sound finds "Edit sound" with F2 between Preview and the rule before "Remove sound"; for
/// everyone else, and on an instance that takes no edits, it is not there and F2 does nothing.
#[gpui::test]
fn the_menu_offers_edit_to_the_uploader_and_manage_sounds(cx: &mut TestAppContext) {
    for (owner, uploader, editable, shown) in [
        (true, OTHER, true, true),
        (false, ME, true, true),
        (false, OTHER, true, false),
        (true, ME, false, false),
    ] {
        let mut cat = sounds();
        cat[2].uploader = uploader;
        let mut s = state(cat, owner);
        s.soundboard.catalogs.get_mut(&COMMUNITY).unwrap().editable = editable;
        let mut r = rig(cx, s);
        r.open();
        r.right_click("soundboard-tile-3");
        let case = format!(
            "owner {owner}, by me {}, editable {editable}",
            uploader == ME
        );
        assert!(r.named("actions for applause"), "{case}");
        assert_eq!(r.node("Favourite").description(), Some("F"), "{case}");
        assert!(r.has("menu-item-soundboard-menu-preview"), "{case}");
        assert_eq!(r.has(EDIT), shown, "{case}");
        // Removing needs nothing of the instance that it did not have before edits.
        let may = owner || uploader == ME;
        assert_eq!(r.has("menu-item-soundboard-menu-remove"), may, "{case}");
        if shown {
            assert_eq!(r.node("Edit sound").description(), Some("F2"), "{case}");
            let edit = r.bounds(EDIT);
            let preview = r.bounds("menu-item-soundboard-menu-preview");
            let remove = r.bounds("menu-item-soundboard-menu-remove");
            let tight = f32::from(edit.top() - preview.bottom());
            let ruled = f32::from(remove.top() - edit.bottom());
            assert!(ruled >= tight + 8.0, "a rule: {ruled} after {tight}");
        }
        r.press("escape");
        r.press("f2");
        assert_eq!(r.has("edit-sound-dialog"), shown, "F2, {case}");
    }
}

/// F2 and the menu open the dialog on the sound, its name selected: typing replaces it.
#[gpui::test]
fn f2_opens_the_dialog_with_the_name_selected(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    let dialog = r.node("Edit sound");
    assert_eq!(dialog.role(), gpui::accesskit::Role::Dialog);
    assert_eq!(
        dialog.description(),
        Some("Everyone in Harbour sees the new name and icon.")
    );
    for words in [
        "2.1 s · added by Sam",
        "The clip stays as it is. To change the clip, add the sound again.",
        "preview",
        "Choose an icon",
        "Name",
        "Cancel",
        "Save",
        "Close",
    ] {
        assert!(r.named(words), "{words}");
    }
    assert_eq!(f32::from(r.bounds("dialog-panel").size.width), 400.0);
    assert!(
        r.nodes()
            .iter()
            .any(|(n, d, _)| n == "Name" && d == "8 / 24")
    );
    assert!(r.focused(|h| h.name.clone()), "the name has the focus");
    r.type_in("r");
    assert_eq!(r.typed(), "r", "the whole name was selected");

    let mut r = rig(cx, named());
    r.open();
    r.right_click("soundboard-tile-3");
    r.click(EDIT);
    assert!(r.has("edit-sound-dialog"));
    assert!(r.focused(|h| h.name.clone()));
    // Escape and Cancel close it, and the focus is on its tile again.
    r.press("escape");
    assert!(!r.has("edit-sound-dialog"));
    assert!(r.has("soundboard-picker"));
    assert!(r.focused(|h| h.grid.clone()));
    assert_eq!(r.ui(|u| u.selected), 3);
    r.press("f2");
    r.click("dialog-close-button");
    assert!(!r.has("edit-sound-dialog"));
    assert!(r.focused(|h| h.grid.clone()));
    assert!(r.ops().is_empty(), "{:?}", r.ops());
}

/// "Save" waits for a new name or icon that can be saved, and says what stands against a name.
#[gpui::test]
fn save_is_off_until_something_differs(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    let hint = "The clip stays as it is. To change the clip, add the sound again.";
    assert!(r.node("Save").is_disabled());
    r.press("enter");
    r.press("backspace");
    assert!(r.named("Give the sound a name.") && !r.named(hint));
    assert!(r.node("Save").is_disabled());
    r.type_in("AIRHORN ");
    assert!(r.named("There is already a sound called AIRHORN."));
    assert!(r.node("Save").is_disabled());
    assert!(r.nodes().iter().any(|(n, d, _)| {
        n == "Name" && d == "7 / 24. There is already a sound called AIRHORN."
    }));
    r.press("enter");
    r.set_name(" applause ");
    assert!(r.named(hint));
    assert!(r.node("Save").is_disabled(), "its own name, trimmed");
    assert!(r.edits().is_empty());
    r.set_name("Applause");
    assert!(!r.node("Save").is_disabled(), "its own name, written anew");
    r.press("enter");
    assert_eq!(r.edits(), [(0, "Applause".into(), "megaphone".into())]);
}

/// The icon is picked in the same popover as in the add dialog, and is saved alone.
#[gpui::test]
fn an_edit_can_change_the_icon_alone(cx: &mut TestAppContext) {
    let mut r = rig(
        cx,
        named_with(|cat| cat[2].icon = "from-a-newer-app".into()),
    );
    r.open_edit(3);
    r.click("add-sound-icon");
    assert!(r.has("add-sound-icon-popover"));
    r.press("escape");
    assert!(r.has("edit-sound-dialog"), "Escape closed the popover only");
    assert!(r.node("Save").is_disabled(), "the unknown icon is kept");
    r.click("add-sound-icon");
    r.press("right enter");
    assert!(r.focused(|h| h.icon.clone()));
    r.click("edit-sound-act");
    assert_eq!(r.edits(), [(0, "applause".into(), "bell".into())]);
}

/// A sound that shares its name with an older one says so when it is edited, not when it is looked at.
#[gpui::test]
fn save_says_a_shared_name_once_something_differs(cx: &mut TestAppContext) {
    let shared = |cat: &mut Vec<SoundEntry>| {
        cat[2].name = "boing".into();
        cat[2].suffix = 2;
        cat[2].edit_rev = 1;
    };
    let mut r = rig(cx, named_with(shared));
    r.open_edit(4);
    assert_eq!(r.typed(), "boing", "without the (2) of its tile");
    assert!(!r.named("There is already a sound called boing."));
    r.click("add-sound-icon");
    r.press("right enter");
    assert!(r.named("There is already a sound called boing."));
    assert!(r.node("Save").is_disabled());
}

/// Typing a name stops at 24 characters, and a paste is cut to the room there is, in both dialogs.
#[gpui::test]
fn edit_and_add_names_stop_at_24_characters(cx: &mut TestAppContext) {
    for add in [true, false] {
        let mut r = rig(cx, named());
        if add {
            r.open_add();
            r.load("tone.ogg", tone_ogg());
            r.focus(|h| h.name.clone());
            r.press("secondary-a");
        } else {
            r.open_edit(3);
        }
        r.type_in("abcdefghijklmnopqrstuvwxyz");
        assert_eq!(r.typed(), "abcdefghijklmnopqrstuvwx", "add {add}");
        assert!(
            r.nodes()
                .iter()
                .any(|(n, d, _)| n == "Name" && d == "24 / 24")
        );
        // Over the last two: room for two.
        r.press("shift-left shift-left");
        r.paste("1\n2345");
        assert_eq!(r.typed(), "abcdefghijklmnopqrstuv12", "add {add}");
        r.paste("6");
        assert_eq!(r.typed(), "abcdefghijklmnopqrstuv12", "no room");
        // An accent of two code points is one character and is not cut in two; spaces around do not count.
        r.press("secondary-a");
        r.paste("  abcdefghijklmnopqrstuvwe\u{301}y");
        assert_eq!(r.typed(), "abcdefghijklmnopqrstuvwe\u{301}", "add {add}");
        r.press("secondary-a");
        r.paste("vuvuzela");
        assert_eq!(r.typed(), "vuvuzela");
    }
}

/// While the answer is out nothing changes: the fields are off, the button says "Saving…", Escape and Cancel wait.
#[gpui::test]
fn saving_holds_still(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    let (answer, held) = tokio::sync::oneshot::channel();
    *r.sounds.edit_held.borrow_mut() = Some(held);
    r.open_edit(3);
    r.type_in("rimshot");
    r.press("enter");
    assert_eq!(r.edits(), [(0, "rimshot".into(), "megaphone".into())]);
    assert!(r.node("Saving…").is_disabled());
    assert!(!r.named("Save"));
    assert!(r.node("Choose an icon").is_disabled());
    assert!(r.node("Cancel").is_disabled() && r.node("Close").is_disabled());
    r.type_in("x");
    r.paste("x");
    r.click("add-sound-icon");
    r.press("enter escape");
    r.click("dialog-close-button");
    r.click("edit-sound-close");
    assert!(r.has("edit-sound-dialog") && !r.has("add-sound-icon-popover"));
    assert_eq!(r.typed(), "rimshot");
    assert_eq!(r.edits().len(), 1);
    // Not even a removal changes it under "Saving…": the answer says what became of the edit.
    r.put(removed(Some(MIRA)));
    assert!(r.named("Saving…") && !r.named("Mira removed this sound."));
    answer
        .send(Err(EditError::Removed { by: Some(MIRA) }))
        .unwrap();
    r.vcx.run_until_parked();
    assert!(r.named("Mira removed this sound."));
}

/// Saved: a toast, and the focus on the tile where the new name puts it, whether the list or the answer comes first.
#[gpui::test]
fn saved_closes_toasts_and_returns_to_the_tile(cx: &mut TestAppContext) {
    let saved = || named_with(|cat| cat[2].name = "rimshot".into());
    for list_first in [true, false] {
        let mut r = rig(cx, named());
        let (answer, held) = tokio::sync::oneshot::channel();
        *r.sounds.edit_held.borrow_mut() = Some(held);
        r.open_edit(3);
        r.type_in(" rimshot ");
        r.click("edit-sound-act");
        if list_first {
            r.put(saved());
        }
        answer.send(Ok(())).unwrap();
        r.vcx.run_until_parked();
        assert!(!r.has("edit-sound-dialog") && r.has("soundboard-picker"));
        assert_eq!(r.toast().as_deref(), Some("Saved rimshot"));
        assert!(r.focused(|h| h.grid.clone()));
        r.put(saved());
        assert_eq!(r.ui(|u| u.selected), 7, "list first: {list_first}");
        // The next key moves on from there.
        r.press("right");
        assert_eq!(r.ui(|u| u.selected), 8);
        r.put(named());
        assert_eq!(r.ui(|u| u.selected), 8);
    }
}

/// A favourite edited in the favourites goes back to the favourites; a search that no longer finds it is cleared.
#[gpui::test]
fn closing_finds_the_tile_in_its_section_and_past_a_search(cx: &mut TestAppContext) {
    let saved = || named_with(|cat| cat[1].name = "Aha".into());
    let mut r = rig(cx, named());
    r.open_edit(1);
    r.type_in("Aha");
    r.put(saved());
    r.press("enter");
    assert_eq!(r.ui(|u| u.selected), 0);

    let mut r = rig(cx, named());
    r.open();
    r.type_in("tada");
    r.press("tab right f2");
    assert_eq!(r.typed(), "tada");
    r.type_in("Aha");
    r.put(saved());
    r.press("enter");
    assert_eq!(r.ui(|u| u.query.clone()), "");
    assert!(r.focused(|h| h.grid.clone()));
    assert_eq!(r.ui(|u| u.selected), 2, "Aha is the server's first sound");
}

/// Every refusal keeps the dialog: its words, its buttons, whether the fields can still be changed, what they hold and
/// where the focus is.
#[gpui::test]
fn every_refusal_keeps_the_dialog_and_the_text(cx: &mut TestAppContext) {
    const FAILED: &str = "The sound couldn’t be saved. Try again.";
    let by = |by| EditError::Changed { by };
    // The error, its words, the button, whether that is off, whether the fields are on, the name, the state meanwhile.
    let rows = [
        (
            EditError::NameTaken,
            "There is already a sound called rimshot.",
            "Save",
            true,
            true,
            "rimshot",
            named(),
        ),
        (
            EditError::Offline,
            "You’re offline. Nothing was changed.",
            "Try again",
            false,
            true,
            "rimshot",
            named(),
        ),
        (
            EditError::TimedOut,
            "You can’t edit sounds while you’re timed out. Nothing was changed.",
            "Try again",
            false,
            true,
            "rimshot",
            named(),
        ),
        (
            EditError::Forbidden,
            "You can no longer edit sounds in Harbour.",
            "Close",
            false,
            false,
            "rimshot",
            named(),
        ),
        (
            EditError::Removed { by: Some(MIRA) },
            "Mira removed this sound.",
            "Close",
            false,
            false,
            "rimshot",
            named(),
        ),
        (
            EditError::Removed { by: None },
            "This sound was removed.",
            "Close",
            false,
            false,
            "rimshot",
            named(),
        ),
        // Removed by this account on another device: nobody else is named.
        (
            EditError::Removed { by: Some(ME) },
            "This sound was removed.",
            "Close",
            false,
            false,
            "rimshot",
            named(),
        ),
        (
            by(Some(MIRA)),
            "Mira just changed this sound. The fields now show that change.",
            "Save",
            true,
            true,
            "rim shot",
            changed(Some(MIRA)),
        ),
        (
            by(None),
            FAILED,
            "Save",
            true,
            true,
            "rim shot",
            changed(None),
        ),
        // This account's own earlier save: what was typed stays, on that version.
        (
            by(Some(ME)),
            FAILED,
            "Try again",
            false,
            true,
            "rimshot",
            changed(Some(ME)),
        ),
        // Somebody whose name is not known here.
        (
            by(Some(UserId([66; 16]))),
            "Somebody just changed this sound. The fields now show that change.",
            "Save",
            true,
            true,
            "rim shot",
            changed(Some(UserId([66; 16]))),
        ),
        (
            EditError::Other,
            "Dilla can’t tell if the sound was saved. Try again.",
            "Try again",
            false,
            true,
            "rimshot",
            named(),
        ),
    ];
    for (error, words, button, off, fields_on, name, meanwhile) in rows {
        let mut r = rig(cx, named());
        r.sounds.edit.set(Err(error));
        r.open_edit(3);
        r.type_in("rimshot");
        r.put(meanwhile);
        assert_eq!(r.typed(), "rimshot", "{error:?}: never under the hands");
        r.press("enter");
        let base = [(0, "rimshot".to_owned(), "megaphone".to_owned())];
        assert_eq!(r.edits(), base, "{error:?}");
        assert!(r.has("edit-sound-dialog"), "{error:?}");
        let alert = r.node(words);
        assert_eq!(alert.role(), gpui::accesskit::Role::Alert, "{error:?}");
        assert_eq!(r.node(button).is_disabled(), off, "{error:?}: {button}");
        assert_eq!(r.named("Cancel"), fields_on, "{error:?}: Cancel");
        // The header's own, and the footer's when nothing can be saved any more.
        let closes = r.nodes().iter().filter(|n| n.0 == "Close").count();
        assert_eq!(closes, if fields_on { 1 } else { 2 }, "{error:?}: Close");
        assert_eq!(r.typed(), name, "{error:?}");
        let icon = r.node("Choose an icon");
        assert_eq!(icon.is_disabled(), !fields_on, "{error:?}: the fields");
        if button == "Save" {
            assert!(r.focused(|h| h.name.clone()), "{error:?}: the name");
            r.type_in("z");
            assert_eq!(r.typed(), "z", "{error:?}: all of it was selected");
            assert!(!r.node("Save").is_disabled(), "{error:?}");
            r.press("enter");
            let base_rev = if name == "rim shot" { 4 } else { 0 };
            let icon = if name == "rim shot" {
                "zap"
            } else {
                "megaphone"
            };
            let next = (base_rev, "z".to_owned(), icon.to_owned());
            assert_eq!(r.edits()[1], next, "{error:?}: on the version shown");
        } else {
            assert!(r.focused(|h| h.act.clone()), "{error:?}: {button}");
            r.enter();
            assert_eq!(r.has("edit-sound-dialog"), fields_on, "{error:?}");
            assert_eq!(r.edits().len(), 1 + usize::from(fields_on), "{error:?}");
        }
        assert!(r.toast().is_none(), "{error:?}");
    }
}

/// An edit this device cannot judge yet has its number before its name and its editor. The dialog reads well without
/// them, and takes them when they come, unless something was typed meanwhile.
#[gpui::test]
fn a_newer_name_that_comes_after_the_refusal_is_shown(cx: &mut TestAppContext) {
    let failed = "The sound couldn’t be saved. Try again.";
    let told = "Mira just changed this sound. The fields now show that change.";
    let under =
        "Mira just changed this sound. It’s called rim shot now. Save to use yours instead.";
    for typed in [false, true] {
        let mut r = rig(cx, named());
        r.sounds.edit.set(Err(EditError::Changed { by: None }));
        r.open_edit(3);
        r.type_in("rimshot");
        r.put(named_with(|cat| cat[2].edit_rev = 4));
        r.press("enter");
        assert!(r.named(failed));
        assert_eq!(r.typed(), "applause", "as this device shows it");
        assert!(r.node("Save").is_disabled());
        if typed {
            r.type_in("bonk");
        }
        if typed {
            // Its name before it is known who gave it: nothing is said over what was typed.
            r.put(changed(None));
            assert!(r.named(failed));
        }
        r.put(changed(Some(MIRA)));
        assert_eq!(r.typed(), if typed { "bonk" } else { "rim shot" });
        // Review M5: what a save would replace is said before it can be saved over.
        assert_eq!((r.named(told), r.named(under)), (!typed, typed));
        assert!(!r.named(failed));
        if typed {
            assert!(r.focused(|h| h.name.clone()), "typing goes on");
            assert!(!r.node("Save").is_disabled());
        } else {
            assert!(r.node("Save").is_disabled());
            r.type_in("bonk");
        }
        r.press("enter");
        assert_eq!(r.edits()[1].0, 4);
    }
}

/// A save was stored and its answer lost, so the next one, with other words, comes second to this account's own. Nobody
/// is named, what was typed stays, and saving it again goes through. Unless somebody else was faster still.
#[gpui::test]
fn an_own_earlier_save_keeps_what_was_typed(cx: &mut TestAppContext) {
    for (latest, kept) in [(ME, true), (MIRA, false)] {
        let mut r = rig(cx, named());
        r.sounds.edit.set(Err(EditError::Other));
        r.open_edit(3);
        r.type_in("rimshot");
        r.press("enter");
        r.sounds.edit.set(Err(EditError::Changed { by: Some(ME) }));
        r.set_name("bonk");
        // On "Try again", where the refusal left the focus.
        r.enter();
        assert_eq!(r.edits()[1].0, 0);
        r.put(changed(Some(latest)));
        assert_eq!(r.typed(), if kept { "bonk" } else { "rim shot" });
        assert_eq!(r.named("The sound couldn’t be saved. Try again."), kept);
        let mira = "Mira just changed this sound. The fields now show that change.";
        assert_eq!(r.named(mira), !kept);
        if !kept {
            assert!(r.node("Save").is_disabled());
            continue;
        }
        r.sounds.edit.set(Ok(()));
        r.enter();
        let last = (4, "bonk".to_owned(), "megaphone".to_owned());
        assert_eq!(r.edits()[2], last);
        assert!(!r.has("edit-sound-dialog"));
        assert_eq!(r.toast().as_deref(), Some("Saved bonk"));
    }
}

/// The sound goes while the dialog is open: it says so before "Save" is pressed. Who did it may be known a moment later;
/// the words change for that once and then stay.
#[gpui::test]
fn a_removal_while_open_says_so(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    r.type_in("rimshot");
    r.put(removed(Some(MIRA)));
    assert!(r.named("Mira removed this sound."));
    assert!(r.focused(|h| h.act.clone()), "Close has the focus");
    assert!(r.named("2.1 s · added by Sam"), "what it was stays");
    assert_eq!(r.typed(), "rimshot");
    assert!(r.edits().is_empty());

    let mut r = rig(cx, named());
    r.open_edit(3);
    r.click("add-sound-icon");
    r.put(removed(None));
    assert!(r.named("This sound was removed."));
    assert!(!r.has("add-sound-icon-popover"), "no icon can be picked");
    assert!(r.focused(|h| h.act.clone()));
    r.put(removed(Some(MIRA)));
    assert!(r.named("Mira removed this sound."), "once");
    r.put(removed(Some(OTHER)));
    r.put(removed(None));
    assert!(r.named("Mira removed this sound."), "and no more");
}

/// Manage sounds is taken away while the dialog is open.
#[gpui::test]
fn a_lost_right_while_open_says_so(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    let mut s = named();
    s.communities[0].owner = OTHER;
    r.put(s);
    assert!(r.named("You can no longer edit sounds in Harbour."));
    assert!(!r.named("Cancel") && !r.named("Save"));
    assert!(r.focused(|h| h.act.clone()));
    r.enter();
    assert!(!r.has("edit-sound-dialog"));
    assert_eq!(r.ui(|u| u.selected), 3);
    assert!(r.focused(|h| h.grid.clone()), "back on its tile");
}

/// Closed after a removal, the focus goes to the tile that took the sound's place in its section; without one, to the
/// search field.
#[gpui::test]
fn closing_after_a_removal_goes_to_the_tile_that_took_its_place(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    r.put(removed(Some(MIRA)));
    r.enter();
    assert!(r.focused(|h| h.grid.clone()));
    assert_eq!(r.ui(|u| u.selected), 3);
    assert!(r.named("play boing"));

    // tada is last in both sections: nothing takes its place in either.
    for index in [1, 8] {
        let mut r = rig(cx, named());
        r.open_edit(index);
        r.put(named_with(|cat| {
            cat.remove(1);
        }));
        r.press("escape");
        assert!(!r.has("edit-sound-dialog"));
        assert!(r.focused(|h| h.search.clone()), "tile {index}");
    }
}

/// [`named`] after the call ended (`next`: while this device moves to another channel), or in another call.
fn elsewhere(how: &str) -> AppState {
    let mut s = named();
    match how {
        "over" => s.voice.call = OwnCall::default(),
        "moving" => {
            s.voice.call = OwnCall {
                next: Some(ChannelId([13; 16])),
                ..OwnCall::default()
            }
        }
        _ => s.voice.call.call_id = Some([77; 16]),
    }
    s
}

/// The call ends, moves or becomes another one. The picker, its menu, the remove dialog and an add or edit dialog with
/// nothing in it close, and none of them stands open again in the next call.
#[gpui::test]
fn the_end_of_the_call_closes_what_holds_no_work(cx: &mut TestAppContext) {
    for how in ["over", "moving"] {
        for what in ["picker", "menu", "remove", "add", "edit"] {
            let mut r = rig(cx, named());
            match what {
                "add" => r.open_add(),
                "edit" => r.open_edit(3),
                _ => r.open(),
            }
            if matches!(what, "menu" | "remove") {
                r.right_click("soundboard-tile-3");
            }
            if what == "remove" {
                r.click("menu-item-soundboard-menu-remove");
            }
            let closed =
                |r: &mut Rig| !r.has("dialog-panel") && !r.has("soundboard-picker") && !r.has(EDIT);
            assert!(!closed(&mut r), "{what}");
            r.put(elsewhere(how));
            assert!(closed(&mut r), "{what}, {how}");
            r.put(named());
            assert!(closed(&mut r), "{what}, {how}, in the next call");
        }
    }
}

/// An edit that is not saved stays when its call is over, and is saved from there; it does not come back once closed.
#[gpui::test]
fn an_unsaved_edit_outlives_the_call(cx: &mut TestAppContext) {
    for how in ["over", "moving", "another"] {
        let mut r = rig(cx, named());
        r.open_edit(3);
        r.type_in("rimshot");
        r.put(elsewhere(how));
        assert!(r.has("edit-sound-dialog"), "{how}");
        assert_eq!(r.typed(), "rimshot");
        assert!(r.focused(|h| h.name.clone()), "{how}: typing goes on");
        // A preview goes through a call's player.
        assert_eq!(r.node("preview").is_disabled(), how != "another");
        r.click("edit-sound-preview");
        assert_eq!(r.ops().is_empty(), how != "another");
        // As typed at the end of the call: no later state closes it under the hands.
        r.set_name("applause");
        r.put(elsewhere(how));
        assert!(r.has("edit-sound-dialog"), "{how}");
        r.set_name("rimshot");
        r.click("edit-sound-act");
        assert_eq!(r.edits(), [(0, "rimshot".into(), "megaphone".into())]);
        assert_eq!(r.toast().as_deref(), Some("Saved rimshot"));
        assert!(!r.has("edit-sound-dialog") && !r.has("soundboard-picker"));
        r.put(named());
        assert!(!r.has("edit-sound-dialog") && !r.has("soundboard-picker"));
        assert!(r.ui(|u| u.edit.is_none()));
    }
}

/// The call ends while an edit saves: the dialog waits for the answer and says it, and a dialog opened since is not
/// touched by it.
#[gpui::test]
fn a_save_under_way_outlives_the_call(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    let (answer, held) = tokio::sync::oneshot::channel();
    *r.sounds.edit_held.borrow_mut() = Some(held);
    r.open_edit(3);
    r.type_in("rimshot");
    r.press("enter");
    r.put(elsewhere("over"));
    assert!(r.named("Saving…"));
    // Review M4: the button that says it has no focus, so it is read out too.
    let said = r
        .vcx
        .update(|window, cx| dilla_desktop_ui::a11y::last_announcement(window, cx));
    assert_eq!(said.as_deref(), Some("Saving…"));
    answer.send(Err(EditError::NameTaken)).unwrap();
    r.vcx.run_until_parked();
    assert!(r.named("There is already a sound called rimshot."));
    assert_eq!(r.typed(), "rimshot");
    r.press("escape");
    assert!(!r.has("edit-sound-dialog"), "it can be given up");
    // Nothing takes the focus in the next call for the dialog that closed without one.
    r.put(named());
    assert!(!r.focused(|h| h.button.clone()));
}

/// A chosen file, with its trim, icon and name, stays when the call is over, and is added from there. The picker opens
/// in no other call for it.
#[gpui::test]
fn a_chosen_sound_outlives_the_call(cx: &mut TestAppContext) {
    for how in ["over", "moving", "another"] {
        let mut r = rig(cx, named());
        r.open_add();
        r.load("tone.ogg", tone_ogg());
        r.focus(|h| h.end.clone());
        r.press("left");
        r.set_name("vuvuzela");
        r.put(elsewhere(how));
        assert!(r.has("add-sound-dialog"), "{how}");
        assert_eq!((r.typed(), r.selection()), ("vuvuzela".into(), (0, 9_900)));
        let play = r.node("Play the selection");
        assert_eq!(play.is_disabled(), how != "another");
        r.focus(|h| h.wave.clone());
        r.press("space");
        assert_eq!(r.ops().is_empty(), how != "another", "{:?}", r.ops());
        r.sounds.add.set(Err(AddError::Limit));
        r.click("add-sound-submit");
        assert!(r.named("This server already has 48 sounds."));
        r.put(named());
        assert!(r.has("add-sound-dialog"), "in the next call");
        r.sounds.add.set(Ok(asset(99)));
        r.click("add-sound-submit");
        assert_eq!(r.toast().as_deref(), Some("Added vuvuzela"));
        assert!(!r.has("add-sound-dialog") && !r.has("soundboard-picker"));
    }
}

/// A file still being read when the call ends counts as chosen.
#[gpui::test]
fn a_file_being_read_outlives_the_call(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_add();
    let (w, wav) = (r.w, tone_wav(2_000));
    r.vcx.update(|_, cx| {
        sb::add::load_bytes(w, "short.wav", wav, cx);
        voice::sync(w, Arc::new(elsewhere("over")), None, cx);
    });
    r.vcx.run_until_parked();
    r.redraw();
    assert!(r.has("add-sound-wave"));
    assert_eq!(r.typed(), "short");
}

/// Review M1: the answer of an add, or a file read for one, changes nothing in an add dialog opened since.
#[gpui::test]
fn an_old_adds_answer_leaves_a_newer_dialog(cx: &mut TestAppContext) {
    for (result, said) in [
        (Ok(asset(99)), "Added vuvuzela"),
        (Err(AddError::Limit), "This server already has 48 sounds."),
    ] {
        let mut r = rig(cx, named());
        let (answer, held) = tokio::sync::oneshot::channel();
        *r.sounds.add_held.borrow_mut() = Some(held);
        r.open_add();
        r.load("tone.ogg", tone_ogg());
        r.set_name("vuvuzela");
        r.click("add-sound-submit");
        assert!(r.named("Adding…"));
        let w = r.w;
        r.vcx
            .update(|window, cx| sb::add::open(w, COMMUNITY, window, cx));
        r.load("short.wav", tone_wav(2_000));
        assert_eq!(r.typed(), "short");
        answer.send(result).unwrap();
        r.vcx.run_until_parked();
        assert_eq!(r.toast().as_deref(), Some(said));
        assert!(r.has("add-sound-dialog"));
        assert_eq!(r.typed(), "short");
        assert!(!r.has("add-sound-error"));
    }
}

/// Review I1: a save that may have landed is never followed by "Nothing was changed", until the sound was read again.
#[gpui::test]
fn offline_after_an_unsure_save_stays_unsure(cx: &mut TestAppContext) {
    let unsure = "Dilla can’t tell if the sound was saved. Try again.";
    let offline = "You’re offline. Nothing was changed.";
    let mut r = rig(cx, named());
    r.sounds.edit.set(Err(EditError::Other));
    r.open_edit(3);
    r.type_in("rimshot");
    r.press("enter");
    assert!(r.named(unsure));
    r.sounds.edit.set(Err(EditError::Offline));
    let mut last = r.found(unsure).0;
    for name in ["rimshot", "rimshot", "bonk"] {
        r.set_name(name);
        r.click("edit-sound-act");
        assert!(r.named(unsure) && !r.named(offline), "{name}");
        // Review M4: the same words again are a new alert, so a screen reader says them again.
        let now = r.found(unsure).0;
        assert_ne!(now, last);
        last = now;
    }
    // Refused by the instance after the sound was read again: what the earlier save did is known.
    r.sounds.edit.set(Err(EditError::NameTaken));
    r.click("edit-sound-act");
    r.sounds.edit.set(Err(EditError::Offline));
    r.type_in("vuvuzela");
    r.click("edit-sound-act");
    assert!(r.named(offline) && !r.named(unsure));
}

/// Review M3: near 24 characters an input method composes a word with as many letters as it takes, and the word it
/// commits is kept, or cut to the room there is. The letters never stay behind.
#[gpui::test]
fn an_input_method_composes_past_24_characters(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    for add in [true, false] {
        for (before, word, after) in [
            (
                "abcdefghijklmnopqrstuv",
                "中国",
                "abcdefghijklmnopqrstuv中国",
            ),
            (
                "abcdefghijklmnopqrstuvw",
                "中国",
                "abcdefghijklmnopqrstuvw中",
            ),
            (
                "abcdefghijklmnopqrstuvwx",
                "中国",
                "abcdefghijklmnopqrstuvwx",
            ),
        ] {
            let mut r = rig(cx, named());
            if add {
                r.open_add();
                r.load("tone.ogg", tone_ogg());
            } else {
                r.open_edit(3);
            }
            r.set_name(before);
            let input = r.name_field();
            for letters in ["z", "zhong", "zhongguo"] {
                r.vcx.update(|window, cx| {
                    input.update(cx, |s, cx| {
                        s.replace_and_mark_text_in_range(None, letters, None, window, cx);
                    });
                });
                r.redraw();
                assert_eq!(r.typed(), format!("{before}{letters}"), "add {add}");
                // Longer than a name for that moment: it is not saved so.
                let long = r.typed().chars().count() > 24;
                let save = if add { "Add sound" } else { "Save" };
                let off = r.nodes_called(save).iter().all(|n| n.is_disabled());
                assert_eq!(off, long, "add {add}: {letters}");
            }
            r.vcx.update(|window, cx| {
                input.update(cx, |s, cx| s.replace_text_in_range(None, word, window, cx));
            });
            r.redraw();
            assert_eq!(r.typed(), after, "add {add}");
        }
    }
}

/// Somebody's version takes the place of what was typed, and undo brings that back.
#[gpui::test]
fn undo_brings_back_the_name_a_newer_version_replaced(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    let by = Some(MIRA);
    r.sounds.edit.set(Err(EditError::Changed { by }));
    r.open_edit(3);
    r.type_in("rimshot");
    r.press("enter");
    r.put(changed(by));
    assert_eq!(r.typed(), "rim shot");
    r.press("secondary-z");
    assert_eq!(r.typed(), "rimshot");
    r.click("edit-sound-act");
    assert_eq!(r.edits()[1], (4, "rimshot".into(), "zap".into()));
}

/// Past the limit in the middle of the name, what was typed there goes, not the name's end, and the cursor stays.
#[gpui::test]
fn typing_in_a_full_name_takes_nothing_from_its_end(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    r.type_in("abcdefghijklmnopqrstuvwx");
    r.press("left left");
    r.type_in("1");
    r.redraw();
    assert_eq!(r.typed(), "abcdefghijklmnopqrstuvwx");
    r.press("backspace");
    r.type_in("2");
    assert_eq!(r.typed(), "abcdefghijklmnopqrstu2wx");
}

/// Deafened, the picker closes and the dialog stays; closed, it gives the focus to the panel's button.
#[gpui::test]
fn closing_without_the_picker_goes_to_the_button(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open_edit(3);
    let mut s = named();
    s.voice.self_deaf = true;
    r.put(s);
    assert!(r.has("edit-sound-dialog") && !r.has("soundboard-picker"));
    r.press("escape");
    assert!(!r.has("edit-sound-dialog") && !r.has("soundboard-picker"));
    assert!(r.focused(|h| h.button.clone()));
}

/// The clip's row plays the sound to this device only, and what plays from it ends with the dialog.
#[gpui::test]
fn the_edit_dialog_previews_here_only(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    *r.sounds.clips.borrow_mut() = Arc::new(|_| Some(Arc::from(vec![1i16; 4])));
    r.open_edit(3);
    r.click("edit-sound-preview");
    assert_eq!(r.ops(), [Op::PreviewSound(asset(3)), Op::PreviewStarted(4)]);
    r.press("escape");
    assert_eq!(r.ops().last(), Some(&Op::StopPreview));
}

/// Mira's account in the same server and call: who signs in after this one signed out.
fn miras() -> AppState {
    let mut s = named();
    s.account.user_id = Some(MIRA);
    // She may add sounds as well.
    s.communities[0].owner = MIRA;
    s
}

impl Rig<'_> {
    /// Mira's state comes to the window: after a sign-out let go of its voice area as of a released client's
    /// (`signed_out`), or without one, where only the dialogs' own owner stands in the way.
    fn mira_comes(&mut self, signed_out: bool) {
        let (w, sounds) = (self.w, self.sounds.clone());
        if signed_out {
            self.vcx
                .update(|_, cx| voice::window_released_for_tests(w, cx));
            assert!(self.vcx.update(|_, cx| sb::ui_of(w, cx).is_none()));
            self.vcx.update(|_, cx| sb::set_test_sounds(w, sounds, cx));
        }
        self.put(miras());
    }

    fn no_dialog(&mut self) -> bool {
        !self.has("add-sound-dialog")
            && !self.has("edit-sound-dialog")
            && self.ui(|u| u.add.is_none() && u.edit.is_none())
    }

    /// How many sounds were sent, and whether a preview plays.
    fn sent(&self) -> (usize, bool) {
        let ops = self.ops();
        let sends = |o: &&Op| matches!(o, Op::Add { .. } | Op::Edit { .. });
        let last = ops.iter().rev().find(|o| {
            matches!(
                o,
                Op::PreviewClip(_) | Op::PreviewSound(_) | Op::PreviewStarted(_) | Op::StopPreview
            )
        });
        let playing = last.is_some_and(|o| *o != Op::StopPreview);
        (ops.iter().filter(sends).count(), playing)
    }
}

/// A chosen sound stays when its call is over, but never for another account: it is gone after a sign-out, its preview
/// is stopped, and the next person's window shows, says and sends nothing of it.
#[gpui::test]
fn a_chosen_sound_does_not_outlive_its_account(cx: &mut TestAppContext) {
    for signed_out in [true, false] {
        for over in [true, false] {
            let mut r = rig(cx, named());
            r.open_add();
            r.load("tone.ogg", tone_ogg());
            r.set_name("vuvuzela");
            r.focus(|h| h.wave.clone());
            r.press("space");
            assert!(r.sent().1, "it plays");
            if over {
                r.put(elsewhere("over"));
                assert!(r.has("add-sound-dialog"));
            }
            r.mira_comes(signed_out);
            assert!(r.no_dialog(), "{signed_out}, {over}");
            assert_eq!(r.toast(), None);
            if signed_out {
                assert_eq!(r.sent(), (0, false));
            }
            // Her own dialog starts empty.
            r.open_add();
            assert!(!r.has("add-sound-wave"));
        }
    }
}

/// An edit goes with its account too, also one that only waits to be saved.
#[gpui::test]
fn an_unsaved_edit_does_not_outlive_its_account(cx: &mut TestAppContext) {
    for signed_out in [true, false] {
        for over in [true, false] {
            let mut r = rig(cx, named());
            r.open_edit(3);
            r.type_in("rimshot");
            if over {
                r.put(elsewhere("over"));
                assert!(r.has("edit-sound-dialog"));
            }
            r.mira_comes(signed_out);
            assert!(r.no_dialog(), "{signed_out}, {over}");
            assert_eq!((r.toast(), r.sent().0), (None, 0));
        }
    }
}

/// What is under way for a dialog when its account signs out ends in silence, also while the next account has a dialog
/// of its own open: a file being read, an add and a save.
#[gpui::test]
fn an_answer_for_another_account_is_not_told(cx: &mut TestAppContext) {
    for signed_out in [true, false] {
        // The file is still being read.
        let mut r = rig(cx, named());
        r.open_add();
        let (w, wav, sounds) = (r.w, tone_wav(2_000), r.sounds.clone());
        r.vcx.update(|window, cx| {
            sb::add::load_bytes(w, "short.wav", wav, cx);
            if signed_out {
                voice::window_released_for_tests(w, cx);
                sb::set_test_sounds(w, sounds, cx);
            }
            voice::sync(w, Arc::new(miras()), None, cx);
            sb::add::open(w, COMMUNITY, window, cx);
        });
        r.vcx.run_until_parked();
        r.redraw();
        assert!(r.has("add-sound-dialog") && !r.has("add-sound-wave"));

        for result in [Ok(asset(99)), Err(AddError::Limit)] {
            let mut r = rig(cx, named());
            let (answer, held) = tokio::sync::oneshot::channel();
            *r.sounds.add_held.borrow_mut() = Some(held);
            r.open_add();
            r.load("tone.ogg", tone_ogg());
            r.set_name("vuvuzela");
            r.click("add-sound-submit");
            r.mira_comes(signed_out);
            assert!(r.no_dialog());
            r.open_add();
            answer.send(result).unwrap();
            r.vcx.run_until_parked();
            assert_eq!(r.toast(), None);
            assert!(r.has("add-sound-dialog") && !r.has("add-sound-error"));
            assert!(r.ui(|u| u.flash.is_none()));
        }

        for result in [Ok(()), Err(EditError::NameTaken)] {
            let mut r = rig(cx, named());
            let (answer, held) = tokio::sync::oneshot::channel();
            *r.sounds.edit_held.borrow_mut() = Some(held);
            r.open_edit(3);
            r.type_in("rimshot");
            r.press("enter");
            r.mira_comes(signed_out);
            assert!(r.no_dialog());
            // Only the dialogs' numbers tell her edit of the same sound from the other account's.
            r.open_edit(3);
            r.type_in("bonk");
            answer.send(result).unwrap();
            r.vcx.run_until_parked();
            r.redraw();
            assert_eq!(r.toast(), None);
            assert!(r.has("edit-sound-dialog") && r.typed() == "bonk");
            assert!(r.ui(|u| u.edit.is_some()));
            assert!(!r.named("There is already a sound called rimshot."));
        }

        for result in [Ok(()), Err(RemoveError::Forbidden)] {
            let mut r = rig(cx, named());
            let (answer, held) = tokio::sync::oneshot::channel();
            *r.sounds.remove_held.borrow_mut() = Some(held);
            r.open_remove("soundboard-tile-3");
            r.click("soundboard-remove-confirm");
            r.mira_comes(signed_out);
            if signed_out {
                r.open_remove("soundboard-tile-4");
            }
            let before = r.ui(|u| u.remove.clone());
            answer.send(result).unwrap();
            r.vcx.run_until_parked();
            assert_eq!(r.toast(), None);
            assert_eq!(r.ui(|u| u.remove.clone()), before);
        }

        // The system's file window is still open.
        let file = std::env::temp_dir().join(format!(
            "dilla-late-file-{}-{signed_out}.wav",
            std::process::id()
        ));
        std::fs::write(&file, tone_wav(2_000)).unwrap();
        for hers in [true, false] {
            let mut r = rig(cx, named());
            r.open_add();
            r.click("add-sound-choose");
            assert!(r.vcx.did_prompt_for_paths());
            if hers {
                r.mira_comes(signed_out);
                r.open_add();
            }
            let path = file.clone();
            r.vcx.simulate_path_prompt_response(|_| Some(vec![path]));
            r.vcx.run_until_parked();
            r.redraw();
            // The file goes into the dialog that asked for it, and into no other.
            assert_eq!(r.has("add-sound-wave"), !hers, "{signed_out}");
        }
        std::fs::remove_file(&file).unwrap();
    }
}

/// An older remove's answer is told in a toast and leaves the remove dialog opened since, as an add's does.
#[gpui::test]
fn an_old_removes_answer_leaves_a_newer_dialog(cx: &mut TestAppContext) {
    for (result, said) in [
        (Ok(()), "Removed applause"),
        (
            Err(RemoveError::Forbidden),
            "You can no longer remove this sound.",
        ),
    ] {
        let mut r = rig(cx, named());
        let (answer, held) = tokio::sync::oneshot::channel();
        *r.sounds.remove_held.borrow_mut() = Some(held);
        r.open_remove("soundboard-tile-3");
        r.click("soundboard-remove-confirm");
        // The move closes the first one.
        r.put(elsewhere("moving"));
        assert!(r.ui(|u| u.remove.is_none()));
        r.put(named());
        r.open_remove("soundboard-tile-4");
        let newer = r.ui(|u| u.remove.clone());
        answer.send(result).unwrap();
        r.vcx.run_until_parked();
        assert_eq!(r.toast().as_deref(), Some(said));
        assert_eq!(r.ui(|u| u.remove.clone()), newer);
    }
}

/// A dialog that is still open when its server is gone keeps the server's name, says that nothing can be done there any
/// more, and sends nothing.
#[gpui::test]
fn a_dialog_says_that_its_server_is_gone(cx: &mut TestAppContext) {
    for catalog in [true, false] {
        let gone = || {
            let mut s = elsewhere("over");
            s.communities.clear();
            if !catalog {
                s.soundboard.catalogs.clear();
            }
            s
        };
        let mut r = rig(cx, named());
        r.open_add();
        r.load("tone.ogg", tone_ogg());
        r.set_name("vuvuzela");
        r.put(gone());
        assert!(r.has("add-sound-dialog"));
        assert!(r.named("You can no longer add sounds here."));
        assert!(r.node("Add sound").is_disabled());
        r.click("add-sound-submit");
        r.focus(|h| h.name.clone());
        r.press("enter");
        assert_eq!(r.sent().0, 0);
        // Back in the server, it can be added.
        r.put(elsewhere("over"));
        assert!(!r.named("You can no longer add sounds here."));
        r.sounds.add.set(Ok(asset(99)));
        r.click("add-sound-submit");
        assert_eq!(r.toast().as_deref(), Some("Added vuvuzela"));

        let mut r = rig(cx, named());
        r.open_edit(3);
        r.type_in("rimshot");
        r.put(gone());
        assert!(r.named("You can no longer edit sounds in Harbour."));
        assert!(!r.named("This sound was removed."));
        let lead = "Everyone in Harbour sees the new name and icon.";
        let described = |r: &mut Rig| r.nodes().iter().any(|(_, d, _)| d == lead);
        assert!(described(&mut r));
        r.click("edit-sound-act");
        assert!(!r.has("edit-sound-dialog"));
        assert_eq!(r.sent().0, 0);
    }
}

/// The picker's search, its selected tile and its menu go with the account as well.
#[gpui::test]
fn the_picker_does_not_outlive_its_account(cx: &mut TestAppContext) {
    let mut r = rig(cx, named());
    r.open();
    r.type_in("drum");
    assert_eq!(r.ui(|u| u.query.clone()), "drum");
    r.mira_comes(true);
    assert!(!r.has("soundboard-picker"));
    assert!(r.ui(|u| u.query.is_empty() && u.selected == 0));
}

/// Signing out in one window leaves another account's dialog in its own; a window that closes keeps nothing.
#[gpui::test]
fn another_windows_dialog_stays(cx: &mut TestAppContext) {
    let mut other = cx.clone();
    let mut one = rig(cx, named());
    let mut two = rig(&mut other, miras());
    one.open_edit(3);
    one.type_in("rimshot");
    two.open_add();
    two.load("tone.ogg", tone_ogg());
    two.set_name("vuvuzela");
    one.mira_comes(true);
    assert!(one.no_dialog());
    two.redraw();
    assert!(two.has("add-sound-dialog"));
    assert_eq!(two.typed(), "vuvuzela");
    let w = two.w;
    two.vcx
        .update(|_, cx| dilla_desktop::windows::on_closed(cx, w));
    assert!(two.vcx.update(|_, cx| sb::ui_of(w, cx).is_none()));
}
