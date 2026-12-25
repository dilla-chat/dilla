//! The soundboard (soundboard plan, Tasks 9 and 10; interface spec `2026-12-12-soundboard-design.md`).
//!
//! - [`clip`]: a picked file decoded, trimmed and levelled into the canonical clip, and its waveform for the dialog.
//! - [`player`]: plays the call's sounds and the previews into the call's own speaker mix.
//! - [`picker`]: the voice panel's third button, its picker (search, favourites, the server's sounds, the footer), the
//!   tile menu and the remove dialog.
//! - [`add`]: the add dialog (choose a file, trim, icon and name, adding).
//! - [`waveform`]: the add dialog's waveform with its two handles.
//!
//! Each window keeps its own [`SoundboardUi`]. What the picker shows is read from the window's voice area
//! ([`crate::screens::voice::ui_of`]): the call's community, its catalog, who plays what, the press notice and the slider.
//! What it does goes through the window's client ([`Via`]); nothing here logs a name, an icon, an id or a clip.

pub mod add;
pub mod clip;
pub mod picker;
pub mod player;
pub mod waveform;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use dilla_client::features::soundboard::{AddError, AssetId, NewSound, RemoveError, Soundboard};
use dilla_client::state::soundboard::SoundEntry;
use dilla_client::state::{AppState, CommunityId};
use gpui::{App, Bounds, Entity, FocusHandle, Focusable, Global, Pixels, Subscription, WindowId};
use gpui_component::input::InputState;

use crate::screens::voice;

/// The soundboard's metrics (interface spec, The picker, A sound tile, Adding a sound).
pub mod m {
    /// The picker: 380px wide, 8px from the sidebar's left edge and above the panel, 10px padding, 12px between parts.
    pub const PICKER_W: f32 = 380.0;
    pub const PICKER_INSET: f32 = 8.0;
    pub const PICKER_PAD: f32 = 10.0;
    pub const PICKER_GAP: f32 = 12.0;
    /// The search field: 30px, 10px sides, a 13px glyph 8px before the text.
    pub const SEARCH_H: f32 = 30.0;
    pub const SEARCH_PAD_X: f32 = 10.0;
    pub const SEARCH_GLYPH: f32 = 13.0;
    pub const SEARCH_GAP: f32 = 8.0;
    /// A section: its micro label (14px line), then its grid, 6px apart.
    pub const SECTION_GAP: f32 = 6.0;
    pub const LABEL_LH: f32 = 14.0;
    pub const LABEL_TRACKING: f32 = 0.12;
    /// The tiles: two a row, 6px apart, 34px tall, 8px sides, a 14px icon 6px before the name, a 10px star.
    /// 2 columns: Jonas 2026-12-14, over soundboard.html's three (`repeat(3, minmax(0, 1fr))`): each tile is half the
    /// picker's content width less half the gap, so names show whole more often. Height and icon stay the design's.
    pub const COLUMNS: usize = 2;
    pub const TILE_GAP: f32 = 6.0;
    pub const TILE_H: f32 = 34.0;
    pub const TILE_PAD_X: f32 = 8.0;
    pub const TILE_INNER_GAP: f32 = 6.0;
    pub const TILE_GLYPH: f32 = 14.0;
    pub const TILE_STAR: f32 = 10.0;
    /// The star toggle and the preview control a hovered tile shows at its right: 18px each, a 12px glyph.
    pub const TILE_CONTROL: f32 = 18.0;
    pub const TILE_CONTROL_GLYPH: f32 = 12.0;
    /// The playing tile's progress line along its bottom.
    pub const PROGRESS_H: f32 = 2.0;
    /// The list scrolls inside the popover past about six rows.
    pub const LIST_ROWS: f32 = 6.0;
    /// The footer: a hairline, 10px above its row, 8px gaps, a 14px glyph, the percentage 30px wide, "Add sound" 28px tall
    /// with 10px sides and a 12px glyph.
    pub const FOOT_PAD_T: f32 = 10.0;
    pub const FOOT_GAP: f32 = 8.0;
    pub const FOOT_GLYPH: f32 = 14.0;
    pub const PERCENT_W: f32 = 30.0;
    pub const ADD_H: f32 = 28.0;
    pub const ADD_PAD_X: f32 = 10.0;
    pub const ADD_GLYPH: f32 = 12.0;
    pub const ADD_GAP: f32 = 6.0;
    /// No sounds yet: the pads tile (40px, an 18px glyph), 24px of padding, 10px between its lines.
    pub const EMPTY_TILE: f32 = 40.0;
    pub const EMPTY_GLYPH: f32 = 18.0;
    pub const EMPTY_PAD: f32 = 24.0;
    pub const EMPTY_GAP: f32 = 10.0;
    /// The add dialog: 400px wide, 16px between its parts.
    pub const DIALOG_W: f32 = 400.0;
    pub const DIALOG_GAP: f32 = 16.0;
    /// The drop area: 168px tall, dashed, a 20px upload glyph, 10px between its lines.
    pub const DROP_H: f32 = 168.0;
    pub const DROP_GLYPH: f32 = 20.0;
    pub const DROP_GAP: f32 = 10.0;
    /// The file row: a 14px file glyph, 8px gaps.
    pub const FILE_GLYPH: f32 = 14.0;
    pub const ROW_GAP: f32 = 8.0;
    /// The waveform: 76px tall, its bars 2px wide, its handles 8x24px, the playhead 1px.
    pub const WAVE_H: f32 = 76.0;
    pub const WAVE_BARS: usize = 96;
    pub const BAR_W: f32 = 2.0;
    pub const HANDLE_W: f32 = 8.0;
    pub const HANDLE_H: f32 = 24.0;
    pub const PLAYHEAD_W: f32 = 1.0;
    /// Under the waveform: the round play button (26px, a 12px glyph).
    pub const PLAY_BTN: f32 = 26.0;
    pub const PLAY_GLYPH: f32 = 12.0;
    /// The icon button (34px square, a 16px glyph) and its popover: 24 icons, eight a row in 30px cells, 6px padding.
    pub const ICON_BTN: f32 = 34.0;
    pub const ICON_BTN_GLYPH: f32 = 16.0;
    pub const ICON_CELL: f32 = 30.0;
    pub const ICON_CELL_GLYPH: f32 = 15.0;
    pub const ICON_COLS: usize = 8;
    pub const ICON_POP_PAD: f32 = 6.0;
    pub const ICON_POP_GAP: f32 = 4.0;
    /// The name field: 34px tall, 10px sides.
    pub const NAME_H: f32 = 34.0;
    pub const NAME_PAD_X: f32 = 10.0;
    /// The note's glyph.
    pub const NOTE_GLYPH: f32 = 12.0;
    pub const NOTE_GAP: f32 = 6.0;
    /// The handles move 0.1 s a key press, 1 s with Shift.
    pub const STEP_MS: u32 = 100;
    pub const STEP_SHIFT_MS: u32 = 1_000;
}

/// The most sounds a server holds (spec § Limits): at this many live references "Add sound" is disabled.
pub const CAP: u32 = 48;

/// What the picker's window remembers between frames.
#[derive(Default)]
pub struct SoundboardUi {
    /// The picker is open.
    pub open: bool,
    /// The grid's selected tile (its roving stop), an index into the tiles shown.
    pub selected: usize,
    /// The tile under the pointer, an index into the tiles shown: its star toggle and preview control take their place
    /// in the tile's row, so its name ends in an ellipsis before them.
    pub hovered: Option<usize>,
    /// The search field's text.
    pub query: String,
    pub(crate) button_focus: Option<FocusHandle>,
    pub(crate) grid_focus: Option<FocusHandle>,
    pub(crate) search: Option<Entity<InputState>>,
    _search_events: Option<Subscription>,
    /// The button's bounds as last drawn: a press on it is its own toggle, not a press outside.
    pub(crate) button_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Each tile's bounds as last drawn, by its index: a menu opened from the keyboard hangs from its tile.
    pub(crate) tile_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// The tile menu, while open.
    pub menu: Option<picker::TileMenu>,
    /// The remove dialog, while open.
    pub remove: Option<picker::RemoveDialog>,
    /// The add dialog, while open.
    pub add: Option<add::AddDialog>,
    /// The sound just added: its tile flashes once (`sFlash`).
    pub flash: Option<(AssetId, Instant)>,
    /// The picker takes the focus at its next draw (it opened again after an add, not by a press).
    pub(crate) focus_picker: bool,
    /// Counts the previews: every press of one, every stop and every close of the picker raises it, so a clip read for an
    /// older press starts nothing ([`preview_read`]).
    previews: u64,
    /// The press notice a wake-up is already set for.
    pub(crate) notice_wake: Option<Instant>,
    #[cfg(feature = "test-hooks")]
    test: Option<Rc<TestSounds>>,
}

impl SoundboardUi {
    /// The picker closes with its menu, and a preview whose clip is still being read does not start any more.
    pub(crate) fn shut(&mut self) {
        self.open = false;
        self.menu = None;
        self.previews += 1;
    }
}

#[derive(Default)]
struct Areas {
    windows: HashMap<WindowId, SoundboardUi>,
}

impl Global for Areas {}

/// `window`'s soundboard, once it drew.
pub fn ui_of(window: WindowId, cx: &App) -> Option<&SoundboardUi> {
    cx.try_global::<Areas>()?.windows.get(&window)
}

/// `window`'s soundboard, made on first use.
pub fn ui_mut(window: WindowId, cx: &mut App) -> &mut SoundboardUi {
    cx.default_global::<Areas>()
        .windows
        .entry(window)
        .or_default()
}

/// Tests: the focus handles of `window`'s button, search field, grid and the add dialog's name field.
#[derive(Clone, Default)]
pub struct Handles {
    pub button: Option<FocusHandle>,
    pub search: Option<FocusHandle>,
    pub grid: Option<FocusHandle>,
    pub name: Option<FocusHandle>,
    pub icon: Option<FocusHandle>,
    pub start: Option<FocusHandle>,
    pub end: Option<FocusHandle>,
    pub wave: Option<FocusHandle>,
}

/// The focus handles of `window`'s soundboard (what holds the focus is checked against these).
pub fn handles(window: WindowId, cx: &App) -> Handles {
    let Some(ui) = ui_of(window, cx) else {
        return Handles::default();
    };
    let add = ui.add.as_ref();
    Handles {
        button: ui.button_focus.clone(),
        search: ui.search.as_ref().map(|s| s.read(cx).focus_handle(cx)),
        grid: ui.grid_focus.clone(),
        name: add.map(|a| a.name.read(cx).focus_handle(cx)),
        icon: add.map(|a| a.focus.icon.clone()),
        start: add.map(|a| a.focus.start.clone()),
        end: add.map(|a| a.focus.end.clone()),
        wave: add.map(|a| a.focus.wave.clone()),
    }
}

// ---- what the picker reads -----------------------------------------------------------------------------------------

/// The name a tile shows: the entry's name, and " (2)" after it for the later of two equal names (spec § 3 rule 5).
pub fn shown_name(e: &SoundEntry) -> String {
    if e.suffix >= 2 {
        format!("{} ({})", e.name, e.suffix)
    } else {
        e.name.clone()
    }
}

/// This device is deafened, by itself or by a moderator: the button is disabled (you would not hear what you play).
pub fn deafened(s: &AppState) -> bool {
    let (_, server_deaf) = dilla_client::features::voice_moderation::own_locked(s);
    s.voice.self_deaf || server_deaf
}

/// The community of this device's call, when it is a community voice channel's (no DM or group DM: no soundboard).
pub fn call_community(s: &AppState) -> Option<CommunityId> {
    s.voice.call.community
}

/// The tiles play: `use_soundboard` (bit 28) in the call's channel, resolved from the roles slice for that channel
/// (`roles::viewer_channel_bits`), not from the threads area's bits, which hold the channel open in the shell only.
/// A channel whose bits are not known yet allows, as every other control does; the instance decides each play again.
pub fn can_play(s: &AppState) -> bool {
    let bit = u64::from(dilla_client::features::roles::perm::USE_SOUNDBOARD);
    s.voice
        .call
        .channel
        .and_then(|ch| dilla_client::features::roles::viewer_channel_bits(s, ch))
        .is_none_or(|bits| bits & bit != 0)
}

/// "Add sound" shows, and "Remove sound" shows on every tile: `manage_sounds` (bit 27) in the community.
pub fn can_manage(s: &AppState, community: CommunityId) -> bool {
    crate::screens::members::my_bits(s, community)
        & dilla_client::features::roles::perm::MANAGE_SOUNDS
        != 0
}

/// "Remove sound" shows on `e`'s tile: to its uploader and to holders of `manage_sounds`.
pub fn can_remove(s: &AppState, community: CommunityId, e: &SoundEntry) -> bool {
    s.account.user_id == Some(e.uploader) || can_manage(s, community)
}

// ---- what the picker does: the window's client, or a test's recorder -----------------------------------------------

/// What the soundboard asked of its client (feature `test-hooks`: what [`TestSounds`] records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Play(AssetId),
    Stop,
    Favourite(AssetId, bool),
    Volume(u8),
    /// An add: its name, icon and length (the clip itself is not recorded).
    Add {
        name: String,
        icon: String,
        duration_ms: u32,
    },
    Remove(AssetId),
    /// A catalog sound previewed (to this device only).
    PreviewSound(AssetId),
    /// A catalog sound's preview started once its clip was read, this many samples long.
    PreviewStarted(usize),
    /// The add dialog's selection previewed, this many samples long.
    PreviewClip(usize),
    StopPreview,
}

/// Tests (feature `test-hooks`): the read of a sound's clip, run where the client's is
/// ([`dilla_client::features::soundboard::Soundboard::clip`]).
#[cfg(feature = "test-hooks")]
pub type TestClips = Arc<dyn Fn(AssetId) -> Option<Arc<[i16]>> + Send + Sync>;

/// Tests (feature `test-hooks`): the soundboard's client stands in here. Every command is recorded; an add and a remove
/// answer what is set, and a preview reads its clip from `clips` (none is held until a test sets it).
#[cfg(feature = "test-hooks")]
pub struct TestSounds {
    pub ops: RefCell<Vec<Op>>,
    pub clips: RefCell<TestClips>,
    pub add: Cell<Result<AssetId, AddError>>,
    pub remove: Cell<Result<(), RemoveError>>,
}

#[cfg(feature = "test-hooks")]
impl Default for TestSounds {
    fn default() -> Self {
        Self {
            ops: RefCell::new(Vec::new()),
            clips: RefCell::new(Arc::new(|_| None)),
            add: Cell::new(Err(AddError::Other)),
            remove: Cell::new(Ok(())),
        }
    }
}

/// Tests (feature `test-hooks`): `window`'s soundboard acts on `sounds` instead of a client.
#[cfg(feature = "test-hooks")]
pub fn set_test_sounds(window: WindowId, sounds: Rc<TestSounds>, cx: &mut App) {
    ui_mut(window, cx).test = Some(sounds);
}

type Answer<T> = Pin<Box<dyn Future<Output = T>>>;

/// Where a window's soundboard commands go.
enum Via {
    Client(Rc<dilla_client::Client>),
    #[cfg(feature = "test-hooks")]
    Test(Rc<TestSounds>),
}

fn via(window: WindowId, cx: &App) -> Option<Via> {
    #[cfg(feature = "test-hooks")]
    if let Some(t) = ui_of(window, cx).and_then(|u| u.test.clone()) {
        return Some(Via::Test(t));
    }
    voice::client_of(window, cx).map(Via::Client)
}

/// Plays `asset` to the call. A refusal is the client's to show (the press notice under the grid).
pub(crate) fn play(window: WindowId, asset: AssetId, cx: &mut App) {
    match via(window, cx) {
        Some(Via::Client(c)) => {
            let sb = c.soundboard();
            cx.foreground_executor()
                .spawn(async move {
                    let _ = sb.play(asset).await;
                })
                .detach();
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::Play(asset)),
        None => {}
    }
}

/// Stops this device's own sound.
pub(crate) fn stop(window: WindowId, cx: &mut App) {
    match via(window, cx) {
        Some(Via::Client(c)) => {
            let sb = c.soundboard();
            cx.foreground_executor()
                .spawn(async move {
                    let _ = sb.stop().await;
                })
                .detach();
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::Stop),
        None => {}
    }
}

pub(crate) fn set_favourite(
    window: WindowId,
    community: CommunityId,
    asset: AssetId,
    on: bool,
    cx: &mut App,
) {
    match via(window, cx) {
        Some(Via::Client(c)) => c.soundboard().set_favourite(community, asset, on),
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::Favourite(asset, on)),
        None => {}
    }
}

pub(crate) fn set_volume(window: WindowId, percent: u8, cx: &mut App) {
    match via(window, cx) {
        Some(Via::Client(c)) => c.soundboard().set_volume(percent),
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::Volume(percent)),
        None => {}
    }
}

/// Previews catalog sound `asset` to this device only (no play is sent): its cached clip through the call's player, once
/// it is read ([`preview_read`]). A sound whose clip is not here plays nothing.
pub(crate) fn preview_sound(window: WindowId, asset: AssetId, cx: &mut App) {
    let (clips, play): (Clips, PlayClip) = match via(window, cx) {
        Some(Via::Client(c)) => {
            let Some(player) = voice::player_of(window, cx) else {
                return;
            };
            // Not kept by the read: a window that closes or changes its client drops the player at once.
            let player = Rc::downgrade(&player);
            (
                Clips::Client(c.soundboard()),
                Box::new(move |samples| {
                    if let Some(player) = player.upgrade() {
                        player.preview(samples);
                    }
                }),
            )
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => {
            t.ops.borrow_mut().push(Op::PreviewSound(asset));
            let clips = Clips::Test(t.clips.borrow().clone());
            (
                clips,
                Box::new(move |samples| {
                    t.ops.borrow_mut().push(Op::PreviewStarted(samples.len()));
                }),
            )
        }
        None => return,
    };
    preview_read(window, clips, asset, play, cx);
}

/// What plays a preview's clip once it is read.
type PlayClip = Box<dyn FnOnce(Arc<[i16]>)>;

/// Where a preview's clip is read. [`preview_sound`] picks the place and never the clip, so the read itself is the same
/// code for a client and a test, and a test that holds the store catches one made in the press.
enum Clips {
    Client(Soundboard),
    #[cfg(feature = "test-hooks")]
    Test(TestClips),
}

impl Clips {
    /// The clip of `asset`, if this device holds it. It may wait for the clip store: never on the UI thread.
    fn read(&self, asset: AssetId) -> Option<Arc<[i16]>> {
        match self {
            Clips::Client(sb) => sb.clip(asset),
            #[cfg(feature = "test-hooks")]
            Clips::Test(clips) => clips(asset),
        }
    }
}

/// Reads the clip of `asset` from `clips` on the background executor and hands it to `play` on the UI thread. The
/// read may wait seconds for the clip store, which a download that writes its clip holds, so it never runs in the press
/// itself.
///
/// The sound starts only while it is still the one wanted: no newer preview was pressed, none was stopped, the picker was
/// not closed ([`SoundboardUi::previews`]) and this device is still in the call it was pressed in.
fn preview_read(window: WindowId, clips: Clips, asset: AssetId, play: PlayClip, cx: &mut App) {
    let press = next_preview(window, cx);
    let call = call_of(window, cx);
    let clip = cx
        .background_executor()
        .spawn(async move { clips.read(asset) });
    cx.spawn(async move |cx| {
        let Some(samples) = clip.await else {
            return;
        };
        cx.update(|cx| {
            let newest = ui_of(window, cx).is_some_and(|u| u.previews == press);
            if newest && call.is_some() && call_of(window, cx) == call {
                play(samples);
            }
        });
    })
    .detach();
}

/// A preview is pressed or stopped: every clip still being read for an older press starts nothing. Answers its number.
fn next_preview(window: WindowId, cx: &mut App) -> u64 {
    let ui = ui_mut(window, cx);
    ui.previews += 1;
    ui.previews
}

/// The community call `window` shows this device in, if any.
fn call_of(window: WindowId, cx: &App) -> Option<(CommunityId, Option<[u8; 16]>)> {
    let call = &voice::ui_of(window, cx)?.state.voice.call;
    Some((call.community?, call.call_id))
}

/// Previews `samples` (the add dialog's selection, 48 kHz mono) to this device only.
pub(crate) fn preview_clip(window: WindowId, samples: Arc<[i16]>, cx: &mut App) {
    next_preview(window, cx);
    match via(window, cx) {
        Some(Via::Client(_)) => {
            if let Some(player) = voice::player_of(window, cx) {
                player.preview(samples);
            }
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::PreviewClip(samples.len())),
        None => {}
    }
}

/// Stops the preview, also one whose clip is still being read.
pub(crate) fn stop_preview(window: WindowId, cx: &mut App) {
    next_preview(window, cx);
    match via(window, cx) {
        Some(Via::Client(_)) => {
            if let Some(player) = voice::player_of(window, cx) {
                player.stop_preview();
            }
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => t.ops.borrow_mut().push(Op::StopPreview),
        None => {}
    }
}

/// Adds `sound` to `community`; the answer comes back on the UI thread.
pub(crate) fn add_sound(
    window: WindowId,
    community: CommunityId,
    sound: NewSound,
    cx: &App,
) -> Answer<Result<AssetId, AddError>> {
    match via(window, cx) {
        Some(Via::Client(c)) => {
            let sb = c.soundboard();
            Box::pin(async move { sb.add(community, sound).await })
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => {
            t.ops.borrow_mut().push(Op::Add {
                name: sound.name.clone(),
                icon: sound.icon.clone(),
                duration_ms: sound.duration_ms,
            });
            let answer = t.add.get();
            Box::pin(std::future::ready(answer))
        }
        None => Box::pin(std::future::ready(Err(AddError::Other))),
    }
}

/// Removes `asset` from `community`; the answer comes back on the UI thread.
pub(crate) fn remove_sound(
    window: WindowId,
    community: CommunityId,
    asset: AssetId,
    cx: &App,
) -> Answer<Result<(), RemoveError>> {
    match via(window, cx) {
        Some(Via::Client(c)) => {
            let sb = c.soundboard();
            Box::pin(async move { sb.remove(community, asset).await })
        }
        #[cfg(feature = "test-hooks")]
        Some(Via::Test(t)) => {
            t.ops.borrow_mut().push(Op::Remove(asset));
            let answer = t.remove.get();
            Box::pin(std::future::ready(answer))
        }
        None => Box::pin(std::future::ready(Err(RemoveError::Other))),
    }
}

/// The automation build's `sound-sim <what>` (feature `test-hooks`): `open` presses the soundboard button; `add` presses
/// "Add sound" and chooses a twelve-second test tone called `vuvuzela.wav` as a picked file would be; `trim` then sets the
/// selection to 2.4 s to 6.0 s, where a person drags the two handles.
#[cfg(feature = "test-hooks")]
pub fn simulate(
    w: WindowId,
    window: &mut gpui::Window,
    what: &str,
    cx: &mut App,
) -> Result<(), String> {
    let community = voice::ui_of(w, cx)
        .and_then(|u| call_community(&u.state))
        .ok_or("this device is in no community call")?;
    match what {
        "open" => picker::open(w, window, cx),
        "add" => {
            picker::open(w, window, cx);
            add::open(w, community, window, cx);
            let samples: Vec<i16> = (0..48_000 * 12)
                .map(|i| {
                    let t = i as f32 / 48_000.0;
                    let swell = 0.35 + 0.65 * (t * 3.1).sin().abs();
                    ((t * 440.0 * std::f32::consts::TAU).sin() * swell * 12_000.0) as i16
                })
                .collect();
            let wav = dilla_client::features::soundboard::clip::canonical_wav(&samples);
            add::load_bytes(w, "vuvuzela.wav", wav, cx);
        }
        hover if hover.starts_with("hover-") => {
            let index: usize = hover["hover-".len()..]
                .parse()
                .map_err(|_| format!("`{hover}` names no tile index"))?;
            picker::open(w, window, cx);
            ui_mut(w, cx).hovered = Some(index);
        }
        "trim" => {
            let d = ui_mut(w, cx)
                .add
                .as_mut()
                .ok_or("the add dialog is not open")?;
            d.selection = clip::Selection {
                start_ms: 2_400,
                end_ms: 6_000,
            };
        }
        other => return Err(format!("`{other}` is no soundboard step")),
    }
    cx.refresh_windows();
    Ok(())
}

#[cfg(all(test, feature = "test-hooks"))]
mod preview_tests;
