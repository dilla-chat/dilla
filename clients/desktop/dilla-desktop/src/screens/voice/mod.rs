//! Area **voice** (Task 17): the voice channel row's people, the dock, the stage and the call controls.
//!
//! Ports packages/ui `VoiceChannelRow` (the people), `VoiceDock`, `CallStage`, `CallTile`, `CallControls` and the
//! keyboard of packages/web/src/screens/voice/shortcuts.ts. The hooks below are where `crate::slots` draws this area
//! inside the shell; they read the voice slice through [`VoiceUi`], which the shell keeps current with [`sync`].
//!
//! The media of the call runs in [`session::MediaSession`] (one per process); the stage's video tiles draw its
//! newest remote frames.

pub mod afk;
pub mod badge;
pub mod chat;
pub mod conn;
pub mod cues;
pub mod frames;
mod grid;
pub mod keys;
pub mod layer;
pub mod menu;
pub mod panel;
pub mod session;
mod stage;
pub mod stats;
mod stats_report;
mod tile_name;
pub(crate) use tile_name::mark_words;
pub mod watching;
mod your_share;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::calls::CallPhase;
use dilla_client::features::avatars::FetchPriority;
use dilla_client::features::voice::MicAsk;
#[cfg(any(test, feature = "test-hooks"))]
use dilla_client::state::voice::SfuRemote;
use dilla_client::state::voice::{STRANGER_USER, VoiceNotice, VoiceParticipant};
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, DeviceId, UserId};
#[cfg(feature = "test-hooks")]
use dilla_media::{LocalVideos, RemoteVideos};
use dilla_media::{ShareKind, ShareOptions, StreamKey};
use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, Global, ImageSource, InteractiveElement,
    IntoElement, ParentElement, RenderImage, StatefulInteractiveElement, Styled, Window, WindowId,
    anchored, deferred, div, px, relative,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::share_badge::{BadgeLook, ShareBadge as ShareBadgePill};
pub(crate) use dilla_desktop_ui::components::voice::PersonMarks;
use dilla_desktop_ui::components::voice::{Mark, live_tag, person_marks};
use dilla_desktop_ui::components::{Avatar, AvatarShape, AvatarSize};
use dilla_desktop_ui::metrics::{OPACITY_MUTED, focus_ring};
use dilla_desktop_ui::roving::Follow;
use dilla_desktop_ui::text::{Face, chromium_baseline, line, line_height};
use dilla_desktop_ui::tokens::{color, font, layout, radius, text};
use dilla_desktop_ui::{Icon, IconName};

use crate::strings::{t, tf};
use crate::{tracked, tracked_box};

use grid::{BarSays, BarStep};
use session::MediaSession;
use stage::{refresh_images, repaint_on_video};
pub use your_share::{
    YourShareAt, change_share, choose_share_sound, close_your_share, close_your_share_quiet,
    open_your_share, set_share_quality, share_dialog_closed, sound_unsupported, stop_share,
    toggle_your_share, your_share_sounds,
};

/// What this client's microphone sends (`dilla_media`'s Opus encoder at 48 kHz): the own tile's codec stat.
const OWN_CODEC: (&str, &str) = ("opus", "48");

/// `.d-call-stage__where`'s line height (CallStage.css:102 `line-height: 1.3`): fixed, at every density.
const BAR_LINE: f32 = 1.3;

/// A person row's gap between the avatar and the name; the voice overlay's rows use it too.
pub const PERSON_GAP: f32 = m::PERSON_GAP;

/// The area's sizes, logical px, named after the packages/ui CSS they come from (R21: no literal `px(..)` in screens).
mod m {
    /// VoiceChannelRow.css `__people`: indented 30px under the row, 8px off the right.
    pub const PEOPLE_INDENT: f32 = 30.0;
    pub const PEOPLE_END: f32 = 8.0;
    /// The row's bottom margin (`--list-gap`, 1px): it stays inside the `flow-root` item, so the people start that far
    /// below the row, and the item's own bottom padding is that margin's (the list takes it back, [`channel_people`]).
    pub const PEOPLE_TOP: f32 = 1.0;
    /// `.d-call-tile__state`'s gap between its glyph and its word (0.25rem).
    pub const STATE_WORD_GAP: f32 = 4.0;
    /// Under this width a tile has no room for "unverified stream" and a name: the words' glyph stands alone.
    pub const UNVERIFIED_WORDS_FROM_W: f32 = 220.0;
    /// A person's row gap.
    pub const PERSON_GAP: f32 = 8.0;
    /// The camera, muted and deafened glyphs of a row and a tile caption.
    pub const GLYPH: f32 = 12.0;
    /// Voice panel spec (2026-12-12), Layout: the status section's 10px top and bottom padding and 8px at the sides
    /// (no inset from the sidebar, no radius, no band under it).
    pub const PANEL_PAD_Y: f32 = 10.0;
    pub const PANEL_PAD_X: f32 = 8.0;
    /// Voice panel spec, Status row: its 6px left padding inside the section's.
    pub const PANEL_ROW_INSET: f32 = 6.0;
    /// Voice panel spec, Layout: 8px between the panel's rows and between the status row's parts; 2px between its
    /// controls (noise suppression, leave).
    pub const DOCK_GAP: f32 = 8.0;
    pub const DOCK_CONTROLS_GAP: f32 = 2.0;
    /// Voice panel spec, Layout: the status row is 34px tall, the action row 32px.
    pub const STATUS_ROW_H: f32 = 34.0;
    pub const ACTION_ROW_H: f32 = 32.0;
    /// Voice panel spec, Action row: 6px between its buttons, 16px icons.
    pub const ACTION_GAP: f32 = 6.0;
    pub const ACTION_GLYPH: f32 = 16.0;
    /// Voice panel spec, Link bars: a 16x14px box of three bars, 3px wide, 2px apart, 1px radius, 5, 9 and 13px tall.
    pub const LINK_BARS_W: f32 = 16.0;
    pub const LINK_BARS_H: f32 = 14.0;
    pub const LINK_BAR_W: f32 = 3.0;
    pub const LINK_BAR_GAP: f32 = 2.0;
    pub const LINK_BAR_RADIUS: f32 = 1.0;
    pub const LINK_BAR_HEIGHTS: [f32; 3] = [5.0, 9.0, 13.0];
    /// Connection stats spec, "The bars as a button": the button's 24px box (the smallest target the a11y lint allows)
    /// around the 16x14 bars, and its -4px side margin that keeps the bars and the status row where they were.
    pub const BARS_BUTTON: f32 = 24.0;
    pub const BARS_BUTTON_BLEED: f32 = 4.0;
    /// Voice panel spec, Status block: the label's and the place line's 16px line height.
    pub const PANEL_LINE_H: f32 = 16.0;
    /// Voice panel spec, Layout: the panel at rest, 1px hairline + 10 + 34 + 8 + 32 + 10.
    pub const PANEL_H: f32 = 95.0;
    /// Voice panel spec, Motion, Connected 3: the connected line is 1px, drawn on the panel's top hairline.
    pub const CONNECTED_LINE_H: f32 = 1.0;
    /// CallStage.css: 14px round the stage's title and body, 10px between tiles, the focus layout's 188px film-strip
    /// tiles.
    pub const STAGE_PAD: f32 = 14.0;
    pub const TILE_GAP: f32 = 10.0;
    /// The stage body's gap between the now-playing bar and the tiles (CallStage.css `--d-stage-gap`: 0.625rem).
    pub const STAGE_GAP: f32 = 10.0;
    pub const FILM_TILE_W: f32 = 188.0;
    /// Voice room (boards N-900 to N-1240): under these a tile's face is the smaller one, and the own tile's codec goes.
    pub const FACE_FULL_FROM_W: f32 = 230.0;
    pub const FOCUSED_FACE_FULL_FROM_H: f32 = 260.0;
    pub const STAT_FROM_W: f32 = 150.0;
    /// Board N-900-Twelve: "{n} more below", a 22px pill 6px over the grid's foot, 9px in, its 11px glyph 6px before it.
    pub const BELOW_H: f32 = 22.0;
    pub const BELOW_BOTTOM: f32 = 6.0;
    pub const BELOW_PAD_X: f32 = 9.0;
    pub const BELOW_GAP: f32 = 6.0;
    pub const BELOW_GLYPH: f32 = 11.0;
    /// The fade behind it, over the tiles that go on below.
    pub const BELOW_FADE_H: f32 = 44.0;
    /// The scroll thumb beside a grid that scrolls: in the stage's padding, off the tiles.
    pub const THUMB_W: f32 = 4.0;
    pub const THUMB_OUT: f32 = 9.0;
    /// The title bar and the call bar round a stage's body, until the body was laid out once.
    pub const BODY_LESS: f32 = 180.0;
    /// CallTile.css: the caption 8px from the corner, 6px between its parts; the edge 1px.
    pub const CAPTION_INSET: f32 = 8.0;
    pub const CAPTION_GAP: f32 = 6.0;
    pub const TILE_EDGE: f32 = 1.0;
    /// Room for the keyboard's ring (`focus_ring`) round a tile in an area that clips.
    pub const RING_ROOM: f32 = 2.0;
    /// CallStage.css `.d-call-stage__notice`: 12x10 in, a 12px column gap, the 14px pause glyph, the left edge 3px wide;
    /// its action a `md` button (`min-height: 2rem`); the media notice's 28px close button.
    pub const NOTICE_PAD_X: f32 = 12.0;
    pub const NOTICE_PAD_Y: f32 = 10.0;
    pub const NOTICE_GAP: f32 = 12.0;
    pub const NOTICE_GLYPH: f32 = 14.0;
    pub const NOTICE_EDGE_LEFT: f32 = 3.0;
    pub const NOTICE_ACTION_H: f32 = 32.0;
    pub const NOTICE_CLOSE: f32 = 28.0;
    /// CallStage.css `.d-call-stage__controls[data-bar]`: the 64px bar (`--panel-h`), 6px between its parts, 10px by 16px in;
    /// `__room`: the 6px `--ok` dot 6px before the name.
    pub const CONTROLS_H: f32 = 64.0;
    pub const CONTROLS_GAP: f32 = 6.0;
    pub const BAR_PAD_X: f32 = 16.0;
    pub const BAR_PAD_Y: f32 = 10.0;
    pub const BAR_DOT: f32 = 6.0;
    pub const BAR_ROOM_GAP: f32 = 6.0;
    /// CallControls.css `.d-call-controls--bar`: 40px controls at least 44px wide, 12px in (Leave 14px, set 8px further
    /// apart), the glyph (16px), the word and the keycap 8px apart; the keycap at 0.6 (Signal's theme). What shows
    /// follows the stage's width ([`grid::bar_step`]).
    pub const BAR_BUTTON_H: f32 = 40.0;
    pub const BAR_BUTTON_MIN_W: f32 = 44.0;
    pub const BAR_BUTTON_PAD_X: f32 = 12.0;
    pub const BAR_LEAVE_PAD_X: f32 = 14.0;
    pub const BAR_LEAVE_GAP: f32 = 8.0;
    pub const BAR_BUTTON_GAP: f32 = 8.0;
    pub const BAR_GLYPH: f32 = 16.0;
    pub const KEYCAP_OPACITY: f32 = 0.6;
    /// share-stop.html: the live share's label part is at least 164px wide (its "Stop sharing" fits in it), and a long
    /// name gives way with an ellipsis past 240px.
    pub const SHARE_LABEL_MIN_W: f32 = 164.0;
    pub const SHARE_LABEL_MAX_W: f32 = 240.0;
    /// share-stop.html: the live share's arrow, 30px wide, 1px after the label (`margin-left: 1px`: the bar shows between
    /// them, and neither overlaps the other's presses), a 13px glyph.
    pub const QUALITY_W: f32 = 30.0;
    pub const QUALITY_SEAM: f32 = 1.0;
    pub const QUALITY_GLYPH: f32 = 13.0;
    /// share-stop.html, "The arrow opens your share": while "Your share" is open the arrow is ringed,
    /// `box-shadow: 0 0 0 2px #0B0D10, 0 0 0 3.5px #8CC4F0`: 2px of the bar's ground, then 1.5px of `--accent-2`.
    pub const RING_GAP: f32 = 2.0;
    pub const RING_EDGE: f32 = 3.5;
    /// `.d-call-stage__preview`: 10px in, 16px between the faces, the text and Join voice, 4px between the text's lines;
    /// `__face`: 48px faces 10px over the one before, a 3px `--bg` ring and a 5px `--ok` ring on whoever speaks;
    /// `__join`: 40px, 18px in, the 15px phone glyph 8px before the word.
    pub const PREVIEW_PAD: f32 = 10.0;
    pub const PREVIEW_GAP: f32 = 16.0;
    pub const PREVIEW_TEXT_GAP: f32 = 4.0;
    pub const FACE: f32 = 48.0;
    pub const FACE_OVERLAP: f32 = 10.0;
    pub const FACE_RING: f32 = 3.0;
    pub const FACE_SPEAKING: f32 = 5.0;
    pub const JOIN_H: f32 = 40.0;
    pub const JOIN_PAD_X: f32 = 18.0;
    pub const JOIN_GAP: f32 = 8.0;
    pub const JOIN_GLYPH: f32 = 15.0;
    /// CallTile.css `[data-stage] .d-call-tile__caption`: a 22px chip 8px in from the bottom left, 7px in; `__stat`: 8px from
    /// the right and 7px from the top.
    pub const CAPTION_H: f32 = 22.0;
    /// `.d-call-tile__meter`: three 2 x 10px bars 1.5px apart.
    pub const METER_W: f32 = 2.0;
    pub const METER_H: f32 = 10.0;
    pub const METER_GAP: f32 = 1.5;
    pub const CAPTION_CHIP_PAD_X: f32 = 7.0;
    pub const STAT_RIGHT: f32 = 8.0;
    /// CallStage.css, the focused caption: 24px high, 8px in.
    pub const FOCUSED_CAPTION_H: f32 = 24.0;
    pub const FOCUSED_CAPTION_PAD_X: f32 = 8.0;
    /// `.d-call-tile__tools`: 10px in from the focused tile's top right (its stat 10px in from the bottom right), 4px
    /// apart; each tool 28px; Grid 9px in, its 13px glyph 6px before the word; full screen's glyph 14px.
    pub const TOOLS_INSET: f32 = 10.0;
    pub const TOOLS_GAP: f32 = 4.0;
    /// The room of Grid and full screen with the gap between them: a large tile's caption ends one gap before it.
    pub const TOOLS_W: f32 = 96.0;
    /// Share quality badge Task 3: a row of a share's watchers list, 2px over and under its 20px avatar.
    pub const WATCHER_ROW_PAD_Y: f32 = 2.0;
    pub const TOOL: f32 = 28.0;
    pub const GRID_TOOL_PAD_X: f32 = 9.0;
    pub const GRID_TOOL_GAP: f32 = 6.0;
    pub const GRID_GLYPH: f32 = 13.0;
    pub const FULLSCREEN_GLYPH: f32 = 14.0;
    pub const STAT_TOP: f32 = 7.0;
    /// ChannelHeader.css: the bar 20px in on the left and 10px on the right, 10px between title and topic, the 14px
    /// glyph 6px before the name.
    pub const HEADER_LEFT: f32 = 20.0;
    pub const HEADER_RIGHT: f32 = 10.0;
    pub const HEADER_GAP: f32 = 10.0;
    pub const HEADER_TITLE_GAP: f32 = 6.0;
    pub const HEADER_GLYPH: f32 = 14.0;
    /// app.css `.dw-dm-call`: the DM call box is at most 40 % of the conversation's height; its grid's columns are at
    /// least 11rem wide (`minmax(min(100%, 11rem), 1fr)`), its cards 8px in with no least height.
    pub const DM_BOX_SHARE: f32 = 0.4;
    pub const DM_TILE_MIN: f32 = 176.0;
    pub const DM_TILE_PAD: f32 = 8.0;
    /// CallTile.css, the compact card: 6px between the media and the caption, the caption at least 1.25rem high.
    pub const CARD_GAP: f32 = 6.0;
    pub const CAPTION_MIN_H: f32 = 20.0;
    /// CallStage.css `.d-call-stage__head`: 8px between its rows, 16px between its parts.
    pub const HEAD_GAP_Y: f32 = 8.0;
    pub const HEAD_GAP_X: f32 = 16.0;
    /// `.d-call-stage__summary`: the call code's 28px disclosure, 8px in, its chevron 0.875em, 6px before the word.
    pub const CODE_H: f32 = 28.0;
    pub const CODE_PAD_X: f32 = 8.0;
    pub const CODE_GLYPH_EM: f32 = 0.875;
    pub const CODE_GLYPH_GAP: f32 = 6.0;
    /// `.d-call-stage__code-body`: at most 26rem, 6px under the summary, 8px by 12px in; its help 6px under the digits.
    pub const CODE_BODY_MAX_W: f32 = 416.0;
    pub const CODE_BODY_GAP: f32 = 6.0;
    pub const CODE_BODY_PAD_Y: f32 = 8.0;
    pub const CODE_BODY_PAD_X: f32 = 12.0;
    pub const CODE_HELP_GAP: f32 = 6.0;
    /// app.css: the DM box's controls stand 8px above and below; CallControls.css: 2px between the toolbar's buttons,
    /// and the hairline before leave 8px high in and 4px aside.
    pub const DM_CONTROLS_PAD_Y: f32 = 8.0;
    pub const TOOLBAR_GAP: f32 = 2.0;
    /// `.d-voice-toolbar__control`: 8px in; a pressed control's underline 2px.
    pub const TOOLBAR_PAD_X: f32 = 8.0;
    pub const TOOLBAR_UNDERLINE: f32 = 2.0;
    pub const DIVIDER_INSET_Y: f32 = 8.0;
    pub const DIVIDER_INSET_X: f32 = 4.0;
}

/// What the screen share's sound is, and who chose it (Task 44, D21). It belongs to one share (Jonas 2026-11-25): every
/// share starts `Unset`, so a window brings its own application's sound, and a choice in the live panel holds until that
/// share (or the call) ends. Share flow (2026-12-16): the share dialog's sound pills choose before a share; a window's
/// default is its own (`Unset`, then `Window` once found), anything else is the person's (`Person`): a screen's
/// default No sound, "All apps" (`AppSource::all_but_own`) or an application, and the system-picks form's choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ShareSound {
    /// Nothing chosen: a shared window brings its application's sound.
    #[default]
    Unset,
    /// The person's choice in the live panel's sound row for this share: an application, or switched off (`None`). The
    /// window's lookup landing late never replaces it.
    Person(Option<dilla_media::app_audio::AppSource>),
    /// What the shared window brings by itself: its application, found by the lookup. It goes when that share ends or
    /// another share starts.
    Window(dilla_media::app_audio::AppSource),
}

impl ShareSound {
    /// The application whose sound the share carries, whoever chose it.
    pub fn app(&self) -> Option<&dilla_media::app_audio::AppSource> {
        match self {
            ShareSound::Unset | ShareSound::Person(None) => None,
            ShareSound::Person(Some(app)) | ShareSound::Window(app) => Some(app),
        }
    }

    /// A share starts: from nothing, whatever the last one carried.
    pub fn on_share(self) -> ShareSound {
        ShareSound::Unset
    }

    /// The window's application was looked up for the current share: `Unset` and `Some(a)` become `Window(a)`;
    /// everything else is kept (`None`: no owner, or it is not playing).
    pub fn found(self, app: Option<dilla_media::app_audio::AppSource>) -> ShareSound {
        match (self, app) {
            (ShareSound::Unset, Some(app)) => ShareSound::Window(app),
            (other, _) => other,
        }
    }

    /// The share (or the call) ended: nothing is remembered for the next share.
    pub fn ended(self) -> ShareSound {
        ShareSound::Unset
    }
}

/// #37: how often a window share whose application was not found is looked up again: the first lookup, then one every
/// 2 s up to 20 s (eleven in all), then (Jonas 2026-12-16: a game may play only once it has loaded) one every 10 s for
/// as long as the share runs with nothing found or chosen.
pub const SOUND_RETRY: Duration = Duration::from_secs(2);
pub const SOUND_RETRY_FOR: Duration = Duration::from_secs(20);
pub const SOUND_RETRY_LATE: Duration = Duration::from_secs(10);

/// #37: what your own live share that sends no sound says (on its tile's caption and in the share panel's sound row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundHint {
    /// "Sharing without sound", with Add sound (the application chooser).
    AddSound,
    /// Application audio does not exist here (macOS before 14.2, Windows before build 19041): only the line.
    Unsupported,
}

/// #37: the hint while your own share is live (`sharing`) and sends no application's sound (`app` is the session's
/// `app_sound`); `supported` is whether this system has application audio.
pub fn sound_hint(
    supported: bool,
    sharing: bool,
    app: Option<&dilla_media::app_audio::AppSource>,
) -> Option<SoundHint> {
    match (sharing, app, supported) {
        (true, None, true) => Some(SoundHint::AddSound),
        (true, None, false) => Some(SoundHint::Unsupported),
        _ => None,
    }
}

/// What one window's voice hooks draw from: the newest state of its instance, its running client and that client's
/// call media, and the stage's own view state (which tile is focused, which is selected). One per instance window
/// ([`VoiceAreas`]): a call belongs to its instance, and another window's state never replaces it.
#[derive(Default)]
pub struct VoiceUi {
    pub state: Arc<AppState>,
    client: Option<Rc<Client>>,
    session: Option<Rc<MediaSession>>,
    /// The chat of the own call.
    pub(crate) chat: chat::ChatUi,
    /// The soundboard's player on that session (Task 9): plays the call's sounds and the previews.
    player: Option<Rc<crate::screens::soundboard::player::Player>>,
    /// The stage's focused stream (focus layout), `None`: the grid.
    pub focused: Option<TileKey>,
    /// The person chose the stage's focus during this call (a click on a tile, Enter on one, Escape or Grid back to the
    /// grid): a new remote share then no longer takes it ([`auto_focus`]). Cleared when the call ends.
    pub user_focused: bool,
    /// Task 36c: when each stage tile entered (`d-up`, CallStage.css:56-62) and when the focused tile's face did
    /// (CallStage.css:82). Remembered by tile, because the focus layout draws the tiles under other parents and an element's
    /// own state would be lost, where the web's tile keeps its DOM node.
    tile_in: dilla_desktop_ui::motion::Entrances<TileKey>,
    focus_in: dilla_desktop_ui::motion::Entrances<TileKey>,
    /// The tile the arrows move to.
    pub selected: usize,
    /// The focus layout's film strip scroll, so an arrow selection can bring its tile into view ([`reveal_selected`]).
    pub strip_scroll: gpui::ScrollHandle,
    /// The grid's scroll; its children are the rows.
    grid_scroll: gpui::ScrollHandle,
    /// The stage's column, as the shell last said ([`set_stage_width`]), and its body's height as last laid out; 0: not
    /// yet.
    stage_w: f32,
    /// The buttons at the right of the stage's title bar, for this draw: the shell's.
    title_end: Option<AnyElement>,
    stage_body_h: f32,
    /// The grid as last drawn.
    grid_fit: Option<grid::GridFit>,
    /// The grid's next draw brings the selected tile into view.
    grid_reveal: bool,
    /// The keyboard's stop on the tiles, held by the selected tile: in the focus layout by the focused one, whose film
    /// strip has a stop of its own.
    tiles_focus: Option<FocusHandle>,
    strip_focus: Option<FocusHandle>,
    /// The strip's stop, among the stage's keys.
    strip_at: usize,
    /// The next draw gives the tile the focus: what had it is gone (a tile's full screen).
    tiles_take_focus: bool,
    /// The tiles the two stops were on when another tile took the stage, or left it, without the person: the next draw
    /// moves the focus to where that tile is now. A press before that draw has the last word.
    stood_on: Option<(Option<TileKey>, Option<TileKey>)>,
    /// Where the keyboard's tile was last drawn ([`Placed`]).
    placed: Follow<Placed>,
    /// #37: the Tab stop of Add sound on the own share tile's caption.
    add_sound_focus: Option<FocusHandle>,
    /// Share quality badge Task 3: each share's watch count's Tab stop (its keyboard focus lists the watchers).
    watch_focus: HashMap<DeviceId, FocusHandle>,
    /// The share whose watch count holds the keyboard focus, as of the stage's last draw.
    watch_focused: Option<DeviceId>,
    /// The watchers each share shows, and when that last changed ([`watch_focus_handles`]).
    watch_shown: HashMap<DeviceId, (Vec<UserId>, std::time::Instant)>,
    /// The redraw that shows a held watchers change.
    watch_refresh: Option<gpui::Task<()>>,
    images: HashMap<StreamKey, (u64, Arc<RenderImage>)>,
    /// "Your share" (share flow, 2026-12-16): the live share's popover is open, above the call bar's Share control or
    /// the voice panel's share button. It closes when the share ends.
    pub your_share: Option<YourShareAt>,
    /// The control that opened "Your share": the focus goes back to it when it closes.
    your_share_back: Option<FocusHandle>,
    /// "Your share"'s first Tab stop (Change): the focus goes there as it opens.
    your_share_focus: Option<FocusHandle>,
    /// The share dialog that "Your share"'s Change opened gives the focus back here when it closes.
    share_dialog_back: Option<FocusHandle>,
    /// "Your share" itself (not a Tab stop): whether the focus is inside it.
    your_share_panel: Option<FocusHandle>,
    /// The applications that play, for a screen share's pills in "Your share"; `None` while they are read.
    your_share_apps: Option<Vec<dilla_media::app_audio::AppSource>>,
    /// What the running screen share shows, as the share dialog named it ("Sharing {name}"); `None` where the system's
    /// own dialog chose ("your screen").
    pub share_name: Option<gpui::SharedString>,
    /// The shared window, for a window share: its application's sound can be looked up again from "Your share".
    share_window: Option<dilla_media::sources::desktop::DesktopSource>,
    /// The call bar's Share label is under the pointer: it reads "Stop sharing".
    share_hover: bool,
    /// The label read "Stop sharing" since the share began: going back, its red fades out (a label never red does not).
    share_was_red: bool,
    /// The own share tile's Add sound, as last drawn: a press on it is its own, not one outside "Your share".
    add_sound_at: Option<gpui::Bounds<gpui::Pixels>>,
    /// The call bar's Share label and its arrow (while sharing): Tab stops "Your share" gives the focus back to.
    share_bar_focus: Option<(FocusHandle, FocusHandle)>,
    /// The voice panel's share button: its focus, and its bounds as last drawn ("Your share" hangs above it).
    dock_share_focus: Option<FocusHandle>,
    dock_share_bounds: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The stream quality the next (or the running) screen share uses.
    pub share_options: ShareOptions,
    /// What the screen share's sound is, and who chose it: the sound section's choice, or the shared window's own.
    pub share_sound: ShareSound,
    /// Counts the shares that started (and ended): a window's sound that is found late is dropped when this moved.
    share_seq: u64,
    /// The Share control's bounds (with its quality half while sharing), as last drawn: the share panel hangs from it.
    share_anchor: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    video_seq: u64,
    /// A stage or DM call box drew video since the last repaint for a frame ([`video_tick`]).
    video_drawn: bool,
    /// Wakes the repaint loop for something other than a frame: a sync (the call may have ended) or the window closing.
    wake: Arc<tokio::sync::Notify>,
    /// The views that drew this window's video since the last repaint ([`stage::refresh_images`]): a new frame notifies
    /// them alone.
    video_views: std::collections::HashSet<gpui::EntityId>,
    /// When a stage last drew video: a while after, frames stop being built ([`stage::VIDEO_IDLE`]).
    video_draw_at: Option<std::time::Instant>,
    /// What the ring area (18) was last told: where this device's call is, and the roster of the outgoing ring's call.
    told_in_call: Option<Option<String>>,
    told_roster: Option<(ChannelId, Vec<UserId>)>,
    /// A repaint loop runs for this window's live call ([`repaint_on_video`]).
    repainting: bool,
    /// The tiles whose meter was drawn at the last draw, and when each meter that has gone quiet since began to fade out
    /// (CallTile.css `__meter`'s `transition: opacity var(--duration-fast)`).
    meter_on: std::collections::HashSet<DeviceId>,
    meter_fade: HashMap<DeviceId, std::time::Instant>,
    /// The AFK page's Come back: this window's shell's way to a text channel the person can send in ([`set_come_back`]).
    come_back: Option<crate::screens::ring::OnComeBack>,
    /// The push-to-talk key (Task 19's `PttHold`): held, or let go less than the release delay ago.
    ptt: dilla_client::features::voice_prefs::ptt::PttHold,
    /// A system-wide Pressed edge reached the push-to-talk hold now down (#161, re-review N1): only then does the
    /// system-wide side watch its release, and only then may a focus loss leave it held. Cleared on every release.
    ptt_global: bool,
    /// Push to talk's chord and release delay, from the settings ([`set_ptt_key`]).
    ptt_key: Option<(dilla_client::features::voice_prefs::ptt::Chord, u32)>,
    /// The key code (macOS `kVK_*`) of the key-down that pressed push to talk in the window, as the app's key monitor saw
    /// it ([`crate::native::ptt_key_up`]): its key-up, which AppKit keeps from the window while Cmd is held, lets go.
    ptt_code: Option<u16>,
    /// The DM call box's tile grid's width, logical px, as last laid out ([`dm_call_box`]): its column count follows it.
    dm_grid_w: f32,
    /// The tile shown full screen ([`toggle_tile_fullscreen`]).
    pub fullscreen: Option<TileFullscreen>,
    /// The stage's person menu ([`menu`]).
    pub menu: menu::MenuState,
    /// The shell's way to open a voice channel (Move to), set as it draws ([`set_open_voice`]).
    open_voice: Option<OpenVoice>,
    /// The shell's way to a route (the call panel's name opens the call), set as it draws ([`set_open_route`]).
    open_route: Option<OpenRoute>,
    /// The call panel's name's focus: a Tab stop, a button that opens the call.
    dock_name_focus: Option<FocusHandle>,
    /// The call panel's signal bars: the Connection details button's focus, a Tab stop before the name's.
    dock_bars_focus: Option<FocusHandle>,
    /// The connection statistics popover's state ([`stats::StatsUi`]).
    pub stats: stats::StatsUi,
    /// The voice panel's timeline: its grow, rows, music section and exit ([`panel::PanelLife`]).
    panel: panel::PanelLife,
    /// When this window first saw the call connect (R8), for the panel's label swap, bar pop and line.
    connected: panel::ConnectedOnce,
    /// The DM box's call code disclosure is open (CallStage.tsx's `<details>`), and its summary's focus.
    pub code_open: bool,
    code_focus: Option<FocusHandle>,
    /// How many times a stage or DM call box drew its video (feature `test-hooks`).
    #[cfg(feature = "test-hooks")]
    video_draws: u64,
    /// A test's remote frames, drawn while there is no media session (feature `test-hooks`).
    #[cfg(feature = "test-hooks")]
    test_frames: HashMap<StreamKey, Arc<RenderImage>>,
    /// A test's remote and sent frames, drawn as a media session's are while there is none (feature `test-hooks`): built
    /// into images as the session builds them.
    #[cfg(feature = "test-hooks")]
    test_feed: Arc<frames::FrameFeed>,
    /// What `voice-sim` made up over the state: devices whose media "is there" and who is heard speaking, applied on top
    /// of every state the shell syncs (feature `test-hooks`).
    #[cfg(feature = "test-hooks")]
    sim: Sim,
    /// A test's own left room, open while it holds ([`put_test_room_open`], feature `test-hooks`).
    #[cfg(feature = "test-hooks")]
    test_room_open: Option<Rc<std::cell::Cell<bool>>>,
    /// Task 10: this call's AFK activity reports ([`afk`]).
    afk: afk::AfkTracker,
    /// Task 12: the AFK move's notice, followed so it clears on a join, a return or after [`afk::NOTICE_SHOWN`].
    notice_life: afk::NoticeLife,
    /// The window has the focus, as last told ([`window_active`]): the notice's clock runs only then.
    active: bool,
    /// What the person last asked of this client's microphone ([`follow_ask`]); `None` without a client.
    asks: Option<tokio::sync::watch::Receiver<MicAsk>>,
    /// Draws the window again when the ask changes. It ends with this area, or with the next client's.
    ask_redraw: Option<gpui::Task<()>>,
}

/// A simulated call's media (the automation command `voice-sim`): the GPUI-only references of speaking, camera and screen
/// tiles need media the web reference cannot hold still.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
struct Sim {
    /// In the call group's roster.
    roster: std::collections::BTreeSet<DeviceId>,
    /// In the SFU room, in order.
    remotes: Vec<SfuRemote>,
    /// Frames authenticated.
    verified: std::collections::BTreeSet<DeviceId>,
    screens: std::collections::BTreeSet<DeviceId>,
    speaking: std::collections::BTreeSet<DeviceId>,
    /// The call is paused by this contact's changed identity (`voice-sim paused <person>`).
    paused: Option<UserId>,
    /// This device shares its screen (`voice-sim share <own person> test-pattern`).
    own_share: bool,
    /// This device's call is held at this phase (`voice-sim joining <own person>`, R12).
    phase: Option<CallPhase>,
    /// This device's ping in ms, with a loss of 0 and a rate of (2, 56) (`voice-sim link <own person> <ms>`, R12).
    link: Option<u32>,
    /// This device's packet loss in percent, when `voice-sim stats` set one (else the link's 0).
    link_loss: Option<f32>,
    /// The connection statistics' snapshot `voice-sim stats` made: the popover reads it while there is no media session
    /// (a headless build has none) and the session holds none.
    conn: Option<conn::ConnSnapshot>,
    /// The media server's host the statistics show (`voice-sim stats`: a fixed fake one, a headless build has no client).
    host: Option<String>,
    /// How long the call has run, pinned for the statistics' "In this call for" (`voice-sim stats`: 12 min 34 s, never
    /// the clock).
    since: Option<std::time::Duration>,
    /// A share's quality badge, held still (`voice-sim quality <person> <setting>[/<live>]`, share quality badge Task 2):
    /// the simulated pictures come from no feed, which would measure them.
    badges: HashMap<StreamKey, frames::ShareBadge>,
    /// Who watches whose share: (watcher, their device, the sharer's device) (`voice-sim watching <person> <sharer>`,
    /// share quality badge Task 3).
    watching: Vec<(UserId, DeviceId, DeviceId)>,
    /// The share whose watchers list is held open (`voice-sim watchers-open <sharer>`).
    watchers_open: Option<DeviceId>,
}

#[cfg(feature = "test-hooks")]
impl Sim {
    fn is_empty(&self) -> bool {
        self.roster.is_empty()
            && self.remotes.is_empty()
            && self.speaking.is_empty()
            && self.paused.is_none()
            && !self.own_share
            && self.phase.is_none()
            && self.link.is_none()
            && self.watching.is_empty()
    }

    /// `state` with the simulated devices in the call's roster, SFU room, verified set and screen streams, and the
    /// simulated voices in its speaking set.
    fn over(&self, state: Arc<AppState>) -> Arc<AppState> {
        if self.is_empty() {
            return state;
        }
        let mut s = (*state).clone();
        let people: Vec<(UserId, DeviceId)> = s
            .voice
            .calls
            .values()
            .flat_map(|c| c.participants.iter().map(|p| (p.user_id, p.device_id)))
            .collect();
        for (user, device) in people {
            if self.roster.contains(&device) && !s.voice.call.roster.iter().any(|r| r.1 == device) {
                let leaf = s.voice.call.roster.len() as u16;
                s.voice.call.roster.push((user, device, leaf));
            }
        }
        for r in &self.remotes {
            if !s.voice.sfu_remotes.contains(r) {
                s.voice.sfu_remotes.push(r.clone());
            }
        }
        s.voice.verified_peers.extend(self.verified.iter().copied());
        s.voice.screen_streams.extend(self.screens.iter().copied());
        for (user, device, share) in &self.watching {
            s.voice
                .watching
                .entry(*device)
                .or_insert_with(|| dilla_client::state::voice::WatchedSet {
                    user: *user,
                    streams: std::collections::BTreeSet::new(),
                    seq: 1,
                })
                .streams
                .insert(*share);
        }
        s.voice.share.screen |= self.own_share;
        if let Some(phase) = self.phase {
            s.voice.call.phase = phase;
        }
        if let Some(ms) = self.link {
            s.voice.call.ping_ms = Some(ms);
            s.voice.call.loss_pct = Some(self.link_loss.unwrap_or(0.0));
            s.voice.call.rate_kbps = Some((2, 56));
        }
        if let Some(user) = self.paused {
            // `RefusedEpoch::Pause` for a changed identity: the call stays `In` with the refusal's code and the contact
            // it names, whose trust record (its changed key) the notice's comparison opens.
            s.voice.call.error = Some("E_UMK_CHANGED".to_owned());
            s.voice.call.changed_user = Some(user);
            if !s.trust.contacts.iter().any(|r| r.user_id == user) {
                s.trust
                    .contacts
                    .push(dilla_client::state::trust::TrustSummary {
                        user_id: user,
                        name: dilla_client::features::ring::name_of(&s, user),
                        shared: true,
                        umk: "0".repeat(64),
                        first_seen: 0,
                        verified: false,
                        changed_umk: Some("1".repeat(64)),
                        unlisted: false,
                        removed_in: Vec::new(),
                        blocked: None,
                    });
            }
        }
        // `Voice::set_speaking`: nobody is heard speaking while the call is paused.
        if s.voice.call.paused() {
            s.voice.speaking.clear();
        } else {
            s.voice.speaking.extend(self.speaking.iter().copied());
        }
        Arc::new(s)
    }
}

/// `state` with what `voice-sim` made up in `window`: for what draws the call outside the voice area.
#[cfg(feature = "test-hooks")]
pub fn with_sim(window: WindowId, state: Arc<AppState>, cx: &App) -> Arc<AppState> {
    match ui_of(window, cx) {
        Some(ui) => ui.sim.over(state),
        None => state,
    }
}

/// Every instance window's voice area, by window. A window that closes is let go at once (`windows::on_closed`: its
/// call left, its media session and client dropped).
#[derive(Default)]
pub struct VoiceAreas {
    windows: HashMap<WindowId, VoiceUi>,
    /// The repaint loops running now, one per live call ([`repaint_on_video`]).
    loops: usize,
    /// The newest join's [`handover`] (review L m1), and its window: one call per device, so an older handover still
    /// waiting starts no join of its own. A leave there ends it too ([`leave_call`]).
    handover: (u64, Option<WindowId>),
}

impl Global for VoiceAreas {}

/// Where this app's share sources come from, when not the real ones ([`session::default_sources`]): the tests' recording
/// sources. Read when a window's media session starts.
pub struct ShareSources(pub session::SourceFactory);

impl Global for ShareSources {}

/// How many repaint loops run (one per window with a live call).
pub fn repaint_loops(cx: &App) -> usize {
    cx.try_global::<VoiceAreas>().map_or(0, |a| a.loops)
}

/// The window an element is drawn in, as the voice areas are keyed.
pub fn wid(window: &Window) -> WindowId {
    window.window_handle().window_id()
}

/// `window`'s voice area, once its shell has synced it.
pub fn ui_of(window: WindowId, cx: &App) -> Option<&VoiceUi> {
    cx.try_global::<VoiceAreas>()?.windows.get(&window)
}

/// `window`'s voice area, made on first use.
pub fn ui_mut(window: WindowId, cx: &mut App) -> &mut VoiceUi {
    cx.default_global::<VoiceAreas>()
        .windows
        .entry(window)
        .or_default()
}

/// The client `window`'s voice area acts through.
pub fn client_of(window: WindowId, cx: &App) -> Option<Rc<Client>> {
    ui_of(window, cx)?.client.clone()
}

/// The media session of `window`'s client.
pub fn session_of(window: WindowId, cx: &App) -> Option<Rc<MediaSession>> {
    ui_of(window, cx)?.session.clone()
}

/// The soundboard player of `window`'s media session (its previews: [`Player::preview`]).
///
/// [`Player::preview`]: crate::screens::soundboard::player::Player::preview
pub fn player_of(
    window: WindowId,
    cx: &App,
) -> Option<Rc<crate::screens::soundboard::player::Player>> {
    ui_of(window, cx)?.player.clone()
}

/// Tests (the `testing` feature): every media session started from here plays its soundboard sounds into this sink
/// (a recording one) instead of the call's speaker ([`MediaSession::start_with_sink`]).
#[cfg(feature = "testing")]
pub struct TestSoundSink(pub dilla_media::playout::PlayoutSink);

#[cfg(feature = "testing")]
impl gpui::Global for TestSoundSink {}

/// The window whose call is this device's (one call per device), else the active window: where the app-wide mute and
/// deafen keys act.
fn call_window(cx: &App) -> Option<WindowId> {
    cx.try_global::<VoiceAreas>()
        .and_then(|a| {
            a.windows
                .iter()
                .find(|(_, u)| in_a_call(u))
                .map(|(w, _)| *w)
        })
        .or_else(|| cx.active_window().map(|w| w.window_id()))
}

/// Whether `ui`'s client is joining or in a call, by the client's own current state (not the window's last synced
/// one, which may not show a join that just started).
fn in_a_call(ui: &VoiceUi) -> bool {
    ui.client
        .as_ref()
        .map_or(ui.state.voice.call.phase != CallPhase::Idle, |c| {
            c.state().borrow().voice.call.phase != CallPhase::Idle
        })
}

/// Lets go of `window`'s voice area as it closes (`windows::on_closed`): a call still on there is left at once (the
/// media link is cut, Idle published, the Remove sent), its media session is dropped with the area, and its client is
/// no longer held.
pub fn window_closed(window: WindowId, cx: &mut App) {
    release_ptt(window, cx);
    crate::screens::soundboard::forget_window(window, cx);
    let Some(ui) = cx
        .try_global::<VoiceAreas>()
        .is_some()
        .then(|| cx.global_mut::<VoiceAreas>().windows.remove(&window))
        .flatten()
    else {
        return;
    };
    if in_a_call(&ui)
        && let Some(client) = &ui.client
    {
        drop(client.voice().leave());
    }
    // Its repaint loop finds the area gone and ends.
    ui.wake.notify_one();
    drop(ui);
    // A call never outlives its window (it is left above), so with the last window gone system-wide shortcuts stop
    // observing until a window opens again (#161, I3).
    crate::native::global_keys::refresh(cx);
}

/// The window whose call this device is in (connected, with a channel): the call the voice overlay shows. One call per
/// device, so there is at most one.
pub fn live_call_window(cx: &App) -> Option<WindowId> {
    cx.try_global::<VoiceAreas>()?
        .windows
        .iter()
        .find(|(_, u)| {
            u.state.voice.call.phase == CallPhase::In && u.state.voice.call.channel.is_some()
        })
        .map(|(w, _)| *w)
}

/// Whether a window has a voice area (an open window of the app): system-wide shortcuts observe only then.
pub fn has_windows(cx: &App) -> bool {
    cx.try_global::<VoiceAreas>()
        .is_some_and(|a| !a.windows.is_empty())
}

/// Lets go of push to talk in every window (system-wide shortcuts stopped or registered again while the key was held).
pub fn release_all_ptt(cx: &mut App) {
    let windows: Vec<WindowId> = cx
        .try_global::<VoiceAreas>()
        .map(|a| a.windows.keys().copied().collect())
        .unwrap_or_default();
    for w in windows {
        release_ptt(w, cx);
    }
}

/// Lets go of the voice areas of windows that are gone and were not let go by the close hook.
fn prune(keep: WindowId, cx: &mut App) {
    let live: std::collections::HashSet<WindowId> =
        cx.windows().iter().map(|w| w.window_id()).collect();
    let Some(areas) = cx.try_global::<VoiceAreas>() else {
        return;
    };
    let gone: Vec<WindowId> = areas
        .windows
        .keys()
        .filter(|w| **w != keep && !live.contains(w))
        .copied()
        .collect();
    for w in gone {
        window_closed(w, cx);
    }
}

/// A tile filling its window (CallTile.tsx `toggleFullscreen`: the web's element full screen): which, whether the window
/// went full screen for it ([`crate::fullscreen`]), and the focus that takes Escape.
pub struct TileFullscreen {
    pub key: TileKey,
    made_window: bool,
    focus: FocusHandle,
}

/// The tile's full-screen action: `key` fills the window (the window full screen, only the tile drawn), or, shown
/// already, goes back to the stage.
pub fn toggle_tile_fullscreen(key: TileKey, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    if ui_of(w, cx).is_none() {
        return;
    }
    if ui_of(w, cx)
        .and_then(|u| u.fullscreen.as_ref())
        .is_some_and(|f| f.key == key)
    {
        exit_tile_fullscreen(w, cx);
        return;
    }
    exit_tile_fullscreen(w, cx);
    let made_window = crate::fullscreen::enter(window);
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    let ui = ui_mut(w, cx);
    ui.focused = Some(key.clone());
    ui.user_focused = true;
    ui.tiles_take_focus = false;
    ui.fullscreen = Some(TileFullscreen {
        key,
        made_window,
        focus,
    });
    window.refresh();
    crate::screens::effects::wake(w, cx);
}

/// The full-screen tile goes back to the stage (Escape, its button, the stream gone, the call ended), and the window out
/// of full screen if it went in for the tile.
pub fn exit_tile_fullscreen(w: WindowId, cx: &mut App) {
    let Some(f) = ui_of(w, cx)
        .is_some()
        .then(|| ui_mut(w, cx).fullscreen.take())
        .flatten()
    else {
        return;
    };
    ui_mut(w, cx).tiles_take_focus = true;
    crate::fullscreen::leave(w, f.made_window, cx);
    cx.refresh_windows();
    crate::screens::effects::wake(w, cx);
}

/// [`exit_tile_fullscreen`] for something beside the stage that takes the keyboard: the tiles do not.
pub fn exit_tile_fullscreen_to(w: WindowId, cx: &mut App) {
    exit_tile_fullscreen(w, cx);
    if ui_of(w, cx).is_some() {
        ui_mut(w, cx).tiles_take_focus = false;
    }
}

/// Whether `w` shows this device's own camera or share large: full screen, or as the stage's one focused tile among
/// others. The seasonal effects pause then, so no snow is drawn over what you are sending.
pub fn own_media_shown_full(w: WindowId, cx: &App) -> bool {
    let Some(ui) = ui_of(w, cx) else {
        return false;
    };
    let Some(own) = own_device(&ui.state) else {
        return false;
    };
    if ui.fullscreen.as_ref().is_some_and(|f| f.key.device == own) {
        return true;
    }
    let (Some(k), Some(channel)) = (ui.focused.as_ref(), ui.state.voice.call.channel) else {
        return false;
    };
    // The cheap tests first: `tiles` allocates, so it is asked only of the one case that can pause the layer.
    k.device == own && !media_hidden(&ui.state, channel) && {
        let keys = tiles(&ui.state, channel);
        keys.len() > 1 && keys.contains(k)
    }
}

/// The tile `w` shows full screen, if any.
pub fn fullscreen_tile(w: WindowId, cx: &App) -> Option<TileKey> {
    ui_of(w, cx)?.fullscreen.as_ref().map(|f| f.key.clone())
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): every window area that holds it goes,
/// with its media session (the call was left by the caller first; this is not `windows::on_closed`, which leaves it).
pub fn release(client: &Rc<Client>, cx: &mut App) {
    if !cx.has_global::<VoiceAreas>() {
        return;
    }
    let_go(cx, |_, ui| {
        ui.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, client))
    });
}

/// Test hook: `window`'s voice area is let go as a released client's is.
#[cfg(feature = "test-hooks")]
pub fn window_released_for_tests(window: WindowId, cx: &mut App) {
    let_go(cx, |w, _| *w == window);
}

/// Lets go of the voice areas `gone` picks, each with its window's soundboard (an add or edit dialog stays open without a
/// call, so the call's end does not close it); a tile one showed full screen gives its window back out of full screen.
fn let_go(cx: &mut App, gone: impl Fn(&WindowId, &VoiceUi) -> bool) {
    if !cx.has_global::<VoiceAreas>() {
        return;
    }
    // While its player is still there: a preview is stopped.
    let windows = &cx.global::<VoiceAreas>().windows;
    let going: Vec<WindowId> = windows
        .iter()
        .filter(|(w, ui)| gone(w, ui))
        .map(|(w, _)| *w)
        .collect();
    for w in going {
        crate::screens::soundboard::forget_window(w, cx);
    }
    let mut restore = Vec::new();
    cx.global_mut::<VoiceAreas>().windows.retain(|w, ui| {
        let keep = !gone(w, ui);
        // A tile shown full screen goes with its client: the window comes back out of full screen.
        if !keep && let Some(f) = ui.fullscreen.take() {
            restore.push((*w, f.made_window));
        }
        keep
    });
    for (w, made) in restore {
        crate::fullscreen::leave(w, made, cx);
    }
}

/// The shell's way to open a voice channel's stage (Shell.tsx `openVoice`).
pub type OpenVoice = Rc<dyn Fn(ChannelId, &mut App)>;

/// `window`'s shell's way to open a voice channel, set on each render of the shell.
pub fn set_open_voice(window: WindowId, open: OpenVoice, cx: &mut App) {
    ui_mut(window, cx).open_voice = Some(open);
}

/// How a window's shell goes to a route.
pub type OpenRoute = Rc<dyn Fn(crate::router::Route, &mut App)>;

/// `window`'s shell's way to a route, set on each render of the shell.
pub fn set_open_route(window: WindowId, open: OpenRoute, cx: &mut App) {
    ui_mut(window, cx).open_route = Some(open);
}

/// Opens this device's call in `window` (the call panel's name, Jonas 2026-12-04: the top bar's chip is gone): the voice
/// channel's stage, or the DM of a DM call.
pub fn open_call(window: WindowId, cx: &mut App) {
    let Some((route, open)) =
        ui_of(window, cx).and_then(|u| Some((call_route(&u.state)?, u.open_route.clone()?)))
    else {
        return;
    };
    open(route, cx);
}

/// Opens `channel`'s stage in `window` (the person menu's Move to), through its shell.
pub fn open_voice(window: WindowId, channel: ChannelId, cx: &mut App) {
    if let Some(open) = ui_of(window, cx).and_then(|u| u.open_voice.clone()) {
        open(channel, cx);
    }
}

/// `window`'s shell's way out of the AFK page (Shell.tsx `onLeaveAfk`), set on each render of the shell.
pub fn set_come_back(window: WindowId, come_back: crate::screens::ring::OnComeBack, cx: &mut App) {
    ui_mut(window, cx).come_back = Some(come_back);
}

/// The slot context of the stage's channel, from what `ui` holds (the ring area's stage reads take one).
fn stage_ctx(ui: &VoiceUi, channel: &Channel) -> crate::slots::SlotCx {
    crate::slots::SlotCx {
        state: ui.state.clone(),
        client: ui.client.clone(),
        community: Some(channel.community_id),
        channel: Some(channel.id),
        clock: crate::screens::shell::Clock::Local,
        workspace: None,
        composer: None,
    }
}

/// The AFK channel's page (VoiceView.tsx `AfkPage`), in place of the stage, when `channel` is its server's AFK channel:
/// the stage's title bar, the stage notice and the ring area's page (Task 18: who is away, the server's timeout, Go AFK
/// or Come back). A server whose AFK snapshot is not read yet is asked for it (`Ring::load_afk` reads one at a time) and
/// shows the ordinary stage meanwhile.
fn afk_stage(channel: &Channel, w: WindowId, cx: &mut App) -> Option<AnyElement> {
    // CallStage.css:131: `d-up` over `--duration-focus-in` (`ease`) on the AFK column when the page opens.
    let enter = |column: Div, cx: &App| {
        dilla_desktop_ui::motion::up_in(
            column,
            "voice-afk-enter",
            std::time::Duration::ZERO,
            dilla_desktop_ui::tokens::motion::FOCUS_IN,
            dilla_desktop_ui::motion::EASE,
            cx,
        )
    };
    let ui = ui_of(w, cx)?;
    let community = channel.community_id;
    if !shows_afk_page(&ui.state, channel) {
        if let Some(client) = &ui.client
            && !ui.state.ring.afk.contains_key(&community)
        {
            drop(client.ring().load_afk(community));
        }
        return None;
    }
    let ctx = stage_ctx(ui, channel);
    let come_back = ui
        .come_back
        .clone()
        .unwrap_or_else(|| Rc::new(|_: &mut Window, _: &mut App| {}));
    let page = crate::screens::ring::afk_page(&ctx, community, come_back)?;
    let stage = div()
        .id("voice-stage")
        .a11y_unnamed(Role::Region)
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(color::BG)
        .child(stage_title(
            channel,
            IconName::Moon,
            t("voice.header.afk").to_owned(),
            None,
        ))
        .children(ring_notice(&ctx.state, channel))
        .child(div().flex_1().min_h_0().child(tracked(
            "voice-afk-page",
            // `.d-call-stage__afk` fills the stage and centres its column.
            enter(div().size_full().flex().flex_col().child(page), cx),
        )));
    Some(tracked("voice-stage-root", stage).into_any_element())
}

/// The stage's title bar (VoiceView.tsx: the voice channel's `ChannelHeader`), with the buttons in `end`: the 14px glyph,
/// the name in 13.5px/700 and the topic in 12px --fg-2, on the 44px bar with its hairline.
fn stage_title(channel: &Channel, glyph: IconName, topic: String, end: Option<AnyElement>) -> Div {
    div()
        .flex_none()
        .h(layout::CHANNEL_HEADER_H)
        .pl(px(m::HEADER_LEFT))
        .pr(px(m::HEADER_RIGHT))
        .flex()
        .items_center()
        .gap(px(m::HEADER_GAP))
        .bg(color::BG)
        .border_b_1()
        .border_color(color::HAIRLINE)
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(m::HEADER_TITLE_GAP))
                .child(
                    Icon::new(glyph)
                        .size(px(m::HEADER_GLYPH))
                        .color(color::FG_3),
                )
                .child(
                    line(
                        channel.name.clone(),
                        text::BASE,
                        dilla_desktop_ui::text::root_line_height(text::BASE),
                        color::FG,
                    )
                    .weight(font::WEIGHT_DISPLAY)
                    .ellipsis(),
                ),
        )
        .child(
            div().flex_1().min_w_0().overflow_hidden().child(
                line(
                    topic,
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_2,
                )
                .ellipsis(),
            ),
        )
        .children(end)
}

/// CallStage.tsx `CallStageNotice.kind`: the RV-3 pause banner, a block notice, or a transient notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Paused,
    Blocked,
    Info,
}

impl NoticeKind {
    /// CallStage.tsx `hideMedia`: while a pause or a block shows, no tile shows media and no screen tile is drawn.
    pub fn hides_media(self) -> bool {
        self != NoticeKind::Info
    }
}

/// One stage notice (CallStage.tsx `CallStageNotice`): its kind and line, the changed contact whose comparison it offers
/// (`voice.pausedAction`), and the element id the tests find it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageNotice {
    pub kind: NoticeKind,
    pub text: String,
    pub compare: Option<UserId>,
    pub id: &'static str,
}

/// VoiceView.tsx `stageNotice` (:268-307) for `channel`, the parts the desktop's state holds, in the web's order: this
/// device's call paused, then a block ([`call_notice`]), then the line an AFK move left on the stage of a voice channel
/// of that server (`ring::afk_moved`, the web's `call.notice`). The web's `voice.failed` and microphone lines are the
/// media notice here ([`notice`]), drawn when no stage notice shows; `voice.removedNotMember` has no desktop state.
pub fn stage_notice(state: &AppState, channel: &Channel) -> Option<StageNotice> {
    if let Some(n) = call_notice(state, channel.id) {
        return Some(n);
    }
    let afk_channel = state
        .ring
        .afk
        .get(&channel.community_id)
        .and_then(|s| s.channel);
    let moved = state
        .ring
        .afk_notice
        .as_ref()
        .filter(|n| n.community == channel.community_id && afk_channel != Some(channel.id))
        .and_then(|_| {
            crate::screens::ring::afk_moved(state, |id| {
                state
                    .channel(id)
                    .map(|c| c.name.clone())
                    .unwrap_or_default()
            })
        })?;
    Some(StageNotice {
        kind: NoticeKind::Info,
        text: moved,
        compare: None,
        id: "voice-afk-moved",
    })
}

/// The notices of `channel` that hide its media (VoiceView.tsx:276-294): this device's call paused (`OwnCall::paused`,
/// the web's slice phase `paused`) says `voice.held` for any refusal but a changed identity, else `voice.paused` naming
/// the changed contact (empty when none is known) and offering the comparison when one is; then a block (Task 18's
/// `ring::block_notice`, the web's phase `blocked`).
fn call_notice(state: &AppState, channel: ChannelId) -> Option<StageNotice> {
    let call = &state.voice.call;
    if call.channel == Some(channel) && call.paused() {
        if call.error.as_deref() != Some("E_UMK_CHANGED") {
            return Some(StageNotice {
                kind: NoticeKind::Paused,
                text: t("voice.held").to_owned(),
                compare: None,
                id: "voice-paused",
            });
        }
        let name = call
            .changed_user
            .map(|u| dilla_client::features::ring::name_of(state, u))
            .unwrap_or_default();
        return Some(StageNotice {
            kind: NoticeKind::Paused,
            text: tf("voice.paused", &[("name", &name)]),
            compare: call.changed_user,
            id: "voice-paused",
        });
    }
    let n = crate::screens::ring::block_notice(state, channel, |u| {
        dilla_client::features::ring::name_of(state, u)
    })?;
    Some(StageNotice {
        kind: NoticeKind::Blocked,
        text: n.text,
        compare: n.compare,
        id: "voice-blocked",
    })
}

/// Whether `channel`'s stage hides its media now (CallStage.tsx `hideMedia`): its notice is a pause or a block. The
/// tiles then show no frames, no stats and nobody speaking, and the screen tiles go.
pub fn media_hidden(state: &AppState, channel: ChannelId) -> bool {
    call_notice(state, channel).is_some_and(|n| n.kind.hides_media())
}

/// The stage notice of `channel` ([`stage_notice`]), drawn: on the stage, in the DM call box and as the DM's strip.
pub fn ring_notice(state: &AppState, channel: &Channel) -> Option<AnyElement> {
    stage_notice(state, channel).map(notice_strip)
}

/// One stage notice (CallStage.tsx's notice region, `role="status"`): its glyph, its line, and the comparison it offers
/// (`voice.pausedAction`) whenever it names a changed contact, as the web's (VoiceView.tsx :283, :293). See
/// [`compare_changed`] for what the action does.
fn notice_strip(n: StageNotice) -> AnyElement {
    let action = n.compare.map(|user| {
        let button = tracked_box(
            "voice-notice-compare",
            dilla_desktop_ui::components::Button::new(
                "voice-notice-compare-b",
                t("voice.pausedAction"),
            )
            .on_click(move |_, window, cx| compare_changed(user, window, cx)),
        );
        (button.into_any_element(), button_baseline())
    });
    // Task 12: an AFK move's line is a one-time note, so the person can close it (a Button: focusable, named "Close").
    let action = action.or_else(|| {
        (n.id == "voice-afk-moved").then(|| {
            let button = tracked_box(
                "voice-notice-dismiss",
                dilla_desktop_ui::components::Button::new(
                    "voice-notice-dismiss-b",
                    t("voice.notice.dismiss"),
                )
                .on_click(|_, window, cx| dismiss_afk_notice(window, cx)),
            );
            (button.into_any_element(), button_baseline())
        })
    });
    let id = n.id;
    tracked_box(
        id,
        notice_box(n.kind, n.text.clone(), action)
            .id(ElementId::Name(format!("{id}-region").into()))
            .a11y(Role::Status, n.text)
            .live(dilla_desktop_ui::a11y::Live::Polite),
    )
    .into_any_element()
}

/// The stage notice's Compare for the changed contact `user`. The web's action opens Settings → Privacy, which compares
/// once the contact's trust record is there; here the record the window holds opens the comparison in place, and with
/// no record held (trust not read yet) it opens Privacy as the web does.
fn compare_changed(user: UserId, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let record = ui_of(w, cx).and_then(|u| {
        u.state
            .trust
            .contacts
            .iter()
            .find(|r| r.user_id == user)
            .cloned()
    });
    match record {
        Some(record) => {
            let client = client_of(w, cx);
            crate::screens::dms::compare::open(w, &record, client, cx);
        }
        None => crate::screens::dms::navigate(crate::screens::dms::Nav::Privacy, window, cx),
    }
}

impl VoiceUi {
    /// `next` becomes the state the stage draws from: the person's own choice of focus goes when the call does, and a new
    /// remote share takes the focus ([`auto_focus`]).
    fn take_state(&mut self, next: Arc<AppState>) {
        self.user_focused = user_focus_kept(&self.state, &next, self.user_focused);
        // Review minor 2: a focused tile that is gone (a share that ended) is dropped, as the draw already shows the grid;
        // an Escape there is then no choice of the person's.
        let here = next
            .voice
            .call
            .channel
            .map(|ch| tiles(&next, ch))
            .unwrap_or_default();
        let main_before = self.focused.clone();
        if self.focused.as_ref().is_some_and(|f| !here.contains(f)) {
            self.focused = None;
        }
        if let Some(share) = auto_focus(&self.state, &next, self) {
            self.focused = Some(share);
        }
        // The selection stays with its tile when others come and go, and the keyboard when the main tile changes.
        let before = self.state.voice.call.channel;
        let before = before.map(|ch| tiles(&self.state, ch)).unwrap_or_default();
        let main = focused_at(&self.state, main_before.as_ref(), &before);
        let now = focused_at(&next, self.focused.as_ref(), &here);
        if self.stood_on.is_none() && main.map(|at| &before[at]) != now.map(|at| &here[at]) {
            let strip = main.map(|main| strip_stop(self.strip_at, main, before.len()));
            self.stood_on = Some((
                before.get(main.unwrap_or(self.selected)).cloned(),
                strip.and_then(|at| before.get(at)).cloned(),
            ));
        }
        if before != here {
            for at in [&mut self.selected, &mut self.strip_at] {
                if let Some(now) = before
                    .get(*at)
                    .and_then(|k| here.iter().position(|h| h == k))
                {
                    *at = now;
                }
            }
        }
        self.state = next;
    }

    /// The tiles' focus handle, once the stage has drawn (the arrows and Enter act while it holds the focus).
    pub fn tiles_focus_handle(&self) -> Option<FocusHandle> {
        self.tiles_focus.clone()
    }

    /// The film strip's focus handle, once the stage has drawn.
    pub fn strip_focus_handle(&self) -> Option<FocusHandle> {
        self.strip_focus.clone()
    }

    /// The handle that tile `at` of `keys` has the focus by.
    fn tile_focus(&self, keys: &[TileKey], at: usize) -> Option<FocusHandle> {
        match focused_at(&self.state, self.focused.as_ref(), keys) {
            Some(main) if main != at => self.strip_focus.clone(),
            _ => self.tiles_focus.clone(),
        }
    }

    /// The handle the tile `key` has the focus by.
    fn focus_of(&self, key: &TileKey) -> Option<FocusHandle> {
        let keys = tiles(&self.state, self.state.voice.call.channel?);
        self.tile_focus(&keys, keys.iter().position(|k| k == key)?)
    }

    /// Selects tile `at`: it has the tiles' tab stop, or the strip's.
    fn select(&mut self, at: usize) {
        self.selected = at;
        let keys = self.state.voice.call.channel;
        let keys = keys.map(|ch| tiles(&self.state, ch)).unwrap_or_default();
        if focused_at(&self.state, self.focused.as_ref(), &keys) != Some(at) {
            self.strip_at = at;
        }
    }

    /// #37: Add sound's focus handle (the own share tile's), once the stage drew.
    pub fn add_sound_focus(&self) -> Option<FocusHandle> {
        self.add_sound_focus.clone()
    }

    /// Share quality badge Task 3: the watch count's focus handle on the share of `device`, once the stage drew it.
    pub fn watch_focus(&self, device: DeviceId) -> Option<FocusHandle> {
        self.watch_focus.get(&device).cloned()
    }

    /// Test hook: how many watchers the share of `device` shows now, as its tile's count draws it.
    #[cfg(feature = "test-hooks")]
    pub fn watchers_shown(&self, device: DeviceId) -> usize {
        self.watch_shown
            .get(&device)
            .map_or(0, |(list, _)| list.len())
    }

    /// The call bar's Share label and its arrow, once the stage drew.
    pub fn share_bar_focus(&self) -> Option<(FocusHandle, FocusHandle)> {
        self.share_bar_focus.clone()
    }

    /// The voice panel's share button, once the panel drew.
    pub fn dock_share_focus(&self) -> Option<FocusHandle> {
        self.dock_share_focus.clone()
    }

    /// Test hook: `image` is the newest frame of `stream`, drawn while this window has no media session.
    #[cfg(feature = "test-hooks")]
    pub fn put_test_frame(&mut self, stream: StreamKey, image: Arc<RenderImage>) {
        self.test_frames.insert(stream, image);
    }

    /// A test's prebuilt frame of `key`, drawn while there is no media session (as [`stage`] draws them).
    #[cfg(feature = "test-hooks")]
    fn test_frame(&self, key: &StreamKey) -> Option<Arc<RenderImage>> {
        if self.session.is_some() {
            return None;
        }
        self.test_frames.get(key).cloned()
    }

    /// Test hook: the remote streams' newest frames, drawn as a media session's are while this window has none.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_videos(&mut self, videos: RemoteVideos) {
        self.test_feed.set_remote(&videos);
    }

    /// Test hook: [`Self::set_test_videos`] as they land at `now` (a fake clock drives the badges' once-a-second measure).
    #[cfg(feature = "test-hooks")]
    pub fn set_test_videos_at(&mut self, videos: RemoteVideos, now: std::time::Instant) {
        self.test_feed.set_remote_at(&videos, now);
    }

    /// Test hook: what this device sends ([`session::MediaSession::local_videos`]), while this window has no media session.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_local_videos(&mut self, videos: LocalVideos) {
        self.test_feed.set_local(&videos);
    }

    /// Test hook: the quality the sharer of `stream` chose, as the call's word on it sets it ([`frames::FrameFeed`]),
    /// while this window has no media session.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_share_setting(
        &mut self,
        stream: &StreamKey,
        setting: Option<frames::ShareQuality>,
    ) {
        self.test_feed.set_share_setting(stream, setting);
    }

    /// Test hook: the quality this device's own screen share runs at, while this window has no media session.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_own_setting(&mut self, options: ShareOptions) {
        self.test_feed.set_own_setting(options);
    }

    /// Test hook: the image a stream's tile draws now, if any.
    #[cfg(feature = "test-hooks")]
    pub fn frame_image_for_tests(&self, stream: &StreamKey) -> Option<Arc<RenderImage>> {
        self.images.get(stream).map(|(_, i)| i.clone())
    }

    /// Where this window's video comes from: its media session's feed (a test's while it has none).
    fn feed(&self) -> Option<Arc<frames::FrameFeed>> {
        match self.session.as_ref() {
            Some(s) => Some(s.feed().clone()),
            #[cfg(feature = "test-hooks")]
            None => Some(self.test_feed.clone()),
            #[cfg(not(feature = "test-hooks"))]
            None => None,
        }
    }

    /// Test hook: how many times a stage or DM call box drew its video.
    #[cfg(feature = "test-hooks")]
    pub fn video_draws_for_tests(&self) -> u64 {
        self.video_draws
    }

    /// Test hook: the frame counter of the image a stream's tile draws now, if any.
    #[cfg(feature = "test-hooks")]
    pub fn drawn_frames_for_tests(&self, stream: &StreamKey) -> Option<u64> {
        self.images.get(stream).map(|(n, _)| *n)
    }

    /// Test hook: the image built for a remote stream's newest frame, before any draw.
    #[cfg(feature = "test-hooks")]
    pub fn built_image_for_tests(&self, stream: &StreamKey) -> Option<Arc<RenderImage>> {
        let feed = self.feed()?;
        let images = feed.images();
        images.remote.get(stream).map(|v| v.image.clone())
    }
}

/// `voice-sim quality`'s badge: `1080p60` (the setting), `1080p60/720p15` (the setting and a lower live value),
/// `/720p15` (the live value only).
#[cfg(feature = "test-hooks")]
fn sim_badge(spec: &str) -> Option<frames::ShareBadge> {
    let quality = |q: &str| {
        let (height, fps) = q.split_once('p')?;
        Some(frames::ShareQuality {
            height: height.parse().ok()?,
            fps: fps.parse().ok()?,
        })
    };
    let (setting, live) = match spec.split_once('/') {
        Some(("", live)) => (None, Some(quality(live)?)),
        Some((setting, live)) => (Some(quality(setting)?), Some(quality(live)?)),
        None => (Some(quality(spec)?), None),
    };
    Some(frames::ShareBadge {
        setting,
        live,
        lower: setting.is_some() && live.is_some(),
    })
}

/// The person in a call named `person` (a name or a username), as `voice-sim` finds them.
#[cfg(feature = "test-hooks")]
fn sim_person(state: &AppState, person: &str) -> Option<(UserId, DeviceId)> {
    state
        .voice
        .calls
        .iter()
        .flat_map(|(ch, c)| c.participants.iter().map(move |p| (*ch, p)))
        .find(|(ch, p)| {
            let name = name_of(state, state.channel(*ch), p.user_id);
            name.eq_ignore_ascii_case(person)
                || state
                    .members
                    .values()
                    .flatten()
                    .any(|m| m.user_id == p.user_id && m.username.eq_ignore_ascii_case(person))
        })
        .map(|(_, p)| (p.user_id, p.device_id))
}

/// The colour bars of `voice-sim`'s test pattern: eight vertical bars over a grey ramp, 320x180, as a frame gpui draws.
#[cfg(feature = "test-hooks")]
fn test_pattern_image() -> Arc<RenderImage> {
    const BARS: [[u8; 3]; 8] = [
        [235, 235, 235],
        [235, 235, 16],
        [16, 235, 235],
        [16, 235, 16],
        [235, 16, 235],
        [235, 16, 16],
        [16, 16, 235],
        [16, 16, 16],
    ];
    let (w, h) = (320u32, 180u32);
    let buf = image::RgbaImage::from_fn(w, h, |x, y| {
        if y >= h * 3 / 4 {
            let g = (x * 255 / (w - 1)) as u8;
            return image::Rgba([g, g, g, 255]);
        }
        let [r, g, b] = BARS[(x * 8 / w) as usize];
        // gpui draws BGRA.
        image::Rgba([b, g, r, 255])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

/// The automation command `voice-sim media <person>`, `speaking <person>`, `camera <person> test-pattern` or `screen <person>
/// test-pattern`: `person` (a name or username in the stage's call) gets simulated media, so a tile of theirs shows, and
/// is heard speaking, shows a static camera frame, or shows a static screen frame. `paused <person>` pauses the call
/// as a refused epoch does for `person`'s changed identity (`RefusedEpoch::Pause`). `joining <own person>` holds this device's
/// call at `Joining`, and `link <own person> <ms>` sets its ping (a loss of 0, a rate of (2, 56)): the panel's states. The simulation is kept over every later
/// state (feature `test-hooks`; the GPUI-only references of `voice/stage-group` are made with it).
#[cfg(feature = "test-hooks")]
pub fn simulate(
    window: WindowId,
    what: &str,
    person: &str,
    pattern: Option<&str>,
    cx: &mut App,
) -> Result<(), String> {
    let ui = ui_mut(window, cx);
    if what == "stranger" {
        // A stream in the room whose identity is no device of the call: `voice-sim stranger <identity>`.
        ui.sim.remotes.push(SfuRemote::Other(person.to_owned()));
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    if what == "stats" {
        // The connection statistics' numbers, held still: `voice-sim stats <good|weak|sharing>` (the frames' 2, 3 and 4).
        let (ping, loss, snapshot) = stats_sim(person)?;
        ui.sim.link = Some(ping);
        ui.sim.link_loss = Some(loss);
        if let Some(session) = &ui.session {
            session.set_conn_snapshot(Some(snapshot.clone()));
        }
        ui.sim.conn = Some(snapshot);
        ui.sim.host = Some("media.example.org".to_owned());
        ui.sim.since = Some(std::time::Duration::from_secs(12 * 60 + 34));
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    let state = ui.state.clone();
    let found = state
        .voice
        .calls
        .iter()
        .flat_map(|(ch, c)| c.participants.iter().map(move |p| (*ch, p)))
        .find(|(ch, p)| {
            let name = name_of(&state, state.channel(*ch), p.user_id);
            name.eq_ignore_ascii_case(person)
                || state
                    .members
                    .values()
                    .flatten()
                    .any(|m| m.user_id == p.user_id && m.username.eq_ignore_ascii_case(person))
        })
        .map(|(_, p)| (p.user_id, p.device_id))
        .ok_or_else(|| format!("nobody called `{person}` is in a call"))?;
    let (user, found) = found;
    if what == "quality" {
        // A share's badge: `voice-sim quality <person> 1080p60` (the setting), `.. 1080p60/720p15` (the setting and a
        // lower live value), `.. /720p15` (an older sharer: the live value only).
        let badge = pattern.and_then(sim_badge).ok_or_else(|| {
            "`voice-sim quality <person> <setting>[/<live>]`, e.g. 1080p60/720p15".to_owned()
        })?;
        ui.sim.badges.insert(
            StreamKey {
                device: found.hex(),
                kind: ShareKind::Screen,
            },
            badge,
        );
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        // The layer draws the badge with the picture.
        layer::redraw(window, cx);
        return Ok(());
    }
    if what == "watching" || what == "watchers-open" {
        // Who watches a share: `voice-sim watching <person> <sharer>`; its list held open: `voice-sim watchers-open
        // <sharer>` (share quality badge Task 3).
        if what == "watchers-open" {
            ui.sim.watchers_open = Some(found);
        } else {
            let sharer = pattern
                .and_then(|p| sim_person(&state, p))
                .ok_or_else(|| "`voice-sim watching <person> <sharer>`".to_owned())?;
            ui.sim.watching.push((user, found, sharer.1));
        }
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    if what == "share" && pattern == Some("test-pattern") {
        // This device shares its screen, a static test pattern on its tile: `voice-sim share <own person> test-pattern`.
        if own_device(&state) != Some(found) {
            return Err(format!("`{person}` is not this device"));
        }
        ui.sim.own_share = true;
        ui.test_frames.insert(
            StreamKey {
                device: found.hex(),
                kind: ShareKind::Screen,
            },
            test_pattern_image(),
        );
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    if what == "joining" || what == "link" {
        // This device's call is held joining, or its link is set: `voice-sim joining <own person>`,
        // `voice-sim link <own person> <ms>` (R12).
        if own_device(&state) != Some(found) {
            return Err(format!("`{person}` is not this device"));
        }
        if what == "joining" {
            ui.sim.phase = Some(CallPhase::Joining);
        } else {
            let ms = pattern
                .and_then(|p| p.parse::<u32>().ok())
                .ok_or_else(|| "`voice-sim link <person> <ms>` needs a ping in ms".to_owned())?;
            ui.sim.link = Some(ms);
            ui.sim.link_loss = None;
        }
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    if what == "paused" {
        // The call is paused by `person`'s changed identity: `voice-sim paused <person>`.
        ui.sim.paused = Some(user);
        let next = ui.sim.over(ui.state.clone());
        ui.take_state(next);
        return Ok(());
    }
    // `media`, `speaking`, `camera` and `screen` give the device a verified peer (roster, room and frames); `connecting`
    // only the roster, `unverified` only the room, `not-heard` both but no frame.
    let (roster, remote, verified) = match what {
        "media" | "speaking" | "camera" | "screen" => (true, true, true),
        "connecting" => (true, false, false),
        "unverified" => (false, true, false),
        "not-heard" => (true, true, false),
        other => return Err(format!("unknown voice-sim `{other}`")),
    };
    for (on, set) in [
        (roster, &mut ui.sim.roster),
        (verified, &mut ui.sim.verified),
    ] {
        if on {
            set.insert(found);
        }
    }
    if remote {
        ui.sim.remotes.push(SfuRemote::Device(found));
    }
    match (what, pattern) {
        ("media" | "connecting" | "unverified" | "not-heard", None) => {}
        ("speaking", None) => {
            ui.sim.speaking.insert(found);
        }
        ("camera" | "screen", Some("test-pattern")) => {
            let kind = if what == "screen" {
                ShareKind::Screen
            } else {
                ShareKind::Camera
            };
            if what == "screen" {
                ui.sim.screens.insert(found);
            }
            ui.test_frames.insert(
                StreamKey {
                    device: found.hex(),
                    kind,
                },
                test_pattern_image(),
            );
        }
        _ => return Err(format!("unknown voice-sim `{what}`")),
    }
    let next = ui.sim.over(ui.state.clone());
    ui.take_state(next);
    crate::screens::overlay::controller::OverlayController::sync(cx);
    Ok(())
}

/// `voice-sim stats <variant>`'s link and snapshot: the reference frames' numbers (the frames' VP9 is VP8 here).
/// `good` is frame 2 (ping 3 ms over 2 to 5, jitter 1 ms, no loss, direct UDP, no reconnects), `weak` frame 3 (ping
/// 248 ms over 44 to 302, jitter 41 ms, 3.1 % loss, relayed over TCP, 3 reconnects, 441 of 14 210 packets lost) and
/// `sharing` frame 4 (good, and a 1920 x 1080 30 fps VP8 screen send at 2 400 kb/s).
#[cfg(feature = "test-hooks")]
fn stats_sim(variant: &str) -> Result<(u32, f32, conn::ConnSnapshot), String> {
    use dilla_media::Limitation;
    use dilla_media::room::{IceCandidateType, IceServerTransportProtocol, LinkPath, LinkProtocol};
    let mic = |kbps, remote_lost| conn::MicLine {
        mime: "audio/opus".to_owned(),
        clock_hz: 48_000,
        kbps: Some(kbps),
        packets_sent: 14_210,
        remote_lost: Some(remote_lost),
    };
    let good_pings: Vec<u32> = vec![
        3, 4, 3, 3, 3, 5, 3, 3, 4, 3, 2, 2, 3, 3, 3, 4, 3, 2, 3, 2, 2, 3, 4, 3, 2, 3, 3, 3, 3, 4,
        3, 2, 3, 2, 3, 4, 4, 3, 2, 3, 3, 4, 2, 4, 3, 3, 3, 2, 3, 3, 3, 3, 3, 3, 3, 2, 4, 3, 3, 3,
    ];
    let good = conn::ConnSnapshot {
        jitter_ms: Some(1),
        pings: good_pings,
        mic: Some(mic(32, 0)),
        receiving_kbps: Some(64),
        people: 2,
        videos: Vec::new(),
        path: Some(LinkPath {
            candidate: IceCandidateType::Host,
            protocol: LinkProtocol::Udp,
            relay: None,
        }),
        reconnects: 0,
        reconnecting: false,
        decrypt_failed: 0,
        // No dock history and no seeded slots: all 60 points are real 1 s reads, so Copy has no "(earlier: every 2 s)"
        // line.
        earlier: Vec::new(),
        seeded: 0,
    };
    match variant {
        "good" => Ok((3, 0.0, good)),
        "sharing" => Ok((
            3,
            0.0,
            conn::ConnSnapshot {
                videos: vec![conn::VideoLine {
                    source: ShareKind::Screen,
                    width: 1920,
                    height: 1080,
                    fps: 30.0,
                    limit: Limitation::None,
                    mime: "video/VP8".to_owned(),
                    kbps: Some(2_400),
                }],
                ..good
            },
        )),
        "weak" => Ok((
            248,
            3.1,
            conn::ConnSnapshot {
                jitter_ms: Some(41),
                pings: vec![
                    44, 302, 206, 177, 161, 148, 131, 152, 105, 232, 161, 219, 216, 172, 199, 163,
                    240, 103, 115, 216, 197, 127, 172, 123, 210, 197, 95, 104, 227, 231, 169, 172,
                    174, 242, 212, 233, 201, 102, 113, 154, 206, 101, 100, 169, 232, 199, 162, 183,
                    173, 90, 203, 180, 128, 241, 114, 211, 105, 140, 158, 248,
                ],
                mic: Some(mic(18, 441)),
                receiving_kbps: Some(51),
                path: Some(LinkPath {
                    candidate: IceCandidateType::Relay,
                    protocol: LinkProtocol::Udp,
                    relay: Some(IceServerTransportProtocol::Tcp),
                }),
                reconnects: 3,
                ..good
            },
        )),
        other => Err(format!(
            "`voice-sim stats <good|weak|sharing>`, not `{other}`"
        )),
    }
}

/// CallStage.css:59-62: the n-th tile's `animation-delay` is 0, 1.5, 3, 4.5 then 6 times `--duration-stagger` (`nth-child`).
pub fn tile_delay(n: usize) -> std::time::Duration {
    const STEPS: [f32; 5] = [0.0, 1.5, 3.0, 4.5, 6.0];
    dilla_desktop_ui::tokens::motion::STAGGER.mul_f32(STEPS[n.min(STEPS.len() - 1)])
}

/// What the stage's entrances ask of this frame.
#[derive(Debug, Default, PartialEq)]
pub struct StageEnter {
    /// Each tile's time since it entered and its delay, `None` once over (or with reduced motion).
    pub tiles: Vec<Option<(std::time::Duration, std::time::Duration)>>,
    /// The focused tile's time since its face entered, `None` once over.
    pub focus: Option<std::time::Duration>,
    /// Something is still entering: another frame is wanted.
    pub running: bool,
}

impl VoiceUi {
    /// The stage is drawn at `now` with `keys` as its tiles (`shown`: the call's grid is on screen, else nothing enters and
    /// what was remembered is forgotten) and `focused` the tile the focus layout shows large. A tile new to the stage enters
    /// now, delayed by its place; a redraw, or the tiles moving under other parents, never enters one again.
    pub fn enter_stage(
        &mut self,
        keys: &[TileKey],
        focused: Option<&TileKey>,
        shown: bool,
        now: std::time::Instant,
        reduced: bool,
    ) -> StageEnter {
        use dilla_desktop_ui::tokens::motion as token;
        if !shown {
            self.tile_in.clear();
            self.focus_in.clear();
            return StageEnter::default();
        }
        // Reduced motion draws every entrance over; the tiles are still taken in as long past, so that turning motion on
        // later plays nothing back.
        let seen = if reduced {
            now.checked_sub(std::time::Duration::from_secs(3600))
                .unwrap_or(now)
        } else {
            now
        };
        let tiles_running = self.tile_in.sync(
            keys.iter()
                .enumerate()
                .map(|(n, k)| (k.clone(), tile_delay(n))),
            seen,
            token::ENTER,
        );
        let focus_running = self.focus_in.sync(
            focused
                .into_iter()
                .map(|k| (k.clone(), std::time::Duration::ZERO)),
            seen,
            token::FOCUS_IN,
        );
        if reduced {
            return StageEnter {
                tiles: vec![None; keys.len()],
                ..StageEnter::default()
            };
        }
        let live = |age: std::time::Duration, delay: std::time::Duration| {
            (age < delay + token::ENTER).then_some((age, delay))
        };
        StageEnter {
            tiles: keys
                .iter()
                .map(|k| {
                    let (age, delay) = self.tile_in.of(k, now)?;
                    live(age, delay)
                })
                .collect(),
            focus: focused
                .and_then(|k| self.focus_in.of(k, now))
                .map(|(age, _)| age)
                .filter(|age| *age < token::FOCUS_IN),
            running: tiles_running || focus_running,
        }
    }
}

/// One stage tile: a person (their camera when it is on), or a person's screen share.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub user: UserId,
    pub device: DeviceId,
    pub screen: bool,
}

/// Keeps `window`'s voice hooks current: its shell calls it with every new state (and the client once it runs). Starts
/// the voice area's following of the instance and the call's media session once per client of that window; another
/// window's sync never touches them. A repaint loop runs while the window's call is live.
pub fn sync(window: WindowId, state: Arc<AppState>, client: Option<&Rc<Client>>, cx: &mut App) {
    prune(window, cx);
    let fresh_client = {
        let ui = ui_mut(window, cx);
        match (client, &ui.client) {
            (Some(c), Some(old)) => !Rc::ptr_eq(c, old),
            (Some(_), None) => true,
            _ => false,
        }
    };
    // A window is open (or one was pruned): system-wide shortcuts observe while one is (#161, the controller's I3 ruling).
    crate::native::global_keys::refresh(cx);
    if fresh_client && let Some(client) = client {
        client.voice().start();
        let sources = cx
            .try_global::<ShareSources>()
            .map_or_else(session::default_sources, |s| s.0.clone());
        let host = cx
            .try_global::<AudioHostChoice>()
            .map_or_else(dilla_media::devices::system, |h| h.0.clone());
        #[cfg(feature = "testing")]
        let started = match cx.try_global::<TestSoundSink>() {
            Some(sink) => MediaSession::start_with_sink(client, sources, host, sink.0.clone()),
            None => MediaSession::start_on(client, sources, host),
        };
        #[cfg(not(feature = "testing"))]
        let started = MediaSession::start_on(client, sources, host);
        let session = started
            .map(Rc::new)
            .map_err(|e| log::warn!("voice: no media session ({:?})", e.kind()))
            .ok();
        let player = session
            .as_ref()
            .map(|s| Rc::new(crate::screens::soundboard::player::Player::start(client, s)));
        let ui = ui_mut(window, cx);
        ui.client = Some(client.clone());
        follow_ask(window, client.voice().mic_ask(), cx);
        let ui = ui_mut(window, cx);
        // The old player stops following before its session goes.
        ui.player = None;
        ui.session = session;
        ui.player = player;
        ui.told_in_call = None;
        ui.told_roster = None;
    }
    if let Some(client) = client {
        tell_ring(window, &state, client, cx);
        let prefs = client.prefs();
        let v = dilla_client::features::voice_prefs::values::VoiceValues::read(&prefs);
        // A key synced from another device listens only if it passes D6 here, as one set here does.
        let key = v
            .ptt_chord
            .clone()
            .filter(|chord| keys::ptt_allowed(chord, cx))
            .map(|chord| (chord, v.ptt_release_ms));
        set_ptt_key(window, key, cx);
        // Mute and deafen are the device's: an earlier build's keys in this instance's prefs are adopted once (no keymap work on
        // later publishes).
        keys::adopt_from(&prefs, cx);
        // Mute and deafen keys another device of the account set (ruling R20), bound once per revision; one D6 refused
        // here is said in this window's error toast (ruling R23), by its action only.
        let refused = keys::follow_synced(
            client.serial(),
            &state.voice_prefs.synced_keys,
            v.ptt_chord,
            cx,
        );
        if let Some(key) = keys::refused_toast(&refused) {
            dilla_desktop_ui::components::toast::show_error_toast_in(Some(window), t(key), cx);
        }
    }
    if ui_mut(window, cx).state.voice.call.phase != CallPhase::Idle
        && state.voice.call.phase == CallPhase::Idle
    {
        // The call ended: push to talk lets go (review I1).
        release_ptt(window, cx);
        // A share pressed in it that the media session has not run yet never runs (not even in a rejoin of the same
        // call): the person's leave cancels it.
        if let Some(s) = session_of(window, cx) {
            s.forget_kept();
        }
        // The leave's Forget stopped the session's 1 s read, which a rejoin of the same call needs again.
        if state.voice.call.next.is_some() {
            stats::reassert(window, cx);
        }
    }
    if ui_mut(window, cx).state.voice.call.phase != CallPhase::Idle
        && state.voice.call.phase == CallPhase::Idle
    {
        // The call ended: a tile shown full screen goes, and the window with it.
        exit_tile_fullscreen(window, cx);
    }
    // The call ended (a rejoin of the same call, `next` set, is not that): the statistics close and their 1 s read stops.
    if state.voice.call.phase == CallPhase::Idle && state.voice.call.next.is_none() {
        stats::close_quiet(window, cx);
    }
    let ui = ui_mut(window, cx);
    if ui.state.voice.call.phase != CallPhase::Idle && state.voice.call.phase == CallPhase::Idle {
        ui.focused = None;
        (ui.selected, ui.strip_at) = (0, 0);
        (ui.tiles_take_focus, ui.stood_on, ui.placed) = (false, None, Follow::default());
        // Review I4: no sound choice outlives the call.
        ui.share_sound = std::mem::take(&mut ui.share_sound).ended();
    }
    let live = state.voice.call.phase != CallPhase::Idle;
    if ui.state.voice.share.screen && !state.voice.share.screen {
        // The share ended: a window's sound goes with it, and a lookup still running is dropped.
        ui.share_sound = std::mem::take(&mut ui.share_sound).ended();
        ui.share_seq += 1;
    }
    // However it ended (stopped here, by the system, a portal revoke, the call): "Your share" goes with it, and the focus
    // it held goes back to the bar's label (which reads Share again) or to what opened it.
    let refocus = (!state.voice.share.screen || state.voice.call.phase != CallPhase::In)
        .then(|| your_share::ended(ui))
        .flatten();
    #[cfg(feature = "test-hooks")]
    let state = ui.sim.over(state);
    let now = cx.background_executor().now();
    let ui = ui_mut(window, cx);
    ui.connected.observe(&state.voice.call, now);
    ui.take_state(state);
    // The loop looks again: the call may have ended, or its session changed.
    ui.wake.notify_one();
    if live && !ui.repainting {
        ui.repainting = true;
        repaint_on_video(window, cx);
    }
    let state = ui_mut(window, cx).state.clone();
    crate::screens::soundboard::follow_call(window, &state, cx);
    // A picture that may no longer be shown (the call left or paused, a device unverified) goes at once.
    layer::follow(window, cx);
    chat::follow(window, cx);
    follow_afk(window, cx);
    follow_notice(window, cx);
    if let Some(focus) = refocus {
        your_share::focus_later(window, focus, cx);
    }
    // The overlay follows the call's phase and who speaks in it.
    crate::screens::overlay::controller::OverlayController::sync(cx);
}

/// Task 12: an AFK move's notice shows once. It clears when this device joins a call and when the person comes back
/// ([`afk::NoticeLife`]), and [`afk::NOTICE_SHOWN`] after it came, on the app's executor clock (no sleep). The close
/// button clears it too ([`dismiss_afk_notice`]).
fn follow_notice(window: WindowId, cx: &mut App) {
    let ui = ui_mut(window, cx);
    let Some(client) = ui.client.clone() else {
        return;
    };
    let state = ui.state.clone();
    let active = ui.active;
    match ui.notice_life.follow(&state, active) {
        afk::NoticeStep::Keep => {}
        afk::NoticeStep::Clear => client.ring().dismiss_afk_notice(),
        afk::NoticeStep::Arm(key) => {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(afk::NOTICE_SHOWN).await;
                cx.update(|cx| {
                    let live = ui_of(window, cx).is_some_and(|ui| afk::expired(&ui.state, key));
                    if live && let Some(client) = ui_of(window, cx).and_then(|ui| ui.client.clone())
                    {
                        client.ring().dismiss_afk_notice();
                    }
                });
            })
            .detach();
        }
    }
}

/// Task 12: `window` has (or no longer has) the focus. A move that landed while it had none starts its ten seconds now.
/// Told by the window's frames ([`crate::screens::ring::effects::sync`]) and its activation observer; a repeat is free.
pub fn window_active(window: WindowId, active: bool, cx: &mut App) {
    if ui_of(window, cx).is_none_or(|ui| ui.active == active) {
        return;
    }
    ui_mut(window, cx).active = active;
    follow_notice(window, cx);
}

/// The notice's close button.
fn dismiss_afk_notice(window: &Window, cx: &mut App) {
    if let Some(client) = ui_of(wid(window), cx).and_then(|ui| ui.client.clone()) {
        client.ring().dismiss_afk_notice();
    }
}

/// Task 10 (Shell.tsx's AFK activity): `window`'s call reports once when it joins a channel that reports (asking for
/// its community's AFK snapshot first when it is not read), and while this device speaks ([`afk`]). A report is
/// fire-and-forget.
fn follow_afk(window: WindowId, cx: &mut App) {
    let ui = ui_mut(window, cx);
    let Some(client) = ui.client.clone() else {
        return;
    };
    let target = afk::target(&ui.state);
    if target.is_none()
        && let Some(community) = afk::unread_afk(&ui.state)
    {
        drop(client.ring().load_afk(community));
    }
    let now = std::time::Instant::now();
    let speaking = afk::own_speaking(&ui.state);
    let report = ui
        .afk
        .follow(target, now)
        .or_else(|| ui.afk.speech(speaking, now));
    if let Some(t) = report {
        drop(client.ring().afk_activity(t.community, t.channel));
    }
}

/// Task 10's speech tick: while this device speaks in `window`'s call, a report every [`afk::EVERY`]. It rides the
/// call's repaint loop, which runs only while the call does.
fn afk_speech(window: WindowId, cx: &mut App) {
    if ui_of(window, cx).is_none() {
        return;
    }
    let ui = ui_mut(window, cx);
    let Some(client) = ui.client.clone() else {
        return;
    };
    let speaking = afk::own_speaking(&ui.state);
    if let Some(t) = ui.afk.speech(speaking, std::time::Instant::now()) {
        drop(client.ring().afk_activity(t.community, t.channel));
    }
}

/// The audio host a call's media opens its devices on: the system's unless a test chose another.
struct AudioHostChoice(Arc<dyn dilla_media::devices::AudioHost>);

impl Global for AudioHostChoice {}

/// Test hook: the media sessions started from here on open their devices on `host` (a fake with no speaker, say).
#[cfg(feature = "test-hooks")]
pub fn use_audio_host(host: Arc<dyn dilla_media::devices::AudioHost>, cx: &mut App) {
    cx.set_global(AudioHostChoice(host));
}

/// What a repaint loop does on a tick.
enum Tick {
    /// The window or its call is gone: the loop ends.
    Stop,
    Wait,
    /// A new remote frame arrived: the window repaints.
    Repaint(u64),
}

/// A repaint loop's tick: the feed's frame counter is at `seq`, the window last repainted for `seen`, and `drawn` says
/// whether a stage or DM call box drew video since then. Only then does a new frame repaint (at most one repaint per
/// draw, so per display frame). A window showing a text channel is not repainted per frame (self-view review m1); its
/// next draw of the stage takes the newest frame.
fn video_tick(seq: u64, seen: u64, drawn: bool) -> Tick {
    if seq == seen || !drawn {
        Tick::Wait
    } else {
        Tick::Repaint(seq)
    }
}

/// The plain name of where this device's call is (Shell.tsx `whereOf`: the voice channel's or the DM's name) while it
/// is joining or in a call, `None` outside one: the top bar's voice chip.
pub fn call_room(state: &AppState) -> Option<String> {
    let call = &state.voice.call;
    if call.phase == CallPhase::Idle {
        return None;
    }
    let channel = call.channel?;
    Some(
        state
            .channel(channel)
            .map(|c| c.name.clone())
            .or_else(|| {
                state
                    .dms
                    .get(channel)
                    .map(|d| crate::screens::dms::names::dm_title(state, d))
            })
            .unwrap_or_default(),
    )
}

/// Where this device's call is (Shell.tsx `callWhere`, product walk M8): a voice channel by its name, a DM's call as
/// "the call with {name}"; `None` outside a call. The ring's busy text, the dock and the user panel say it.
pub fn call_place(state: &AppState) -> Option<String> {
    let room = call_room(state)?;
    let dm = state
        .voice
        .call
        .channel
        .is_some_and(|c| state.channel(c).is_none() && state.dms.get(c).is_some());
    Some(if dm {
        tf("call.where", &[("name", &room)])
    } else {
        room
    })
}

/// Where this device's call is once it is up (Shell.tsx `selfRoom`: the call slice's phase `in`): the user panel's
/// "in {channel}".
pub fn in_room(state: &AppState) -> Option<String> {
    (state.voice.call.phase == CallPhase::In)
        .then(|| call_place(state))
        .flatten()
}

/// The route that opens this device's call (TopBar.tsx's voice chip): its voice channel, or its DM.
pub fn call_route(state: &AppState) -> Option<crate::router::Route> {
    let call = &state.voice.call;
    if call.phase == CallPhase::Idle {
        return None;
    }
    let id = call.channel?;
    match state.channel(id) {
        Some(c) => Some(crate::router::Route::Channel {
            community: c.community_id,
            channel: Some(id),
        }),
        None => state.dms.get(id).map(|_| crate::router::Route::Dm(id)),
    }
}

/// The ring area (18) follows this device's call: rings turn busy (or not) when the call's place changes
/// (`Ring::set_in_call`), and the outgoing ring stops ringing whoever joined its call (`Ring::voice_roster`, op 50). Each
/// is told only on a change.
fn tell_ring(window: WindowId, state: &AppState, client: &Rc<Client>, cx: &mut App) {
    let place = call_place(state);
    let roster = state
        .ring
        .outgoing
        .as_ref()
        .and_then(|o| o.channel)
        .map(|channel| {
            let mut users: Vec<UserId> = state
                .voice
                .participants(channel)
                .iter()
                .map(|p| p.user_id)
                .collect();
            users.dedup();
            (channel, users)
        });
    let ui = ui_mut(window, cx);
    if ui.told_in_call.as_ref() != Some(&place) {
        ui.told_in_call = Some(place.clone());
        client.ring().set_in_call(place);
    }
    if roster.is_some() && ui.told_roster != roster {
        ui.told_roster = roster.clone();
        if let Some((channel, users)) = roster {
            client.ring().voice_roster(channel, &users);
        }
    }
}

/// `window` draws its mute and deafen from `asks` too ([`own_switches`]), and again whenever they change: the state that
/// says the same may come later, and only the state reaches the shell. [`sync`] calls it for each client.
pub fn follow_ask(window: WindowId, mut asks: tokio::sync::watch::Receiver<MicAsk>, cx: &mut App) {
    let shown = asks.clone();
    let redraw = cx.spawn(async move |cx| {
        while asks.changed().await.is_ok() {
            cx.update(|cx| {
                let handle = cx.windows().into_iter().find(|w| w.window_id() == window);
                if let Some(handle) = handle {
                    // The whole window: the buttons are in more than one cached part.
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                }
            });
        }
    });
    let ui = ui_mut(window, cx);
    ui.asks = Some(shown);
    ui.ask_redraw = Some(redraw);
}

/// This device's own switches as every mute and deafen control of `window` draws them, over `state`
/// ([`session::own_switches`], which the microphone follows too): closed from the press on, whenever the state says so. A
/// moderator's mute is drawn apart ([`own_locked`]).
pub fn own_switches(window: WindowId, state: &AppState, cx: &App) -> MicAsk {
    // Without a client nothing is asked: an ask that is all open leaves the state's own.
    let ask = ui_of(window, cx)
        .and_then(|ui| ui.asks.as_ref())
        .map_or(OPEN_ASK, |asks| *asks.borrow());
    session::own_switches(state, ask)
}

/// An ask that closes nothing.
const OPEN_ASK: MicAsk = MicAsk {
    muted: false,
    deafened: false,
    ptt_held: true,
};

fn voice(window: WindowId, cx: &App) -> Option<dilla_client::features::voice::Voice> {
    ui_of(window, cx)?.client.as_ref().map(|c| c.voice())
}

/// The name a person shows in voice: the member's display name, else the username, else the short id.
pub fn name_of(state: &AppState, channel: Option<&Channel>, user: UserId) -> String {
    // The web's `userName('')` of a stranger's stream is the empty id's first eight characters: nothing.
    if user == STRANGER_USER {
        return String::new();
    }
    channel
        .and_then(|c| state.members.get(&c.community_id))
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
        .or_else(|| (state.account.user_id == Some(user)).then(|| state.account.username.clone()))
        .unwrap_or_else(|| user.hex()[..8].to_owned())
}

pub fn is_bot(state: &AppState, channel: Option<&Channel>, user: UserId) -> bool {
    channel
        .and_then(|c| state.members.get(&c.community_id))
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .is_some_and(is_bot_member)
}

/// The one Bot rule: a member of kind 1.
fn is_bot_member(member: &dilla_client::state::members::Member) -> bool {
    member.kind == 1
}

/// Whether a user is a Bot of the community of the call this device is in (silent in the join and leave sounds). It
/// looks the member up only when asked, so a state change that moves no one costs nothing.
pub(crate) fn call_bot_check(state: &AppState) -> impl Fn(UserId) -> bool + '_ {
    let members = state
        .voice
        .call
        .community
        .and_then(|c| state.members.get(&c));
    move |user| members.is_some_and(|m| m.iter().any(|m| m.user_id == user && is_bot_member(m)))
}

/// One person of a voice channel, their devices grouped (VoiceChannelRow.tsx `groupPeople`).
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub user: UserId,
    pub name: String,
    pub bot: bool,
    pub muted: bool,
    pub deafened: bool,
    pub video: bool,
    pub screen: bool,
    pub speaking: bool,
    /// A moderator's server mute or deafen on this person in the channel's community
    /// ([`dilla_client::state::voice::moderation`] bits; 0 none), distinct from `muted` and `deafened` (their own).
    pub moderated: u8,
    /// Listed on the AFK row's away roster: no voice connection, drawn dimmed with the word "away".
    pub away: bool,
    /// The person's first device in the call, whose person menu the row opens; `None` for an away person, who has no
    /// voice connection and so no menu.
    pub device: Option<DeviceId>,
}

/// The words of a mark's glyph.
pub(crate) fn mark_label(mark: Mark) -> &'static str {
    t(match mark {
        Mark::Muted => "voice.state.muted",
        Mark::Deafened => "voice.state.deafened",
        Mark::MutedByModerator => "voiceMod.mutedMarker",
        Mark::DeafenedByModerator => "voiceMod.deafenedMarker",
    })
}

/// The marks of someone who is `muted` and `deafened` themselves, with a moderator's `moderated` bits: a moderator's mark
/// stands in place of the person's own it covers, and a deafen covers both.
pub(crate) fn marks_of(muted: bool, deafened: bool, moderated: u8) -> PersonMarks {
    use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
    let deafen_by_moderator = moderated & DEAFENED != 0;
    PersonMarks {
        muted: muted && moderated == 0,
        deafened: deafened && !deafen_by_moderator,
        mute_by_moderator: moderated & MUTED != 0 && !deafen_by_moderator,
        deafen_by_moderator,
        ..PersonMarks::default()
    }
}

/// The marks of a person of a channel's call.
pub(crate) fn marks_of_person(p: &Person) -> PersonMarks {
    PersonMarks {
        live: p.screen,
        speaking: p.speaking,
        ..marks_of(p.muted, p.deafened, p.moderated)
    }
}

/// A sidebar person row's accessible name: the name, then what its glyphs show ("Ada, muted, deafened").
pub fn person_state_label(p: &Person) -> String {
    let marks = PersonMarks {
        speaking: false,
        ..marks_of_person(p)
    };
    std::iter::once(person_label(p).as_str())
        .chain(mark_words(&marks))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The people listed away under `channel` when it is its server's AFK channel, by the AFK snapshot's channel id (a
/// renamed AFK channel is still found), in the snapshot's order; `None` for any other channel, and while the snapshot
/// is not read. Someone in a call of the same server is left out: the voice state wins over an op 55 still on its way.
pub fn away_roster(state: &AppState, channel: ChannelId) -> Option<Vec<UserId>> {
    let (community, snapshot) = state
        .ring
        .afk
        .iter()
        .find(|(_, s)| s.channel == Some(channel))?;
    let in_a_call = |user: UserId| {
        state
            .channels
            .iter()
            .filter(|c| c.community_id == *community && c.kind == 1 && c.id != channel)
            .any(|c| {
                state
                    .voice
                    .participants(c.id)
                    .iter()
                    .any(|p| p.user_id == user)
            })
    };
    Some(
        snapshot
            .away
            .iter()
            .map(|a| a.user)
            .filter(|u| !in_a_call(*u))
            .collect(),
    )
}

/// The people listed under `channel`'s row: the AFK channel's away roster (AFK is a status, not a room, so its call is
/// always empty; the viewer is listed too while away), else the people of its call in the roster's order, each user
/// once.
pub fn people(state: &AppState, channel: &Channel) -> Vec<Person> {
    if let Some(away) = away_roster(state, channel.id) {
        return away
            .into_iter()
            .map(|user| Person {
                user,
                name: name_of(state, Some(channel), user),
                bot: is_bot(state, Some(channel), user),
                muted: false,
                deafened: false,
                video: false,
                screen: false,
                speaking: false,
                moderated: 0,
                away: true,
                device: None,
            })
            .collect();
    }
    let speaking = speaking_users(state, channel.id);
    let mut out: Vec<(UserId, Vec<&VoiceParticipant>)> = Vec::new();
    for p in state.voice.participants(channel.id) {
        match out.iter_mut().find(|(u, _)| *u == p.user_id) {
            Some((_, devices)) => devices.push(p),
            None => out.push((p.user_id, vec![p])),
        }
    }
    out.into_iter()
        .map(|(user, devices)| Person {
            user,
            name: name_of(state, Some(channel), user),
            bot: is_bot(state, Some(channel), user),
            muted: devices.iter().all(|d| d.muted() || d.deafened()),
            deafened: devices.iter().all(|d| d.deafened()),
            video: devices.iter().any(|d| d.video()),
            screen: devices.iter().any(|d| d.screen()),
            speaking: speaking.contains(&user),
            moderated: dilla_client::features::voice_moderation::moderated(
                state,
                channel.community_id,
                user,
            ),
            away: false,
            // This device first on your own row (another of your devices may be listed before it): the row opens your
            // own menu, never another person's.
            device: devices
                .iter()
                .find(|d| d.own)
                .or(devices.first())
                .map(|d| d.device_id),
        })
        .collect()
}

/// The server whose AFK snapshot a voice row of `channel` asks for: its own, while not read (the AFK row lists the away
/// roster from it, and op 55 only patches a snapshot that is held) or held from before the gateway's last ready (the
/// frames sent meanwhile are lost). `Ring::load_afk` reads once at a time.
pub fn afk_to_read(state: &AppState, channel: &Channel) -> Option<CommunityId> {
    let community = channel.community_id;
    (channel.kind == 1
        && (!state.ring.afk.contains_key(&community) || state.ring.afk_stale.contains(&community)))
    .then_some(community)
}

/// The voice row's number: the AFK channel's away people, else how many people are in `channel`'s call.
pub fn count(state: &AppState, channel: ChannelId) -> usize {
    away_roster(state, channel).map_or_else(|| in_call(state, channel), |away| away.len())
}

/// How many people are in `channel`'s call.
fn in_call(state: &AppState, channel: ChannelId) -> usize {
    let mut users: Vec<UserId> = state
        .voice
        .participants(channel)
        .iter()
        .map(|p| p.user_id)
        .collect();
    // A person on two devices counts once, wherever the roster lists the second.
    users.sort_unstable();
    users.dedup();
    users.len()
}

/// The sidebar's "{n} in voice": the people in `community`'s voice calls. Away people have no voice connection and are
/// not counted (the AFK row counts them).
pub fn in_voice(state: &AppState, community: CommunityId) -> usize {
    state
        .channels
        .iter()
        .filter(|c| c.community_id == community && c.kind == 1)
        .filter(|c| away_roster(state, c.id).is_none())
        .map(|c| in_call(state, c.id))
        .sum()
}

/// A person row's name: its colour and opacity. An away person's steps back to `--fg-2` alone (VoiceChannelRow.css
/// `[data-away]`), never dimmed further: it keeps 4.5:1 on the sidebar.
pub fn person_name_style(p: &Person) -> (gpui::Hsla, f32) {
    if p.away {
        (color::FG_2, 1.0)
    } else {
        (color::FG_STRONG, 1.0)
    }
}

/// What a screen reader reads for a person row: an away person's name with the word (`afk.awayPerson`, "Ada, away"),
/// else the name.
pub fn person_label(p: &Person) -> String {
    if p.away {
        tf("afk.awayPerson", &[("name", &p.name)])
    } else {
        p.name.clone()
    }
}

/// Whether a person row's avatar is dimmed: an away person's (Jonas, 2026-12-04; the name steps back by its colour,
/// [`person_name_style`]).
pub fn person_dimmed(p: &Person) -> bool {
    p.away
}

/// Whether this device is in `channel`'s call (the voice row's green glyph).
pub fn joined(state: &AppState, channel: ChannelId) -> bool {
    state.voice.call.channel == Some(channel) && state.voice.call.phase == CallPhase::In
}

/// The clients of other instance windows whose call is live (one call per device: a join elsewhere leaves them).
pub fn other_calls(window: WindowId, cx: &App) -> Vec<Rc<Client>> {
    let own = client_of(window, cx);
    cx.try_global::<VoiceAreas>()
        .map(|a| {
            a.windows
                .iter()
                .filter(|(w, u)| **w != window && in_a_call(u))
                .filter_map(|(_, u)| u.client.clone())
                .filter(|c| own.as_ref().is_none_or(|o| !Rc::ptr_eq(o, c)))
                .collect()
        })
        .unwrap_or_default()
}

/// Leaves the call of every other instance window (one call per device, as the web has one per tab): what a join or an
/// answered ring in `window` does first.
pub fn leave_other_calls(window: WindowId, cx: &mut App) {
    for c in other_calls(window, cx) {
        drop(c.voice().leave());
    }
}

/// How long a join waits for another instance window's leave to answer (Task 28 item 1). Past it the join is dropped
/// and the window says it could not join: a leave that never answers must not hold the join forever.
pub const HANDOVER_WAIT: Duration = Duration::from_secs(10);

/// How long the handover waits for the join's own answer (review L m2). Past it the handover stops looking: the window's
/// voice area still shows whatever the client's call becomes, and a window that closes leaves it then.
pub const JOIN_WAIT: Duration = Duration::from_secs(120);

/// How often the handover looks at the pending leaves.
const HANDOVER_POLL: Duration = Duration::from_millis(50);

/// An answer of the client's voice area (a leave, a join).
pub type VoiceAnswer = tokio::sync::oneshot::Receiver<Result<(), dilla_client::ClientError>>;

/// Leaves the call of every other instance window, then joins through `voice` once each leave has answered. A join
/// started while another instance's leave is still committing races it in the call group (`E_COMMIT_INVALID`), so the
/// join waits, for [`HANDOVER_WAIT`] at most. It also waits, within the same bound, for the other windows' call media
/// to end ([`handover_after_media`]): this process routes one call's media at a time, and a join whose media starts
/// while another window's is still live fails with `E_CALL_BUSY`. This window's own call elsewhere is left first too,
/// and the join waits for its own left room to close ([`rooms_open_for_join`]). `start` starts the join of `channel`
/// (`Voice::join`, `Voice::join_dm`).
pub fn after_leaving_other_calls(
    window: WindowId,
    voice: dilla_client::features::voice::Voice,
    channel: ChannelId,
    start: impl FnOnce(&dilla_client::features::voice::Voice) -> VoiceAnswer + 'static,
    cx: &mut App,
) {
    after_leaving_other_calls_then(window, voice, channel, start, None, cx);
}

/// [`after_leaving_other_calls`] that also tells `done` how the join ended ([`handover_then`]).
fn after_leaving_other_calls_then(
    window: WindowId,
    voice: dilla_client::features::voice::Voice,
    channel: ChannelId,
    start: impl FnOnce(&dilla_client::features::voice::Voice) -> VoiceAnswer + 'static,
    done: Option<JoinDone>,
    cx: &mut App,
) {
    let leaves: Vec<_> = other_calls(window, cx)
        .into_iter()
        .map(|c| c.voice().leave())
        .collect();
    // This window's own call elsewhere is left here, not inside the join: the handover then waits for its room to
    // close before the join's first read (call fix round B1). Its leave is outside the handover's bound (review I2):
    // it may take a cancelled join's teardown and catch-ups, which the join inside `Voice::join` never bounded either.
    let own = client_of(window, cx).map(|c| c.state().borrow().clone());
    let own_leave = own
        .is_some_and(|s| own_call_before_join(&s, channel) == OwnFirst::Leave)
        .then(|| voice.leave_to(channel));
    let rooms = rooms_open_for_join(window, channel, cx);
    let undo = voice.clone();
    // A join that never starts or fails (cancelled by a newer one, timed out, a closed window) ends the move its own leave
    // began: the leave sounds ([`Voice::leave_to`]).
    let settle = voice.clone();
    let done: Option<JoinDone> = Some(Box::new(move |result, cx| {
        if result.is_err() {
            settle.settle_move();
        }
        if let Some(done) = done {
            done(result, cx);
        }
    }));
    handover_then(
        window,
        (own_leave, leaves),
        Box::new(rooms),
        move || start(&voice),
        move || drop(undo.leave()),
        done,
        cx,
    );
}

/// What a join of `channel` does first about its own client's call (`state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnFirst {
    /// No call: the join waits only for the last call's room to close.
    Wait,
    /// A call (or a join, or a rejoin waiting) elsewhere: it is left first, and its room's close waited for.
    Leave,
    /// Already in (or on the way into) `channel`'s call: the join is a no-op, and nothing is left or waited for.
    Nothing,
}

/// [`OwnFirst`] for a join of `channel` by a client in `state`.
pub fn own_call_before_join(state: &AppState, channel: ChannelId) -> OwnFirst {
    if !state.voice.in_call() {
        OwnFirst::Wait
    } else if state.voice.call.channel == Some(channel) {
        OwnFirst::Nothing
    } else {
        OwnFirst::Leave
    }
}

/// What a join of `channel` in `window` waits for before its first read, within [`HANDOVER_WAIT`]: the other windows'
/// call media ending ([`MediaSession::media_live`]), and this window's own left call's room closing
/// ([`MediaSession::room_open`], itself bounded by [`session::ROOM_CLOSE_WAIT`]). A join of the call this window is
/// already in waits for nothing of its own (it is a no-op). The sessions are held weakly: the handover outlives the
/// wait, and a window that closes meanwhile must still drop its session (its own drop ends the media).
pub fn rooms_open_for_join(
    window: WindowId,
    channel: ChannelId,
    cx: &App,
) -> impl Fn() -> bool + use<> {
    let others: Vec<_> = other_sessions(window, cx)
        .iter()
        .map(Rc::downgrade)
        .collect();
    let same = client_of(window, cx)
        .is_some_and(|c| own_call_before_join(&c.state().borrow(), channel) == OwnFirst::Nothing);
    let own = session_of(window, cx)
        .filter(|_| !same)
        .map(|s| Rc::downgrade(&s));
    #[cfg(feature = "test-hooks")]
    let test_room = ui_of(window, cx)
        .and_then(|u| u.test_room_open.clone())
        .filter(|_| !same);
    move || {
        #[cfg(feature = "test-hooks")]
        if test_room.as_ref().is_some_and(|r| r.get()) {
            return true;
        }
        others
            .iter()
            .any(|s| s.upgrade().is_some_and(|s| s.media_live()))
            || own
                .as_ref()
                .and_then(std::rc::Weak::upgrade)
                .is_some_and(|s| s.room_open())
    }
}

/// Test hook: `window`'s own left room reads as open while `open` holds (the window has no media session).
#[cfg(feature = "test-hooks")]
pub fn put_test_room_open(window: WindowId, open: Rc<std::cell::Cell<bool>>, cx: &mut App) {
    ui_mut(window, cx).test_room_open = Some(open);
}

/// Test hook: while `hold` is set, `window`'s media session waits before it takes up a call's media link (the client
/// reports the call `In` meanwhile), as a busy session does.
#[cfg(feature = "test-hooks")]
pub fn hold_media_pickup(window: WindowId, hold: bool, cx: &mut App) {
    if let Some(s) = session_of(window, cx) {
        s.hold_pickup(hold);
    }
}

/// The media sessions of the other instance windows (not `window`'s, nor one of its client's): the process's media
/// router takes one call at a time, so a join in `window` waits until none of them has live media.
fn other_sessions(window: WindowId, cx: &App) -> Vec<Rc<MediaSession>> {
    let own = client_of(window, cx);
    cx.try_global::<VoiceAreas>()
        .map(|a| {
            a.windows
                .iter()
                .filter(|(w, u)| {
                    **w != window
                        && !matches!((&own, &u.client), (Some(o), Some(c)) if Rc::ptr_eq(o, c))
                })
                .filter_map(|(_, u)| u.session.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The handover of [`after_leaving_other_calls`]: waits for `leaves` (each answers on its client's runtime; the wait
/// polls them on the UI's executor, never blocking it) for [`HANDOVER_WAIT`] at most, then runs `start`. A leave that
/// does not answer in time shows `voice.failed` in `window`; a join that answers with an error shows its
/// [`join_failure_key`] notice (none for a cancelled start or a trust refusal).
///
/// Task 28 item 2: the join belongs to `window`'s voice area. A window that closed while the leaves were pending starts
/// no join; a join that lands after its window closed is left again (`undo`), else the client would stay in a call no
/// voice area shows, its microphone closed.
pub fn handover(
    window: WindowId,
    leaves: Vec<VoiceAnswer>,
    start: impl FnOnce() -> VoiceAnswer + 'static,
    undo: impl FnOnce() + 'static,
    cx: &mut App,
) {
    handover_then(
        window,
        (None, leaves),
        Box::new(|| false),
        start,
        undo,
        None,
        cx,
    );
}

/// [`handover`] that also waits, within the same [`HANDOVER_WAIT`], until `media_live` answers false: the left calls'
/// media has ended (their windows' [`MediaSession::media_live`]). A leave answers once the instance acknowledged it,
/// but the left call's media ends on its own session's runtime; the process's media router takes one call at a time,
/// so a join whose media started before that would fail (`E_CALL_BUSY`, the `voice.failed` notice).
pub fn handover_after_media(
    window: WindowId,
    leaves: Vec<VoiceAnswer>,
    media_live: impl Fn() -> bool + 'static,
    start: impl FnOnce() -> VoiceAnswer + 'static,
    undo: impl FnOnce() + 'static,
    cx: &mut App,
) {
    handover_then(
        window,
        (None, leaves),
        Box::new(media_live),
        start,
        undo,
        None,
        cx,
    );
}

/// [`handover_after_media`] after this window's own leave (`own_leave`, a channel switch's): the join waits for it
/// outside [`HANDOVER_WAIT`] (for [`JOIN_WAIT`] at most; past it the join starts and `Voice::join` orders itself after
/// the leave still in flight). The bound starts once it answered.
pub fn handover_after_own_leave(
    window: WindowId,
    own_leave: VoiceAnswer,
    leaves: Vec<VoiceAnswer>,
    media_live: impl Fn() -> bool + 'static,
    start: impl FnOnce() -> VoiceAnswer + 'static,
    undo: impl FnOnce() + 'static,
    cx: &mut App,
) {
    handover_then(
        window,
        (Some(own_leave), leaves),
        Box::new(media_live),
        start,
        undo,
        None,
        cx,
    );
}

/// What a join's caller does with its end ([`join_then`]).
pub type JoinDone = Box<dyn FnOnce(Result<(), dilla_client::ClientError>, &mut App)>;

/// [`handover`] that tells `done`, once, how the join ended: its own answer (`Ok`, or the error its notice came from), a
/// leave that never answered (`voice.failed`), or the join given up for a newer one, a leave or a closed window
/// (`E_CANCELLED`, which says nothing, as a cancelled join does). A join whose answer never comes within [`JOIN_WAIT`] answers nothing:
/// the caller's own wait ends it. The leaves are this window's own (waited for outside [`HANDOVER_WAIT`], see
/// [`handover_after_own_leave`]) and the other windows'.
fn handover_then(
    window: WindowId,
    (mut own_leave, mut leaves): (Option<VoiceAnswer>, Vec<VoiceAnswer>),
    media_live: Box<dyn Fn() -> bool>,
    start: impl FnOnce() -> VoiceAnswer + 'static,
    undo: impl FnOnce() + 'static,
    done: Option<JoinDone>,
    cx: &mut App,
) {
    let done = std::rc::Rc::new(std::cell::RefCell::new(done));
    let tell = move |result: Result<(), dilla_client::ClientError>, cx: &mut App| {
        if let Some(done) = done.borrow_mut().take() {
            done(result, cx);
        }
    };
    let cancelled = || Err(dilla_client::ClientError::Sync("E_CANCELLED".into()));
    let ticket = {
        let areas = cx.default_global::<VoiceAreas>();
        areas.handover = (areas.handover.0 + 1, Some(window));
        areas.handover.0
    };
    let newest =
        move |cx: &App| cx.try_global::<VoiceAreas>().map(|a| a.handover.0) == Some(ticket);
    // Weak: the task lives up to minutes, and a strong handle would block Forget's `Rc::try_unwrap` and the sign-out wipe.
    let refresher = weak_handle(client_of(window, cx));
    cx.spawn(async move |cx| {
        let mut waited = Duration::ZERO;
        let mut own_waited = Duration::ZERO;
        loop {
            // The own leave: waited for outside the bound below, until it answered (or is dropped).
            if own_leave.as_mut().is_some_and(|l| {
                !matches!(
                    l.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                )
            }) {
                own_leave = None;
            }
            if own_leave.is_some() && own_waited >= JOIN_WAIT {
                log::warn!(
                    "voice: this window's own leave did not answer; the join goes on after it"
                );
                own_leave = None;
            }
            leaves.retain_mut(|l| {
                matches!(
                    l.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                )
            });
            // The left calls' media must have ended too, not only their leaves answered: the media router is the
            // process's, and the old call's media ends on its own session's runtime, after its link went.
            if own_leave.is_none() && leaves.is_empty() && !media_live() {
                break;
            }
            if !cx.update(|cx| newest(cx)) {
                return cx.update(|cx| tell(cancelled(), cx));
            }
            if own_leave.is_none() && waited >= HANDOVER_WAIT {
                if leaves.is_empty() {
                    log::warn!(
                        "voice: a left call's media or room did not end; the join is dropped"
                    );
                } else {
                    log::warn!("voice: a left call did not answer its leave; the join is dropped");
                }
                return cx.update(|cx| {
                    join_failed(window, cx);
                    tell(
                        Err(dilla_client::ClientError::Network(
                            "another call did not leave".into(),
                        )),
                        cx,
                    );
                });
            }
            cx.background_executor().timer(HANDOVER_POLL).await;
            if own_leave.is_some() {
                own_waited += HANDOVER_POLL;
            } else {
                waited += HANDOVER_POLL;
            }
        }
        // A newer join started meanwhile (in this window or another): it is the device's one call (review L m1). Or this
        // one was left before it began.
        if !cx.update(|cx| area_open(window, cx) && newest(cx)) {
            return cx.update(|cx| tell(cancelled(), cx));
        }
        // The join answers on the client's runtime; it is polled on the same timer, for [`JOIN_WAIT`] at most. (The
        // platform dispatcher would wake an await on the answer from another thread, but the tests' scheduler runs only
        // what its own clock and turns wake, so the poll keeps both alike.)
        let mut join = start();
        let mut joining = Duration::ZERO;
        // `None`: joined; else the notice to show (shell-model.ts `joinFailureKey`), if any; and the answer for `done`.
        let (failure, answer): (Option<Option<&'static str>>, _) = loop {
            match join.try_recv() {
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    if joining >= JOIN_WAIT {
                        log::warn!("voice: a join did not answer; its window stops waiting for it");
                        return;
                    }
                    cx.background_executor().timer(HANDOVER_POLL).await;
                    joining += HANDOVER_POLL;
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    log::warn!("voice: the join's answer was dropped (its client task ended)");
                    break (
                        Some(Some("voice.failed")),
                        Err(dilla_client::ClientError::Stopped),
                    );
                }
                Ok(Ok(())) => break (None, Ok(())),
                Ok(Err(e)) => {
                    let key = join_failure_key(&e);
                    log::warn!(
                        "voice: the join failed: {} -> notice {}",
                        join_error_line(&e),
                        key.unwrap_or("none")
                    );
                    break (Some(key), Err(e));
                }
            }
        };
        // A gone channel leaves the list: the structure is read again, even when the window closed meanwhile (one per
        // failed join, `voice.gone` only).
        if let (Err(e), Some(client)) =
            (&answer, refresher.as_ref().and_then(std::rc::Weak::upgrade))
            && join_failure_refreshes(e)
        {
            client.refresh();
        }
        cx.update(|cx| {
            if !area_open(window, cx) {
                undo();
                // The window went, and the call it just joined is left again: nothing joined.
                tell(cancelled(), cx);
            } else {
                if let Some(Some(key)) = failure {
                    join_notice(window, key, cx);
                }
                tell(answer, cx);
            }
        });
    })
    .detach();
}

/// A non-owning handle to `strong`, for a task that outlives the moment and must not keep the value alive.
fn weak_handle<T>(strong: Option<Rc<T>>) -> Option<std::rc::Weak<T>> {
    strong.as_ref().map(Rc::downgrade)
}

/// Whether `window` is open and its voice area is live (`window_closed` has not let it go).
fn area_open(window: WindowId, cx: &App) -> bool {
    ui_of(window, cx).is_some() && cx.windows().iter().any(|w| w.window_id() == window)
}

/// How long quitting waits, for the live calls' leaves (Task 28 item 3) and the stores (`windows::keep_drafts`) together.
pub const QUIT_WAIT: Duration = Duration::from_secs(3);

/// The app quits: the leaves that have not answered yet, and until when it waits.
struct Quitting {
    leaves: Vec<VoiceAnswer>,
    by: std::time::Instant,
}

impl Global for Quitting {}

/// The app quits: every live call is left at once, so its microphone and camera stop before anything is waited for.
/// Answers until when the app may wait, [`QUIT_WAIT`] from the first call of this on.
pub fn begin_quit(cx: &mut App) -> std::time::Instant {
    let mut clients: Vec<Rc<Client>> = Vec::new();
    if let Some(areas) = cx.try_global::<VoiceAreas>() {
        for c in areas
            .windows
            .values()
            .filter(|u| in_a_call(u))
            .filter_map(|u| u.client.clone())
        {
            if !clients.iter().any(|k| Rc::ptr_eq(k, &c)) {
                clients.push(c);
            }
        }
    }
    let leaves: Vec<_> = clients.iter().map(|c| leave_call(c, cx)).collect();
    if !cx.has_global::<Quitting>() {
        let by = std::time::Instant::now() + QUIT_WAIT;
        cx.set_global(Quitting { leaves, by });
        return by;
    }
    let quitting = cx.global_mut::<Quitting>();
    quitting.leaves.extend(leaves);
    quitting.by
}

/// Task 28 item 3: quitting leaves every live call (its voice Remove reaches the instance, as a closed window's does),
/// waiting for the leaves until [`begin_quit`]'s end. The leaves answer on their clients' runtimes, so the UI thread may
/// block on them here. Answers whether every leave answered Ok in time.
pub fn on_quit(cx: &mut App) -> bool {
    let by = begin_quit(cx);
    let leaves = std::mem::take(&mut cx.global_mut::<Quitting>().leaves);
    let answered = wait_answers(
        leaves,
        by.saturating_duration_since(std::time::Instant::now()),
    );
    if !answered {
        log::warn!("voice: a call's leave failed or did not answer before the app quit");
    }
    answered
}

/// Waits for every answer in `answers` (an answer, or its sender gone) for `within` at most, blocking the calling
/// thread. Answers whether all answered `Ok` in time (review L I3: a leave answers `Ok` only once the instance
/// acknowledged its voice Remove; an error, or a sender gone, is no success).
pub fn wait_answers(mut answers: Vec<VoiceAnswer>, within: Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    let mut all_ok = true;
    loop {
        answers.retain_mut(|a| match a.try_recv() {
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => true,
            Ok(Ok(())) => false,
            Ok(Err(_)) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                all_ok = false;
                false
            }
        });
        if answers.is_empty() {
            return all_ok;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The notice for a join that answered `e` (shell-model.ts `joinFailureKey`), `None` when nothing is said.
pub fn join_failure_key(e: &dilla_client::ClientError) -> Option<&'static str> {
    let dilla_client::ClientError::Sync(code) = e else {
        return Some("voice.failed");
    };
    match code.as_str() {
        "E_CALL_FULL" => Some("voice.full"),
        "E_CALL_SHARERS_FULL" => Some("voice.sharersFull"),
        "E_CALL_IN_OTHER_TAB" => Some("voice.otherTab"),
        // The channel is deleted, archived or no longer visible: a retry cannot help.
        "E_HTTP_404" | "E_NOT_FOUND" => Some("voice.gone"),
        // A start the person cancelled (a leave, or another join, while joining: the client's `E_CANCELLED`, the web's
        // `E_ABORTED`) says nothing.
        "E_CANCELLED" | "E_ABORTED" => None,
        // A trust refusal sets the call's blocked notice, which says why (flow 06).
        "E_UMK_CHANGED" | "E_CREDENTIAL" | "E_DEVICE_UNLISTED" | "E_DEVICE_REVOKED"
        | "E_TIER_MISMATCH" | "E_BINDING" => None,
        _ => Some("voice.failed"),
    }
}

/// Whether a join that answered `e` leaves the channel list stale: the channel is gone (`voice.gone`), so the structure is
/// read again and the row goes. Never for a cancel or a full call.
pub fn join_failure_refreshes(e: &dilla_client::ClientError) -> bool {
    join_failure_key(e) == Some("voice.gone")
}

/// A join's error for the log: its code and, for a refusal, its `E_*` code (the HTTP status was logged where it was
/// known, dilla-client calls/join.rs). Never the error's text.
pub fn join_error_line(e: &dilla_client::ClientError) -> String {
    match e {
        dilla_client::ClientError::Sync(_) => format!("refused {}", e.code()),
        _ => e.code().to_owned(),
    }
}

/// A join that did not happen: `window` says so (VoiceView.tsx's `voice.failed`).
fn join_failed(window: WindowId, cx: &mut App) {
    join_notice(window, "voice.failed", cx);
}

/// Shows the join notice `key` in `window`.
fn join_notice(window: WindowId, key: &'static str, cx: &mut App) {
    dilla_desktop_ui::components::toast::show_error_toast_in(Some(window), t(key), cx);
}

/// Joins `channel`'s call through `window`'s own client (the voice row's join, the stage's join), once a call another
/// instance window is in has been left.
pub fn join(channel: ChannelId, window: WindowId, cx: &mut App) {
    let Some(v) = voice(window, cx) else { return };
    after_leaving_other_calls(window, v, channel, move |v| v.join(channel), cx);
}

/// [`join`] that tells `done` how it ended (`/join`, builtin.ts `waitForVoiceJoin`): `Ok` once the call is joined, the
/// refusal otherwise ([`join_failure_key`] names its notice), `E_CANCELLED` when a newer join or a closed window took it.
/// A window with no voice area answers `E_CANCELLED` at once. Its notice shows as the plain join's does.
pub fn join_then(channel: ChannelId, window: WindowId, done: JoinDone, cx: &mut App) {
    let Some(v) = voice(window, cx) else {
        return done(
            Err(dilla_client::ClientError::Sync("E_CANCELLED".into())),
            cx,
        );
    };
    after_leaving_other_calls_then(window, v, channel, move |v| v.join(channel), Some(done), cx);
}

/// Leaves `window`'s call; the focus goes back to the call's voice row (leave-reload.spec.ts).
pub fn leave(window: WindowId, cx: &mut App) {
    if let Some(c) = client_of(window, cx) {
        drop(leave_call(&c, cx));
    }
}

/// Leaves `client`'s call because the person is done with it (Leave, a sign-out), not to move on: a join of its that
/// still waits for the call before it ([`handover`]) never starts, so no microphone opens afterwards.
pub fn leave_call(client: &Rc<Client>, cx: &mut App) -> VoiceAnswer {
    let waiting = cx
        .try_global::<VoiceAreas>()
        .and_then(|a| client_of(a.handover.1?, cx));
    if waiting.is_some_and(|c| Rc::ptr_eq(&c, client)) {
        cx.global_mut::<VoiceAreas>().handover.0 += 1;
    }
    client.voice().leave()
}

/// Mutes or unmutes this device's call (the window it is in, else the active one): the app-wide key.
pub fn toggle_mute(cx: &mut App) {
    if let Some(w) = call_window(cx) {
        toggle_mute_in(w, cx);
    }
}

/// Mutes or unmutes `window`'s call. While a moderator muted this user the microphone stays as it is (the client
/// answers `E_MODERATOR_MUTED`) and the press says why ([`say_locked`]).
pub fn toggle_mute_in(window: WindowId, cx: &mut App) {
    let locked = own_locked(window, cx).0;
    let v = voice(window, cx);
    if mic_press(locked, || v.map_or(Ok(()), |v| v.toggle_mute())) {
        say_locked(window, false, cx);
    }
}

/// A press on the microphone: `toggle` runs unless a moderator's mute holds this user (`locked`); `true` when the press was
/// refused, by that lock or by the client's `E_MODERATOR_MUTED` answer (the lock arrived between the state and the
/// toggle), and so is to be said.
pub fn mic_press(
    locked: bool,
    toggle: impl FnOnce() -> Result<(), dilla_client::ClientError>,
) -> bool {
    if locked {
        return true;
    }
    matches!(toggle(), Err(dilla_client::ClientError::Sync(code))
        if code == dilla_client::features::voice_moderation::E_MODERATOR_MUTED)
}

/// A press on the speaker: `toggle` runs unless a moderator's deafen holds this user; `true` when it was refused.
pub fn speaker_press(locked: bool, toggle: impl FnOnce()) -> bool {
    if !locked {
        toggle();
    }
    locked
}

/// Whether `state`'s own user is locked on the microphone (`speaker` false) or the speaker, and if so says why in `window`
/// (the shell's buttons use it): `true` when the press is to change nothing.
pub fn say_if_locked(state: &AppState, speaker: bool, window: WindowId, cx: &mut App) -> bool {
    let (mic, deaf) = dilla_client::features::voice_moderation::own_locked(state);
    let locked = if speaker { deaf } else { mic };
    if locked {
        say_locked(window, speaker, cx);
    }
    locked
}

/// The words of the call bar's microphone button: a moderator's mute names itself in place of the verb.
pub fn mic_word(muted: bool, moderator_muted: bool) -> &'static str {
    if moderator_muted {
        "voiceMod.mutedMarker"
    } else if muted {
        "callStage.bar.unmute"
    } else {
        "callStage.bar.mute"
    }
}

/// The words of the call bar's speaker button, as [`mic_word`].
pub fn speaker_word(deafened: bool, moderator_deafened: bool) -> &'static str {
    if moderator_deafened {
        "voiceMod.deafenedMarker"
    } else if deafened {
        "callStage.bar.undeafen"
    } else {
        "callStage.bar.deafen"
    }
}

/// Says why a locked control did nothing: a toast of `voiceMod.mutedMarker` (the microphone) or `voiceMod.deafenedMarker`
/// (the speaker).
pub fn say_locked(window: WindowId, speaker: bool, cx: &mut App) {
    dilla_desktop_ui::components::toast::show_error_toast_in(
        Some(window),
        t(if speaker {
            "voiceMod.deafenedMarker"
        } else {
            "voiceMod.mutedMarker"
        })
        .to_owned(),
        cx,
    );
}

/// Whether a moderator's server mute (`.0`) or deafen (`.1`) holds this user in `window`'s call: the call's microphone
/// and speaker buttons are then locked and say so.
pub fn own_locked(window: WindowId, cx: &App) -> (bool, bool) {
    ui_of(window, cx).map_or((false, false), |ui| {
        dilla_client::features::voice_moderation::own_locked(&ui.state)
    })
}

/// Deafens or undeafens this device's call (the window it is in, else the active one): the app-wide key.
pub fn toggle_deafen(cx: &mut App) {
    if let Some(w) = call_window(cx) {
        toggle_deafen_in(w, cx);
    }
}

/// Deafens or undeafens `window`'s call.
pub fn toggle_deafen_in(window: WindowId, cx: &mut App) {
    // A server deafen holds the speaker closed: the press changes nothing and says why.
    let locked = own_locked(window, cx).1;
    let v = voice(window, cx);
    if speaker_press(locked, || {
        if let Some(v) = v {
            v.toggle_deafen();
        }
    }) {
        say_locked(window, true, cx);
    }
}

/// The camera or Share button of `window`'s call: stops a running share, or starts one. A start needs a press on the
/// focused window (beta.5: "screen capture without a real user gesture is refused without opening a picker"); a screen
/// share opens the share dialog (its grid on X11, Windows, macOS and KDE Plasma; elsewhere on Wayland its system-picks
/// form, before the system portal's own dialog), and the chosen source is shared ([`share_source`], [`share_portal`]).
pub fn toggle_share(kind: ShareKind, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else { return };
    let on = match kind {
        // A camera still on its way up is stopped by a second press, never opened again.
        ShareKind::Camera => {
            session::camera_press_starts(&ui.state.voice.share, ui.state.voice.camera_start)
        }
        ShareKind::Screen => !ui.state.voice.share.screen,
    };
    let (options, session) = (ui.share_options, ui.session.clone());
    // Without the window's media session (it could not start, and does not come later) nothing can be shared: no dialog
    // opens whose choice would start nothing.
    let Some(session) = session else { return };
    // The call the press is for: the session runs a start in that call only (once it has taken the call up). A stop
    // applies to whatever share runs, call or no call.
    let call = ui.state.voice.call.call_id;
    if !on {
        session.share(kind, false, options, call);
        return;
    }
    // A start needs the press on the focused window, in a live call of this window.
    if !window.is_window_active() || ui.state.voice.call.phase != CallPhase::In || call.is_none() {
        return;
    }
    if kind == ShareKind::Screen {
        // Share flow (2026-12-16): one dialog for both share buttons. Where the system's own dialog chooses (Dilla never
        // learns the window), it opens as the system-picks form: the sound and quality first, then Continue.
        crate::screens::share_picker::open(options, window, cx);
        return;
    }
    session.share(kind, true, options, call);
}

/// The call bar's Share: before a share it opens the share dialog, as the voice panel's share button does; while sharing
/// (its label reads "Stop sharing" under the pointer and with focus) one press stops the share, with a toast.
pub fn press_bar_share(window: &mut Window, cx: &mut App) {
    if sharing_screen(wid(window), cx) {
        stop_share(window, cx);
    } else if ui_of(wid(window), cx).is_some() {
        toggle_share(ShareKind::Screen, window, cx);
    }
}

/// The voice panel's share button: before a share it opens the share dialog; while sharing it opens "Your share" above
/// the panel (an icon alone cannot say "stop"), and never stops the share.
pub fn press_dock_share(window: &mut Window, cx: &mut App) {
    if sharing_screen(wid(window), cx) {
        toggle_your_share(YourShareAt::Panel, window, cx);
    } else {
        toggle_share(ShareKind::Screen, window, cx);
    }
}

/// The voice panel's share button's focus and where its bounds go as it is drawn, made on the first draw.
fn dock_share(
    w: WindowId,
    cx: &mut App,
) -> (
    FocusHandle,
    Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
) {
    let made = ui_of(w, cx).and_then(|u| u.dock_share_focus.clone());
    let focus = match made {
        Some(f) => f,
        None => {
            let f = cx.focus_handle().tab_stop(true);
            ui_mut(w, cx).dock_share_focus = Some(f.clone());
            f
        }
    };
    (focus, ui_mut(w, cx).dock_share_bounds.clone())
}

/// Whether `window` shares its screen now.
pub fn sharing_screen(window: WindowId, cx: &App) -> bool {
    ui_of(window, cx).is_some_and(|ui| ui.state.voice.share.screen)
}

/// The quality chosen in the share dialog: `window` remembers it for its next share (in memory, as before).
pub fn remember_share_options(window: WindowId, options: ShareOptions, cx: &mut App) {
    if ui_of(window, cx).is_some() {
        ui_mut(window, cx).share_options = options;
    }
}

/// The instance's share cap of `window`'s call (`CallStarted::max_share_bitrate_bps`): an estimate stays under it.
pub fn share_cap(window: WindowId, cx: &App) -> Option<u64> {
    ui_of(window, cx).and_then(share_cap_of)
}

fn share_cap_of(ui: &VoiceUi) -> Option<u64> {
    ui.client.as_ref().and_then(|c| {
        c.voice()
            .media()
            .borrow()
            .as_ref()
            .and_then(|l| l.max_share_bitrate_bps)
    })
}

/// The system-picks form's Continue: `window`'s call starts a screen share at `options` whose source the system's own
/// dialog chooses, with the sound `chosen` (an application, All apps, or `None`: No sound) from the start. Nothing is
/// looked up: Dilla never learns the window.
pub fn share_portal(
    window: WindowId,
    options: ShareOptions,
    chosen: Option<dilla_media::app_audio::AppSource>,
    cx: &mut App,
) {
    let Some(ui) = ui_of(window, cx) else { return };
    // The call the dialog was opened for may have ended meanwhile: nothing starts outside a live call.
    if ui.state.voice.call.phase != CallPhase::In {
        return;
    }
    let Some(call) = ui.state.voice.call.call_id else {
        return;
    };
    // No media session: nothing starts, and nothing of a share is recorded.
    let Some(session) = ui.session.clone() else {
        return;
    };
    // The system's dialog chooses: the shared window's own sound can never be looked up here.
    sound_code(dilla_media::app_audio::NoWindowSound::Portal.code());
    let sound = if crate::screens::share_picker::apps::available(cx) {
        ShareSound::Person(chosen)
    } else {
        ShareSound::Unset
    };
    if sound == ShareSound::Person(None) {
        sound_code("no_sound_chosen");
    }
    let ui = ui_mut(window, cx);
    ui.share_seq += 1;
    ui.share_options = options;
    ui.share_sound = sound;
    // Dilla never learns what the system's dialog shares: it is "your screen".
    ui.share_name = None;
    ui.share_window = None;
    session.feed().set_own_setting(options);
    session.share_screen(None, options, ui.share_seq, ui.share_sound.clone(), call);
}

/// The application sound of `window`'s running screen share (parity plan Package 3): the application the person chose
/// from `dilla_media::app_audio::sources()` (`None` stops the sound). A start needs a press on the focused window in a
/// live call that shares its screen; only that window's media session hears of it. The control that offers it waits for
/// Jonas's call on its design (beta.5's Signal UI had dropped the sound-source pick, "Fix round 1").
pub fn share_app_audio(
    source: Option<dilla_media::app_audio::AppSource>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(ui) = ui_of(wid(window), cx) else {
        return;
    };
    let live = ui.state.voice.call.phase == CallPhase::In && ui.state.voice.share.screen;
    if source.is_some() && (!window.is_window_active() || !live) {
        return;
    }
    if let Some(s) = &ui.session {
        s.app_audio(source, ui.state.voice.call.call_id);
    }
}

/// The sound section's choice for `window` (the chooser's application, or `None` when the switch goes off): for the
/// running share only (it is dropped when that share or the call ends), and sent to it.
pub fn set_share_app(
    window: WindowId,
    source: Option<dilla_media::app_audio::AppSource>,
    cx: &mut App,
) {
    let Some(ui) = ui_of(window, cx) else { return };
    let (session, live, call) = (
        ui.session.clone(),
        ui.state.voice.call.phase == CallPhase::In,
        ui.state.voice.call.call_id,
    );
    ui_mut(window, cx).share_sound = ShareSound::Person(source.clone());
    if live && let Some(s) = session {
        s.app_audio(source, call);
    }
}

/// The share dialog's choice: `window`'s call shares `source` at `options` (only that window's media session), and
/// remembers `options` for the next share. `chosen`: `Some` is a sound the person chose before the start (an
/// application, All apps, or `None`: No sound), which the share carries from its start and nothing replaces; `None` (a
/// window's default pill) lets the window bring its own application's sound, looked up now and again while it is
/// silent. A screen with `None` carries none.
pub fn share_source(
    window: WindowId,
    source: dilla_media::sources::desktop::DesktopSource,
    options: ShareOptions,
    chosen: Option<Option<dilla_media::app_audio::AppSource>>,
    cx: &mut App,
) {
    let Some(ui) = ui_of(window, cx) else { return };
    // The call the picker was opened for may have ended meanwhile: nothing starts outside a live call.
    if ui.state.voice.call.phase != CallPhase::In {
        return;
    }
    let Some(call) = ui.state.voice.call.call_id else {
        return;
    };
    // No media session: nothing starts, and nothing of a share is recorded.
    let Some(session) = ui.session.clone() else {
        return;
    };
    let is_window = source.kind == dilla_media::sources::desktop::SourceKind::Window;
    let ui = ui_mut(window, cx);
    ui.share_seq += 1;
    ui.share_options = options;
    session.feed().set_own_setting(options);
    ui.share_name = Some(source.title.clone().into());
    ui.share_window = is_window.then(|| source.clone());
    let seq = ui.share_seq;
    ui.share_sound = match chosen {
        Some(chosen) => ShareSound::Person(chosen),
        None => std::mem::take(&mut ui.share_sound).on_share(),
    };
    if ui.share_sound == ShareSound::Person(None) {
        sound_code("no_sound_chosen");
    }
    let ui_sound = ui.share_sound.clone();
    let look_up = (is_window && ui.share_sound == ShareSound::Unset)
        .then(|| crate::screens::share_picker::apps::window_sound(cx))
        .flatten();
    // The start carries its sound (the sound section's choice, or none until the window's is found): the session gives
    // the new share exactly that once it is up, and the running share keeps its own until then.
    session.share_screen(Some(source.clone()), options, seq, ui_sound, call);
    // A shared window brings its application's sound (D21): found off the UI thread, applied only to this share. #37: an
    // application that starts playing later is found too (Jonas 2026-12-16: a game that plays only once it has loaded):
    // while nothing is found and nothing chosen, the lookup runs again every `SOUND_RETRY` for `SOUND_RETRY_FOR`, then
    // every `SOUND_RETRY_LATE` for as long as the share runs, and stops with this share, a choice or the call.
    let Some(find) = look_up else { return };
    look_up_window_sound(window, seq, source, find, false, cx);
}

/// Looks up the application the shared window `source` of share `seq` plays, off the UI thread, while nothing is found or
/// chosen (see [`share_source`]); found, it becomes the share's sound. `again`: "Your share" asked for the window's own
/// sound after it was switched off, so the session hears it as the person's choice.
fn look_up_window_sound(
    window: WindowId,
    seq: u64,
    source: dilla_media::sources::desktop::DesktopSource,
    find: crate::screens::share_picker::apps::WindowSound,
    again: bool,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let tries = SOUND_RETRY_FOR.as_millis() / SOUND_RETRY.as_millis();
        for attempt in 0u128.. {
            if attempt > 0 {
                let wait = if attempt <= tries {
                    SOUND_RETRY
                } else {
                    SOUND_RETRY_LATE
                };
                cx.background_executor().timer(wait).await;
            }
            // Still this share, in the call, with nothing found or chosen: else no lookup runs. Past the fast tries the
            // share must be live: a start that failed (or never came up) never bumps `share_seq`, and must not be looked
            // up for ever.
            let wanted = cx.update(|cx| {
                ui_of(window, cx).is_some_and(|ui| {
                    looking(ui, seq) && (attempt <= tries || ui.state.voice.share.screen)
                })
            });
            if !wanted {
                return;
            }
            let (find, source) = (find.clone(), source.clone());
            let found = cx
                .background_executor()
                .spawn(async move { find(&source) })
                .await;
            let app = match found {
                Ok(app) => app,
                Err(why) => {
                    // The last fast try says why the share goes without sound for now (its code only, once).
                    if attempt == tries {
                        sound_code(why.code());
                    }
                    continue;
                }
            };
            cx.update(|cx| {
                let Some(ui) = ui_of(window, cx) else { return };
                if !looking(ui, seq) {
                    return;
                }
                if attempt > 0 {
                    log::info!("app audio: window sound found after retry");
                }
                let (session, call) = (ui.session.clone(), ui.state.voice.call.call_id);
                let ui = ui_mut(window, cx);
                ui.share_sound = std::mem::take(&mut ui.share_sound).found(Some(app.clone()));
                match session {
                    Some(s) if again => s.app_audio(Some(app), call),
                    Some(s) => s.window_sound(seq, Some(app)),
                    None => {}
                }
                crate::screens::share_picker::refresh(window, cx);
            });
            return;
        }
    })
    .detach();
}

/// The prefix of [`sound_code`]'s log line (tests read it).
pub const SOUND_CODE_LOG: &str = "app audio: no window sound: ";

/// #37: says at info why a share brings no window's sound, by its code only: `portal` (the system's dialog chose, so the
/// window cannot be known), `owner_unknown`, `owner_not_playing` (the lookup gave up), `no_sound_chosen` (the person
/// chose No sound). Never a pid, a title or an application's name.
fn sound_code(code: &'static str) {
    log::info!("{SOUND_CODE_LOG}{code}");
}

/// The window share `seq` still wants its application looked up: it is the running (or starting) share of a live call,
/// and neither a lookup nor the person chose its sound.
fn looking(ui: &VoiceUi, seq: u64) -> bool {
    ui.share_seq == seq
        && ui.state.voice.call.phase == CallPhase::In
        && ui.share_sound == ShareSound::Unset
}

// ---- the voice row's people ---------------------------------------------------------------------------------------

/// The people in a voice channel, nested under its row (`slots::channel_row_extras`): 26px rows, 30px in, the avatar
/// ringed while they speak, then the name, the camera and LIVE, and the muted or deafened glyph at the right. Under the
/// AFK row, the people away: dimmed, with the word "away" at the right. A server whose AFK snapshot is not read yet is
/// asked for it here, so the AFK row fills (and op 55 keeps it current) without the AFK page being opened.
pub fn channel_people(channel: &Channel, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let ui = ui_of(wid(window), cx)?;
    let state = ui.state.clone();
    if channel.kind != 1 {
        return None;
    }
    if let (Some(community), Some(client)) = (afk_to_read(&state, channel), &ui.client) {
        drop(client.ring().load_afk(community));
    }
    let people = people(&state, channel);
    let w = wid(window);
    // Live bug T12: a person in the call is a keyboard stop (outside the Tab order, VoiceChannelRow.tsx fix round 2) that
    // opens their person menu; an away person has no voice connection and no menu.
    let listed: Vec<UserId> = people
        .iter()
        .filter(|p| p.device.is_some())
        .map(|p| p.user)
        .collect();
    menu::keep_rows(w, channel, &listed, &state, cx);
    if people.is_empty() {
        return None;
    }
    let handles: Rc<Vec<FocusHandle>> = Rc::new(
        listed
            .iter()
            .filter_map(|u| menu::row_focus_of(w, channel.id, *u, cx))
            .collect(),
    );
    let bounds = ui_of(w, cx)?.menu.row_bounds.clone();
    let rows: Vec<_> = people
        .iter()
        .map(|p| {
            let nav = p.device.and_then(|device| {
                let index = listed.iter().position(|u| *u == p.user)?;
                Some(RowNav {
                    key: TileKey {
                        user: p.user,
                        device,
                        screen: false,
                    },
                    channel: channel.id,
                    people: handles.clone(),
                    index,
                    bounds: bounds.clone(),
                })
            });
            person_row(w, p, nav, cx)
        })
        .collect();
    let popup = menu::person_menu(w, channel, menu::Origin::Sidebar, cx);
    Some(
        div()
            .flex()
            .flex_col()
            .mt(px(m::PEOPLE_TOP))
            .mb(px(-m::PEOPLE_TOP))
            .pl(px(m::PEOPLE_INDENT))
            .pr(px(m::PEOPLE_END))
            .debug_selector(|| "voice-people".to_owned())
            .children(rows)
            .children(popup)
            .into_any_element(),
    )
}

/// What makes a sidebar person row a keyboard stop that opens its person menu.
struct RowNav {
    /// The menu's person: their first device.
    key: TileKey,
    channel: ChannelId,
    /// The focus of the row's people who have a menu, in order (Up and Down move between them).
    people: Rc<Vec<FocusHandle>>,
    index: usize,
    bounds: menu::RowBounds,
}

/// The row's keys: Shift+F10 or the Menu key opens the person menu under the row; Up and Down move to the previous and
/// next person (and stop at the ends). Left is the channel list's (back to the voice row).
fn person_row_nav(row: gpui::Stateful<Div>, nav: RowNav) -> gpui::Stateful<Div> {
    let RowNav {
        key,
        channel,
        people,
        index,
        bounds,
    } = nav;
    let focus = people[index].clone();
    let (menu_key, record_key) = (key.clone(), (channel, key.user));
    row.relative()
        .rounded(radius::ROW)
        .track_focus(&focus)
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_mouse_down(gpui::MouseButton::Right, move |e, window, cx| {
            cx.stop_propagation();
            menu::open(
                wid(window),
                menu_key.clone(),
                e.position,
                (channel, menu::Origin::Sidebar),
                cx,
            );
            window.refresh();
        })
        .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if dilla_desktop_ui::components::action_menu::opens_context_menu(k) {
                cx.stop_propagation();
                menu::open_from_row_key(wid(window), key.clone(), channel, cx);
                window.refresh();
            } else if let Some(next) =
                dilla_desktop_ui::roving::Roving::List.next(k, index, people.len())
            {
                // Up on the first person and Down on the last stay here too (the list's `next` clamps): they must not
                // reach the channel list, which would move its own focus.
                cx.stop_propagation();
                window.focus(&people[next], cx);
            }
        })
        .child(
            gpui::canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(record_key, b);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

/// Whether a person row under `channel`'s row has the focus (Left goes back to the voice row only from one).
pub fn person_row_focused(channel: ChannelId, window: &Window, cx: &App) -> bool {
    menu::rows_of(wid(window), channel, cx)
        .iter()
        .any(|h| h.is_focused(window))
}

/// Focuses the first person with a menu under `channel`'s row (Right on the voice row, VoiceChannelRow.tsx fix round 2);
/// `false` when there is none.
pub fn focus_first_person(channel: ChannelId, window: &mut Window, cx: &mut App) -> bool {
    let w = wid(window);
    let Some(first) = ui_of(w, cx).and_then(|u| {
        people(&u.state, u.state.channel(channel)?)
            .into_iter()
            .find(|p| p.device.is_some())
            .map(|p| p.user)
    }) else {
        return false;
    };
    match menu::row_focus(w, channel, first, cx) {
        Some(h) => {
            window.focus(&h, cx);
            true
        }
        None => false,
    }
}

/// A person's avatar as the voice list draws it: the voice size, the speaking ring while `speaking`, a rounded square for
/// a bot. The voice overlay draws the same.
pub fn person_avatar(
    id: ElementId,
    name: gpui::SharedString,
    bot: bool,
    speaking: bool,
    picture: Option<dilla_desktop_ui::components::AvatarPicture>,
) -> Avatar {
    Avatar::new(id, name)
        .size(AvatarSize::Voice)
        .picture(picture)
        .speaking(speaking)
        .shape(avatar_shape(bot))
}

/// The one shape (and with it the colour) of a voice avatar, in the sidebar and on a stage tile: a Bot's is the brand
/// square, a person's the circle in their name's colour.
fn avatar_shape(bot: bool) -> AvatarShape {
    if bot {
        AvatarShape::Bot
    } else {
        AvatarShape::Circle
    }
}

/// The user of `device` in `channel`'s call, `None` while that call does not list it.
fn user_in(state: &AppState, channel: ChannelId, device: DeviceId) -> Option<UserId> {
    state
        .voice
        .participants(channel)
        .iter()
        .find(|p| p.device_id == device)
        .map(|p| p.user_id)
}

/// The user of `device` in this device's call, `None` while the call does not list it.
pub fn user_of(state: &AppState, device: DeviceId) -> Option<UserId> {
    user_in(state, state.voice.call.channel?, device)
}

/// The people of `channel`'s call heard speaking: a person speaks while any of their devices does.
///
/// A device lit before its roster entry arrived (the first audio of a join can come a moment before the call's roster
/// lists it) lights no person row until the entry lands: that short race is accepted (after-reset voice R6, step 7).
/// The stage's tiles key by device and light at once.
pub fn speaking_users(state: &AppState, channel: ChannelId) -> std::collections::BTreeSet<UserId> {
    state
        .voice
        .speaking
        .iter()
        .filter_map(|d| user_in(state, channel, *d))
        .collect()
}

fn person_row(win: WindowId, p: &Person, nav: Option<RowNav>, cx: &App) -> gpui::Stateful<Div> {
    let avatar = person_avatar(
        ElementId::Name(format!("voice-person-{}", p.user.hex()).into()),
        p.name.clone().into(),
        p.bot,
        p.speaking,
        crate::screens::avatars::person_picture(win, p.user, p.bot, FetchPriority::Call, cx),
    );
    // Speaking is only a ring on the avatar: 2px of the sidebar, then 1.5px of --ok.
    // An away person (the AFK row): the avatar dimmed, the name in `--fg-2`, and the word "away" where the glyphs go.
    let dim = if person_dimmed(p) { OPACITY_MUTED } else { 1.0 };
    let (name_colour, name_opacity) = person_name_style(p);
    let row = div()
        .id(ElementId::Name(
            format!("voice-person-row-{}", p.user.hex()).into(),
        ))
        .flex()
        .items_center()
        .gap(px(m::PERSON_GAP))
        .h(layout::ROW_H_SUB)
        .min_w_0()
        .debug_selector({
            let selector = format!("voice-person-row-{}", p.user.hex());
            move || selector.clone()
        })
        .child(
            div()
                .flex_none()
                .opacity(dim)
                .debug_selector({
                    let selector = format!("voice-person-avatar-{}", p.user.hex());
                    move || selector.clone()
                })
                .child(avatar),
        )
        .child(
            div()
                .flex_initial()
                .min_w_0()
                .overflow_hidden()
                .opacity(name_opacity)
                .child(line(p.name.clone(), text::UI, 15.0, name_colour).ellipsis()),
        )
        // The away row is read as one: its name and the word.
        .when(p.away, |d| d.a11y(Role::Group, person_label(p)))
        // VoiceChannelRow.tsx: a bot's row says "playback only" after the name (its rounded-square avatar marks it).
        .when(p.bot, |d| {
            d.child(
                div()
                    .flex_none()
                    .debug_selector(|| "voice-person-playback-only".into())
                    .child(dilla_desktop_ui::components::tag::Tag::new(
                        ElementId::Name(format!("voice-person-tag-{}", p.user.hex()).into()),
                        dilla_desktop_ui::components::tag::TagKind::PlaybackOnly,
                    )),
            )
        })
        .child(div().flex_1())
        .when_some(p.video.then_some(()), |d, ()| {
            d.child(
                Icon::new(IconName::Video)
                    .size(px(m::GLYPH))
                    .color(color::FG_2),
            )
        })
        .children(person_marks(
            "voice-person",
            &p.user.hex(),
            &marks_of_person(p),
            mark_label,
        ))
        // VoiceChannelRow.css `.d-voice-row__state[data-state="away"]`: `--fg-2`, beside the dimmed name.
        .when(p.away, |d| {
            d.child(
                div()
                    .flex_none()
                    .debug_selector({
                        let selector = format!("voice-person-away-{}", p.user.hex());
                        move || selector.clone()
                    })
                    .child(line(t("afk.away"), text::UI, 15.0, color::FG_2)),
            )
        });
    match nav {
        Some(nav) => {
            #[cfg(feature = "automation")]
            let row = {
                use crate::screens::channel_list::probe_id;
                row.child(crate::automation::bounds_probe(probe_id(
                    "voice-person",
                    &p.name,
                )))
                .child(crate::automation::focus_probe(
                    probe_id("focus-voice-person", &p.name),
                    &nav.people[nav.index],
                ))
            };
            person_row_nav(row.a11y(Role::Button, person_state_label(p)), nav)
        }
        None => row,
    }
}

use gpui::prelude::FluentBuilder as _;

// ---- the dock -----------------------------------------------------------------------------------------------------

/// The link's line (VoiceDock.tsx's line 2, VoiceView.tsx `StatsLine`): the ping once one is read, then what this device
/// sends and receives once a rate was read ("24 ms · ↑ 38 ↓ 71 kb/s"). Desktop polish 1: with no ping yet the line is the
/// rate alone, or empty.
pub fn link_text(ms: Option<u32>, rate: Option<(u32, u32)>) -> String {
    let rate = rate.map(|(up, down)| {
        tf(
            "voice.dock.rate",
            &[("up", &up.to_string()), ("down", &down.to_string())],
        )
    });
    [ping_text(ms), rate]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// R13 (Jonas 2026-12-12: "the new design should be visible even if you are in a voice channel"): the voice panel is
/// drawn while the call is not idle, on every route, the call's own stage included (where the stage keeps its own bar),
/// and while a rejoin passes through `Idle` with the next channel set (F2), so a rejoin never collapses it.
/// [`panel::on_own_stage`] is the one place that reads the route.
pub fn dock_shown(state: &AppState) -> bool {
    let call = &state.voice.call;
    call.phase != CallPhase::Idle || call.next.is_some()
}

/// How good the link is (call/stats.ts `linkQuality`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkQuality {
    Good,
    Poor,
    Bad,
}

/// stats.ts `linkQuality`: bad over 300 ms or 5 % loss, poor from 150 ms, else good.
pub fn link_quality(ms: u32, loss_pct: f32) -> LinkQuality {
    if ms > 300 || loss_pct > 5.0 {
        LinkQuality::Bad
    } else if ms >= 150 {
        LinkQuality::Poor
    } else {
        LinkQuality::Good
    }
}

/// The dock line's spoken text (`voice.dock.stats`, VoiceDock.tsx:116-118): the visual line is hidden from a reader and
/// this sentence stands in; an unread rate is "—".
pub fn link_spoken(ms: u32, q: LinkQuality, rate: Option<(u32, u32)>) -> String {
    let quality = match q {
        LinkQuality::Good => t("voice.dock.quality.good"),
        LinkQuality::Poor => t("voice.dock.quality.poor"),
        LinkQuality::Bad => t("voice.dock.quality.bad"),
    };
    let kbps = |v: Option<u32>| v.map_or_else(|| "—".to_owned(), |v| v.to_string());
    tf(
        "voice.dock.stats",
        &[
            ("ms", &ms.to_string()),
            ("quality", quality),
            ("up", &kbps(rate.map(|r| r.0))),
            ("down", &kbps(rate.map(|r| r.1))),
        ],
    )
}

/// VoiceView.tsx `Dock`'s ping of the link (`call.ping_ms`, the media's read): nothing until one is read (desktop polish
/// 1: "— ms" is never drawn; a parity fixture's call has none), "<1 ms" under a millisecond, else "{ms} ms".
pub fn ping_text(ms: Option<u32>) -> Option<String> {
    match ms? {
        0 => Some(t("voice.dock.pingSub").to_owned()),
        ms => Some(tf("voice.dock.ping", &[("ms", &ms.to_string())])),
    }
}

/// The voice panel over the user panel (`slots::dock`), [`panel::draw`]'s: `music` (the Bot's now-playing section) on
/// top, then the call's status row and its two actions. Shown while [`dock_shown`]: from the join's start to the leave,
/// on every route (R13: the call's own stage too), then drawn inert for `dockOut` while its exit runs (R7). Its height
/// and rows follow the panel's timeline ([`panel::PanelLife`], voice panel spec, Motion), clipped and top-aligned; a
/// frame is asked for while anything moves. `music` is asked for only while the panel is shown, with the (opacity, offset
/// down in px) its row and bar are drawn at while they rise in (Motion, Now playing): the section's fill and hairline
/// stay put.
pub fn dock(
    music: impl FnOnce((f32, f32), &mut Window, &mut App) -> Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let w = wid(window);
    let state = ui_of(w, cx)?.state.clone();
    let active = dock_shown(&state);
    let reduced = cx.reduce_motion();
    let now = cx.background_executor().now();
    let mut step = panel::PanelStep {
        active,
        music: false,
        reduced,
    };
    let music = if active {
        let row = ui_of(w, cx)?.panel.music_row_ahead(step, &state, now);
        music(row, window, cx)
    } else {
        None
    };
    step.music = music.is_some();
    let ui = ui_mut(w, cx);
    let frame = ui.panel.step(step, &state, now);
    let connected = ui.connected.since(now).filter(|_| !reduced);
    let (drawn, live) = match &frame.draw {
        None => return None,
        Some(panel::Drawn::Live) => (state, true),
        Some(panel::Drawn::Leaving(last)) => (last.clone(), false),
    };
    if frame.running || (live && panel::effects_running(connected)) {
        window.request_animation_frame();
    }
    let music = if live { music } else { None };
    let region = panel::draw(&drawn, music, live, &frame, connected, window, cx);
    // The soundboard's picker hangs from the panel's top-left corner; the add and edit dialogs are the window's.
    let sounds = if live {
        crate::screens::soundboard::picker::overlay(w, &drawn, window, cx)
    } else {
        Vec::new()
    };
    // The connection statistics (the voice panel's signal bars) hang from the same corner, in every call.
    let stats = live
        .then(|| stats::popover(w, &drawn, window, cx))
        .flatten();
    // "Your share", when the panel's share button opened it, hangs above that button.
    let yours = live
        .then(|| {
            let anchor = ui_of(w, cx)?.dock_share_bounds.get();
            your_share::popover(
                w,
                YourShareAt::Panel,
                anchor,
                window.viewport_size().width,
                cx,
            )
        })
        .flatten();
    Some(
        div()
            .relative()
            .flex()
            .flex_col()
            .child(stats::record_bounds(
                ui_of(w, cx).map(|ui| ui.stats.dock_bounds.clone()),
            ))
            .children(sounds)
            .children(stats)
            .children(yours)
            .child(tracked_box(
                "voice-dock",
                dilla_desktop_ui::motion::clipped_height(region, frame.height).w_full(),
            ))
            .into_any_element(),
    )
}

/// Milliseconds on one clock for the push-to-talk hold (its release delay is measured on it).
fn ptt_now_ms() -> f64 {
    // App-wide by design (final review sweep): the origin of one monotonic clock; it holds nothing else.
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

/// Push to talk's chord (GPUI's keystroke form, or an older build's `Insert`) and its release delay for `window` (`None`,
/// or a chord that names no key: no key set). The shell's sync keeps it from Task 19's validated values
/// (`voice.pttChord`, `voice.pttRelease`).
pub fn set_ptt_key(window: WindowId, key: Option<(String, u32)>, cx: &mut App) {
    let key = key.and_then(|(chord, ms)| keys::ptt_key(&chord).map(|chord| (chord, ms)));
    let before = std::mem::replace(&mut ui_mut(window, cx).ptt_key, key.clone());
    if before.map(|(chord, _)| chord) != key.map(|(chord, _)| chord) {
        // The old key's release is no longer heard: a hold of it ends here.
        release_ptt(window, cx);
    }
    // System-wide shortcuts register push to talk's key too (they compare and do nothing while it is unchanged).
    crate::native::global_keys::refresh(cx);
}

/// Push to talk's key in window `w`, in a call or not.
fn ptt_chord(w: WindowId, cx: &App) -> Option<dilla_client::features::voice_prefs::ptt::Chord> {
    let (chord, _) = ui_of(w, cx)?.ptt_key.as_ref()?;
    Some(chord.clone())
}

/// Push to talk's key for system-wide shortcuts (#161): the one of the window in a call, else of any window that has one.
pub fn global_ptt_chord(cx: &App) -> Option<String> {
    let areas = cx.try_global::<VoiceAreas>()?;
    let key = |u: &VoiceUi| u.ptt_key.as_ref().map(|(chord, _)| chord.keystroke());
    areas
        .windows
        .values()
        .filter(|u| in_a_call(u))
        .find_map(key)
        .or_else(|| areas.windows.values().find_map(key))
}

#[cfg(test)]
thread_local! {
    /// How many mute or deafen toggles system-wide shortcuts made (`native::global_keys` tests, review I1).
    pub(crate) static GLOBAL_TOGGLES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A system-wide shortcut's edge (#161, `native::global_keys`), for every window whose call is not idle: mute and
/// deafen toggle when pressed; push to talk presses and lets go (with its release delay) where it has a key.
pub fn global_key(action: keys::VoiceAction, edge: crate::native::global_keys::Edge, cx: &mut App) {
    use crate::native::global_keys::Edge;
    let windows: Vec<WindowId> = cx
        .try_global::<VoiceAreas>()
        .map(|a| {
            a.windows
                .iter()
                .filter(|(_, u)| in_a_call(u))
                .map(|(w, _)| *w)
                .collect()
        })
        .unwrap_or_default();
    for w in windows {
        #[cfg(test)]
        if action != keys::VoiceAction::PushToTalk && edge == Edge::Pressed {
            GLOBAL_TOGGLES.with(|n| n.set(n.get() + 1));
        }
        match (action, edge) {
            (keys::VoiceAction::Mute, Edge::Pressed) => toggle_mute_in(w, cx),
            (keys::VoiceAction::Deafen, Edge::Pressed) => toggle_deafen_in(w, cx),
            (keys::VoiceAction::PushToTalk, Edge::Pressed) => {
                let Some(ui) = ui_of(w, cx) else { continue };
                if ui.ptt_key.is_none() {
                    continue;
                }
                // N1: the system-wide side watches this hold now, also one the window's own key started.
                let down = ui.ptt.is_down();
                ui_mut(w, cx).ptt_global = true;
                if down {
                    continue;
                }
                ui_mut(w, cx).ptt.press();
                if let Some(v) = voice(w, cx) {
                    v.set_ptt_held(true);
                }
            }
            (keys::VoiceAction::PushToTalk, Edge::Released) => {
                let Some((_, release_ms)) = ui_of(w, cx).and_then(|u| u.ptt_key.clone()) else {
                    continue;
                };
                if ui_of(w, cx).is_some_and(|u| u.ptt.is_down()) {
                    ptt_let_go(w, release_ms, cx);
                }
            }
            _ => {}
        }
    }
}

/// Push to talk's key comes up in `w`: it keeps sending for the release delay, then the microphone closes.
fn ptt_let_go(w: WindowId, release_ms: u32, cx: &mut App) {
    let ui = ui_mut(w, cx);
    ui.ptt.let_go(ptt_now_ms());
    ui.ptt_global = false;
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(u64::from(release_ms)))
            .await;
        cx.update(|cx| {
            let sending = ui_of(w, cx).is_some_and(|u| u.ptt.sending(ptt_now_ms(), release_ms));
            if !sending && let Some(v) = voice(w, cx) {
                v.set_ptt_held(false);
            }
        });
    })
    .detach();
}

/// The app's key monitor saw a key-up made with Cmd held ([`crate::native::ptt_key_up`]), which AppKit keeps from the
/// window: in each window whose push to talk that key pressed in the window (not the system-wide path), it lets go as the
/// key-up would, with the release delay.
pub fn ptt_key_up_seen(code: u16, cx: &mut App) {
    let Some(areas) = cx.try_global::<VoiceAreas>() else {
        return;
    };
    let held: Vec<(WindowId, u32)> = areas
        .windows
        .iter()
        .filter(|(_, u)| {
            in_a_call(u) && u.ptt.is_down() && !u.ptt_global && u.ptt_code == Some(code)
        })
        .filter_map(|(w, u)| u.ptt_key.as_ref().map(|(_, ms)| (*w, *ms)))
        .collect();
    for (w, release_ms) in held {
        ptt_let_go(w, release_ms, cx);
    }
}

/// Whether push to talk sends from `window` now (the key held, or let go less than the release delay ago).
pub fn ptt_sending(window: WindowId, cx: &App) -> bool {
    ui_of(window, cx).is_some_and(|u| {
        let release = u.ptt_key.as_ref().map_or(0, |(_, ms)| *ms);
        u.ptt.sending(ptt_now_ms(), release)
    })
}

/// Push to talk lets go, and while the call is on the root takes the focus (so the next key reaches the root's
/// handlers). While push to talk works system-wide (#161) its release is observed outside the window, so it holds.
fn take_back(w: WindowId, root: &FocusHandle, window: &mut Window, cx: &mut App) {
    if !held_system_wide(w, cx) {
        release_ptt(w, cx);
    }
    if call_live(w, cx) {
        window.focus(root, cx);
    }
}

/// Review B, at render: nothing holds the focus (a key would reach none of the root's handlers): see [`take_back`].
/// Re-review B2: a focus outside the drawn tree is never judged here, since a control mounted and focused in this very
/// update is not drawn yet; [`focus_lost`] covers a control that went away.
pub fn guard_focus(w: WindowId, root: &FocusHandle, window: &mut Window, cx: &mut App) {
    if window.focused(cx).is_none() {
        take_back(w, root, window, cx);
    }
}

/// Review B, after a frame is drawn: the focused control went away (GPUI's focus-lost, which the window's root
/// subscribes to with `on_focus_lost`): a key-up would be lost and the mic stay open; see [`take_back`].
pub fn focus_lost(w: WindowId, root: &FocusHandle, window: &mut Window, cx: &mut App) {
    take_back(w, root, window, cx);
}

/// Review B: the window stopped being the active one (it lost the focus, or was hidden): push to talk lets go at once.
/// The app calls it from the window's activation observer, which needs no frame (a hidden Wayland surface gets none).
/// While push to talk works system-wide (#161) the key is still observed in the other app: only its release lets go.
pub fn window_deactivated(w: WindowId, cx: &mut App) {
    if !held_system_wide(w, cx) {
        release_ptt(w, cx);
    }
}

/// Whether `w`'s push-to-talk hold is watched by the system-wide side (re-review N1): push to talk works there, and a
/// system-wide Pressed edge reached this very hold. A hold only the window's key started (a portal trigger that differs
/// from Dilla's key, an observer that missed it) is released on focus loss as without the switch.
fn held_system_wide(w: WindowId, cx: &App) -> bool {
    crate::native::global_keys::ptt_system_wide(cx) && ui_of(w, cx).is_some_and(|u| u.ptt_global)
}

/// Whether `window`'s call is on (joining or in it).
pub fn call_live(window: WindowId, cx: &App) -> bool {
    ui_of(window, cx).is_some_and(in_a_call)
}

/// Lets go of push to talk in `window` at once (review I1): the screen left the shell, the window lost the focus or
/// closed, or the call ended. The microphone closes; idempotent.
pub fn release_ptt(window: WindowId, cx: &mut App) {
    if ui_of(window, cx).is_none() {
        return;
    }
    ui_mut(window, cx).ptt_global = false;
    let Some(ui) = ui_of(window, cx) else { return };
    let held = ui.ptt.is_down() || ptt_sending(window, cx);
    let published = ui
        .client
        .as_ref()
        .is_some_and(|c| c.state().borrow().voice.ptt_held);
    let asked = ui.asks.as_ref().is_some_and(|a| a.borrow().ptt_held);
    if !held && !published && !asked {
        return;
    }
    ui_mut(window, cx).ptt.release();
    if let Some(v) = voice(window, cx) {
        v.set_ptt_held(false);
    }
}

/// The key context every text field carries (gpui-component's inputs, the composer's included): push to talk never
/// acts while one holds the focus (ptt.ts `isEditable`).
const TEXT_FIELD_CONTEXT: &str = "Input";

/// AltGr is held (ptt.ts `getModifierState('AltGraph')`). On Linux xkb's Level3 is none of gpui's modifiers, so the
/// vendored platform keeps its state on the side (core/vendor/README.md, "gpui-pre-linux 0.3.12"); elsewhere AltGr comes
/// as Control+Alt, which the modifiers already refuse.
fn altgr_held() -> bool {
    #[cfg(target_os = "linux")]
    {
        gpui_linux::level3_shift_active()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The push-to-talk key's handlers, on the window's root element (review I1): an ancestor of whatever holds the focus,
/// so a key is heard on every screen. The key counts while this window's call is on.
pub fn ptt_keys<E: InteractiveElement>(w: WindowId, root: E) -> E {
    let key_of = move |cx: &App| {
        ui_of(w, cx)
            .filter(|u| in_a_call(u))
            .and_then(|u| u.ptt_key.clone())
    };
    root.capture_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
        let stack = window.context_stack();
        // ptt.ts `inDialog`: a modal dialog (or the settings frame, its kin) lets go and takes no key.
        if stack
            .iter()
            .any(|c| c.contains(dilla_desktop_ui::components::dialog::OVERLAY_CONTEXT))
        {
            release_ptt(w, cx);
            return;
        }
        let Some((chord, _)) = key_of(cx) else { return };
        // ptt.ts: the chord's key with exactly the chord's modifiers (Insert alone, not Shift+Insert; never with AltGr,
        // which types a character), and never while a text field holds the focus, where the key types as usual.
        if !chord.matches(&e.keystroke.key, keys::held(&e.keystroke.modifiers))
            || stack.iter().any(|c| c.contains(TEXT_FIELD_CONTEXT))
        {
            return;
        }
        // ptt.ts `preventDefault`: the key is push to talk's, nobody else's.
        cx.stop_propagation();
        if e.is_held || ui_of(w, cx).is_some_and(|u| u.ptt.is_down()) {
            return;
        }
        let ui = ui_mut(w, cx);
        ui.ptt.press();
        ui.ptt_code = crate::native::ptt_key_up::take_key_down();
        if let Some(v) = voice(w, cx) {
            v.set_ptt_held(true);
        }
    })
    .capture_key_up(move |e: &gpui::KeyUpEvent, _, cx| {
        let Some((chord, release_ms)) = key_of(cx) else {
            return;
        };
        // The chord's key let go ends it, whatever modifiers are still held (or were let go first).
        let up = dilla_client::features::voice_prefs::ptt::Chord::of(
            &e.keystroke.key,
            Default::default(),
        );
        if up.key != chord.key || !ui_of(w, cx).is_some_and(|u| u.ptt.is_down()) {
            return;
        }
        cx.stop_propagation();
        ptt_let_go(w, release_ms, cx);
    })
    // macOS sends the window no key-up for a key pressed with Cmd (in either release order), so a Cmd chord's release
    // the window hears is Cmd's (the key's own, Cmd still held, comes through the key monitor: [`ptt_key_up_seen`]): a
    // modifier the chord needs let go ends push to talk as the key's release does, with its delay. Modifiers the chord
    // does not name change nothing. This must reach the root: no descendant may stop a modifier change's propagation.
    .on_modifiers_changed(move |e: &gpui::ModifiersChangedEvent, _, cx| {
        let Some((chord, release_ms)) = key_of(cx) else {
            return;
        };
        if !ui_of(w, cx).is_some_and(|u| u.ptt.is_down()) {
            return;
        }
        let m = &e.modifiers;
        let let_go = (chord.ctrl && !m.control)
            || (chord.alt && !m.alt)
            || (chord.shift && !m.shift)
            || (chord.cmd && !m.platform);
        if let_go {
            ptt_let_go(w, release_ms, cx);
        }
    })
}

// ---- the stage ----------------------------------------------------------------------------------------------------

/// A remote device's tile state (session.ts `TileState`, drawn by CallTile's `voiceStateWords`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    /// In the call group's roster, not in the SFU room yet.
    Connecting,
    /// In the room and the roster, no frame has authenticated.
    NotHeard,
    /// In the room, not in the roster: nothing of it is shown.
    Unverified,
    Ok,
}

/// The remote devices that have a tile, in the web's build order (session.ts `tiles()`): each SFU remote, in the room's
/// own participant order, with its state (`unverified` when the call group's roster does not list it, `ok` when its
/// frames authenticated, else `not-heard`), then each roster member not in the room yet, `connecting`. The device's user
/// comes from the roster, else from the room's voice list, else it is [`STRANGER_USER`] (the web's `userId ''`: a
/// stranger's stream, or a remote whose identity is no device id, is shown as an unverified stream with no name).
fn remote_tiles(state: &AppState, channel: ChannelId) -> Vec<(UserId, DeviceId, TileState)> {
    let call = &state.voice.call;
    if call.channel != Some(channel) {
        return Vec::new();
    }
    let room = state.voice.participants(channel);
    let own = room
        .iter()
        .find(|p| p.own)
        .map(|p| p.device_id)
        .or(state.account.device_id);
    let mut out = Vec::new();
    for remote in &state.voice.sfu_remotes {
        let device = remote.device();
        if Some(device) == own {
            continue;
        }
        let rostered = call.roster.iter().find(|r| r.1 == device);
        let tile_state = match rostered {
            None => TileState::Unverified,
            Some(_) if state.voice.verified_peers.contains(&device) => TileState::Ok,
            Some(_) => TileState::NotHeard,
        };
        let user = rostered
            .map(|r| r.0)
            .or_else(|| {
                room.iter()
                    .find(|p| p.device_id == device)
                    .map(|p| p.user_id)
            })
            .unwrap_or(STRANGER_USER);
        out.push((user, device, tile_state));
    }
    for (user, device, _) in &call.roster {
        if Some(*device) != own && !state.voice.in_room(*device) {
            out.push((*user, *device, TileState::Connecting));
        }
    }
    out
}

/// The state of `device`'s tile in `channel`'s stage: the own device's is always `ok`.
pub fn tile_state(state: &AppState, channel: ChannelId, device: DeviceId) -> TileState {
    remote_tiles(state, channel)
        .into_iter()
        .find(|(_, d, _)| *d == device)
        .map_or(TileState::Ok, |(_, _, s)| s)
}

/// The tiles of `channel`'s stage, built as VoiceView.tsx `callTiles` builds them: this device's own person tile (and its
/// screen tile while it shares), then a person tile for each remote device of the call ([`remote_tiles`]: every SFU
/// remote, and every roster member not in the room yet), plus a screen tile for each `ok` one whose screen stream is
/// arriving (`voice.screen_streams`, not the voice list's flag). Somebody who is only in the voice list has no tile. The
/// shared screens come first, then the people in the room's own order, a device the room does not list after the listed
/// ones, in the order built (the own device first among them).
pub fn tiles(state: &AppState, channel: ChannelId) -> Vec<TileKey> {
    let room = state.voice.participants(channel);
    let in_this_call = state.voice.call.channel == Some(channel);
    let mut built: Vec<(TileKey, usize)> = Vec::new();
    let rank = |device: DeviceId| {
        room.iter()
            .position(|p| p.device_id == device)
            .unwrap_or(room.len())
    };
    let mut push = |user: UserId, device: DeviceId, screen: bool| {
        built.push((
            TileKey {
                user,
                device,
                screen,
            },
            rank(device),
        ));
    };
    // This device: the room's own row when it lists one, else the account's own ids.
    let own = room
        .iter()
        .find(|p| p.own)
        .map(|p| (p.user_id, p.device_id))
        .or_else(|| state.account.user_id.zip(state.account.device_id));
    if in_this_call && let Some((user, device)) = own {
        push(user, device, false);
        if state.voice.share.screen {
            push(user, device, true);
        }
    }
    for (user, device, tile_state) in remote_tiles(state, channel) {
        push(user, device, false);
        if tile_state == TileState::Ok && state.voice.screen_streams.contains(&device) {
            push(user, device, true);
        }
    }
    // CallStage.tsx: while a pause or a block hides the media, no screen tile renders.
    let hidden = media_hidden(state, channel);
    let mut order: Vec<(usize, (TileKey, usize))> = built
        .into_iter()
        .filter(|(k, _)| !(hidden && k.screen))
        .enumerate()
        .collect();
    order.sort_by_key(|(i, (k, rank))| (!k.screen, *rank, *i));
    order.into_iter().map(|(_, (k, _))| k).collect()
}

/// Whether a tile of `channel` in `tile_state` shows its frames: an `ok` one (session.ts `show`: unverified frames are
/// never shown) while no pause or block hides the stage's media (CallStage.tsx `hideMedia`).
pub fn shows_media(state: &AppState, channel: ChannelId, tile_state: TileState) -> bool {
    tile_state == TileState::Ok && !media_hidden(state, channel)
}

/// Whether `device` is drawn speaking on `channel`'s stage: heard, and the call not paused (session.ts: the speaking
/// detector is off while paused) nor its media hidden.
pub fn shows_speaking(state: &AppState, channel: ChannelId, device: DeviceId) -> bool {
    !media_hidden(state, channel) && state.voice.speaking.contains(&device)
}

/// Desktop polish 1 (§5.6): the share tile that takes the stage's focus as the state goes from `prev` to `next`: a remote
/// screen share that appeared in this device's voice-channel call (it was not a tile of the same call before), unless the
/// person chose the focus themselves during this call (`ui.user_focused`). Your own share never takes it, nor a share in
/// a DM call (its box has no focus layout).
pub fn auto_focus(prev: &AppState, next: &AppState, ui: &VoiceUi) -> Option<TileKey> {
    if ui.user_focused {
        return None;
    }
    let call = &next.voice.call;
    let channel = call.channel?;
    let same_call = call.phase != CallPhase::Idle
        && prev.voice.call.phase != CallPhase::Idle
        && prev.voice.call.channel == Some(channel);
    if !same_call || next.channel(channel).is_none_or(|c| c.kind != 1) {
        return None;
    }
    let own_user = next.account.user_id;
    let own_device = own_device(next);
    let before = tiles(prev, channel);
    tiles(next, channel).into_iter().find(|k| {
        k.screen && Some(k.user) != own_user && Some(k.device) != own_device && !before.contains(k)
    })
}

/// Whether the person's own choice of the stage's focus (`chose`) still holds as the state goes from `prev` to `next`: it
/// lasts while the call does, and goes when it ends or moves to another channel.
fn user_focus_kept(prev: &AppState, next: &AppState, chose: bool) -> bool {
    chose
        && next.voice.call.phase != CallPhase::Idle
        && next.voice.call.channel.is_some()
        && next.voice.call.channel == prev.voice.call.channel
}

/// A stage tile's caption text, and whether it carries the LIVE tag: a share's is "{name} · screen" with the tag (§5.6),
/// your own share's "Your screen", the own person tile's "{name} (you)", another person's their name.
fn tile_caption(state: &AppState, channel: &Channel, k: &TileKey) -> (String, bool) {
    let name = name_of(state, Some(channel), k.user);
    if k.screen {
        // The prototype's own share is "Your screen".
        if own_device(state) == Some(k.device) {
            return (t("callStage.screenYours").to_owned(), true);
        }
        return (tf("callStage.screenOf", &[("name", &name)]), true);
    }
    let own = state
        .voice
        .participants(channel.id)
        .iter()
        .any(|p| p.device_id == k.device && p.own);
    if own {
        (tf("callStage.tile.you", &[("name", &name)]), false)
    } else {
        (name, false)
    }
}

/// A DM call card's edge: the stage tile's, 1px soft while speaking (ruling: the Signal design wins); a card is never
/// selected.
fn dm_tile_edge(speaking: bool) -> (f32, gpui::Hsla) {
    tile_edge(speaking)
}

/// A stage tile's edge, its width and colour (§5.6): a speaking tile's a 1px inset `rgba(124,255,142,.6)`, any other's
/// the 1px hairline. The keyboard's ring is drawn round it, so both show.
fn tile_edge(speaking: bool) -> (f32, gpui::Hsla) {
    if speaking {
        (
            m::TILE_EDGE,
            gpui::Hsla {
                a: 0.6,
                ..color::OK
            },
        )
    } else {
        (m::TILE_EDGE, color::HAIRLINE)
    }
}

/// The tiles whose meter is fading out at this draw: `speaking` is who is drawn speaking now; a tile that was and is not has
/// its meter drawn for `--duration-fast` longer, falling to clear (the web's `opacity` transition), and one redraw takes it
/// off. Nothing is drawn, and nothing scheduled, with reduced motion.
fn settle_meters(
    w: WindowId,
    speaking: std::collections::HashSet<DeviceId>,
    window: &Window,
    cx: &mut App,
) -> std::collections::HashSet<DeviceId> {
    let fast = dilla_desktop_ui::tokens::motion::FAST;
    let reduced = cx.reduce_motion();
    let ui = ui_mut(w, cx);
    let ended: Vec<DeviceId> = ui.meter_on.difference(&speaking).copied().collect();
    for d in &speaking {
        ui.meter_fade.remove(d);
    }
    ui.meter_on = speaking;
    if !reduced {
        for d in &ended {
            ui.meter_fade.insert(*d, std::time::Instant::now());
        }
    }
    ui.meter_fade.retain(|_, at| at.elapsed() < fast);
    let fading = ui.meter_fade.keys().copied().collect();
    if !reduced && !ended.is_empty() {
        let view = window.current_view();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(fast).await;
            cx.update(|cx| cx.notify(view));
        })
        .detach();
    }
    fading
}

/// The stage's tab stop in `w`, once it drew.
#[cfg(test)]
pub(crate) fn tiles_focus(w: WindowId, cx: &App) -> Option<FocusHandle> {
    ui_of(w, cx)?.tiles_focus_handle()
}

/// What stands at the right of the stage's title bar at the next draw of `w`.
pub fn set_title_end(w: WindowId, end: Option<AnyElement>, cx: &mut App) {
    if ui_of(w, cx).is_some() {
        ui_mut(w, cx).title_end = end;
    }
}

/// Whether `channel` shows the AFK page in place of a stage ([`afk_stage`]): once the server's AFK channel is read.
pub fn shows_afk_page(state: &AppState, channel: &Channel) -> bool {
    let afk = state.ring.afk.get(&channel.community_id);
    afk.is_some_and(|afk| afk.channel == Some(channel.id))
}

/// How wide the stage of `w` is: the shell's column for it, less whatever is open beside it.
pub fn set_stage_width(w: WindowId, width: f32, cx: &mut App) {
    if ui_of(w, cx).is_some_and(|u| u.stage_w != width) {
        ui_mut(w, cx).stage_w = width;
    }
}

/// The stage's width and its body's height, for this draw. Before the shell and the first layout said so, the window's
/// less what is round the stage.
fn stage_room(w: WindowId, window: &Window, cx: &App) -> (f32, f32) {
    let (stage_w, body_h) = ui_of(w, cx).map_or((0.0, 0.0), |u| (u.stage_w, u.stage_body_h));
    let size = window.viewport_size();
    let or = |known: f32, else_: f32| if known > 0.0 { known } else { else_ };
    (
        or(
            stage_w,
            f32::from(size.width - layout::RAIL - layout::SIDEBAR),
        ),
        or(body_h, f32::from(size.height) - m::BODY_LESS),
    )
}

/// Keeps the height the stage's body was laid out at, and draws once more when it changed.
fn body_probe(w: WindowId) -> impl IntoElement {
    gpui::canvas(
        move |bounds, window, cx| {
            let h = f32::from(bounds.size.height);
            if let Some(ui) = cx.global_mut::<VoiceAreas>().windows.get_mut(&w)
                && (ui.stage_body_h - h).abs() > 0.5
            {
                ui.stage_body_h = h;
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The rows of the grid, centred while they fit and scrolled when they do not, with how many tiles are below. That is
/// for the eye: a screen reader has every tile.
fn grid_rows(
    tiles: Vec<Div>,
    fit: &grid::GridFit,
    scroll: &gpui::ScrollHandle,
    body_h: f32,
) -> Div {
    let n = tiles.len();
    let last = n.div_ceil(fit.cols) - 1;
    let mut tiles = tiles.into_iter();
    let rows = (0..=last).map(|row| {
        // The rows are the scroll area's own children, which GPUI measures to scroll one into view. The auto margins
        // centre them while they fit and leave the first reachable when they do not.
        div()
            .flex_none()
            .flex()
            .justify_center()
            .gap(px(m::TILE_GAP))
            .py(px(m::RING_ROOM))
            .when(row == 0, |d| d.mt_auto())
            .map(|d| {
                if row == last {
                    d.mb_auto()
                } else {
                    d.mb(px(m::TILE_GAP - 2.0 * m::RING_ROOM))
                }
            })
            .children(tiles.by_ref().take(fit.cols))
    });
    let rows: Vec<Div> = rows.collect();
    let at = -f32::from(scroll.offset().y);
    let below = grid::below(fit, n, at, body_h);
    let thumb = grid::thumb(fit, n, at, body_h);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .child(
            div()
                .id("voice-grid")
                .a11y(Role::Group, t("callStage.tiles"))
                .debug_selector(|| "voice-grid".into())
                .track_scroll(scroll)
                .absolute()
                .top(px(-m::RING_ROOM))
                .bottom(px(-m::RING_ROOM))
                .left(px(-m::RING_ROOM))
                .right(px(-m::RING_ROOM))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .children(rows),
        )
        .when(fit.scrolls, |d| {
            d.child(
                div()
                    .debug_selector(|| "voice-grid-thumb".into())
                    .absolute()
                    .right(px(-m::THUMB_OUT))
                    .top(px(thumb.0))
                    .w(px(m::THUMB_W))
                    .h(px(thumb.1))
                    .rounded(radius::SM)
                    .bg(color::LINE_STRONG),
            )
        })
        .when(fit.scrolls && below > 0, |d| {
            let fade = div()
                .debug_selector(|| "voice-grid-fade".into())
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(m::BELOW_FADE_H))
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(color::BG.opacity(0.0), 0.0),
                    gpui::linear_color_stop(color::BG, 1.0),
                ));
            let pill = div()
                .debug_selector(move || format!("voice-grid-below-{below}"))
                .flex()
                .items_center()
                .gap(px(m::BELOW_GAP))
                .h(px(m::BELOW_H))
                .px(px(m::BELOW_PAD_X))
                .rounded(radius::AVATAR)
                .bg(color::SURFACE_2)
                .border_1()
                .border_color(color::CARD_EDGE)
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(px(m::BELOW_GLYPH))
                        .color(color::FG_STRONG),
                )
                .child(line(
                    tf("callStage.below", &[("n", below.to_string().as_str())]),
                    text::META,
                    dilla_desktop_ui::text::root_line_height(text::META),
                    color::FG_STRONG,
                ));
            d.child(fade).child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(m::BELOW_BOTTOM))
                    .flex()
                    .justify_center()
                    .child(pill),
            )
        })
}

/// The voice header's topic: how many people are in the call once joined, else "voice channel". As the sidebar's number,
/// a person on two devices counts once (until the voice room they counted twice, as in the web client).
fn stage_topic(state: &AppState, channel: ChannelId) -> String {
    if joined(state, channel) {
        tf(
            "voice.count",
            &[("n", count(state, channel).to_string().as_str())],
        )
    } else {
        t("voice.header.idle").to_owned()
    }
}

/// The stage of a voice channel, which takes over the conversation area: its title bar, the tiles (a grid, or the
/// focused stream over a strip of the others) and the call controls. `None` for any other channel.
pub fn stage(channel: &Channel, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if channel.kind != 1 {
        return None;
    }
    let w = wid(window);
    if let Some(page) = afk_stage(channel, w, cx) {
        return Some(page);
    }
    if ui_of(w, cx)?.tiles_focus.is_none() {
        let handles = (cx.focus_handle(), cx.focus_handle());
        let ui = ui_mut(w, cx);
        ui.tiles_focus = Some(handles.0);
        ui.strip_focus = Some(handles.1);
    }
    if ui_of(w, cx)?.add_sound_focus.is_none() {
        let handle = cx.focus_handle().tab_stop(true);
        ui_mut(w, cx).add_sound_focus = Some(handle);
    }
    watch_focus_handles(window, cx);
    // Add sound notes where it is as it is drawn again.
    ui_mut(w, cx).add_sound_at = None;
    let images = refresh_images(window, cx);
    let viewport_w = window.viewport_size().width;
    let anchor = ui_of(w, cx)?.share_anchor.get();
    let menu = your_share::popover(w, YourShareAt::Bar, anchor, viewport_w, cx);
    let sound = screen_sound_of(w, cx);
    let own_hint = own_sound_hint(w, cx).zip(ui_of(w, cx).and_then(|u| u.add_sound_focus.clone()));
    let person_menu = menu::person_menu(w, channel, menu::Origin::Stage, cx);
    let profile_card = menu::profile_card(w, channel, window, cx);
    let values = client_of(w, cx).map(|c| c.voice_prefs().values());
    // A tile shown full screen whose stream is gone (or a stage that is not the call's) goes back, and the window with it.
    if let Some(k) = fullscreen_tile(w, cx) {
        let here = ui_of(w, cx).is_some_and(|u| {
            u.state.voice.call.channel == Some(channel.id)
                && !media_hidden(&u.state, channel.id)
                && tiles(&u.state, channel.id).contains(&k)
        });
        if !here {
            exit_tile_fullscreen(w, cx);
        }
    }
    let fading_meters = {
        let state = ui_of(w, cx)?.state.clone();
        let speaking = tiles(&state, channel.id)
            .iter()
            .filter(|k| !k.screen && shows_speaking(&state, channel.id, k.device))
            .map(|k| k.device)
            .collect();
        settle_meters(w, speaking, window, cx)
    };
    // Task 36c: which tiles are entering (CallStage.css:56-62, 82); the stage asks for frames while any is.
    let enter = {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        let (state, focused) = {
            let u = ui_of(w, cx)?;
            (u.state.clone(), u.focused.clone())
        };
        let keys = tiles(&state, channel.id);
        let hidden = media_hidden(&state, channel.id);
        let focused = focused
            .filter(|k| !hidden && keys.contains(k))
            .filter(|_| keys.len() > 1);
        let in_call = state.voice.call.phase != CallPhase::Idle
            && state.voice.call.channel == Some(channel.id);
        ui_mut(w, cx).enter_stage(
            &keys,
            focused.as_ref(),
            in_call && !keys.is_empty(),
            now,
            reduced,
        )
    };
    if enter.running {
        window.request_animation_frame();
    }
    let (stage_w, body_h) = stage_room(w, window, cx);
    settle_selection(w, channel, (stage_w, body_h), window, cx);
    let ui = ui_of(w, cx)?;
    let bounds = ui.menu.bounds.clone();
    let state = ui.state.clone();
    let keys = tiles(&state, channel.id);
    // CallStage.tsx `focusedHere`: a pause or a block clears the focus.
    let hidden = media_hidden(&state, channel.id);
    let focused = ui.focused.clone().filter(|k| !hidden && keys.contains(k));
    let selected = ui.selected.min(keys.len().saturating_sub(1));
    let strip_scroll = ui.strip_scroll.clone();
    // VoiceView.tsx `Stage`: a channel this device's call is not in (nor joining) shows the preview, no tiles and no bar.
    let in_call =
        state.voice.call.phase != CallPhase::Idle && state.voice.call.channel == Some(channel.id);
    let grid_scroll = ui.grid_scroll.clone();
    let fit = grid::fit_grid(stage_w, body_h, keys.len());
    let focused_at = focused_at(&state, focused.as_ref(), &keys);
    // The tiles' tab stop, and in the focus layout the strip's.
    let stop_of = |i: usize| {
        let stop = match focused_at {
            Some(at) => i == at || i == strip_stop(ui.strip_at, at, keys.len()),
            None => i == selected,
        };
        let focus = ui.tile_focus(&keys, i).filter(|_| stop)?;
        Some(TileStop {
            focus,
            index: i,
            n: keys.len(),
            cols: fit.cols,
            main: focused_at,
        })
    };
    let focused_fit = grid::fit_focused(stage_w, body_h, window.scale_factor());
    let size_of = |i: usize| match focused_at {
        Some(at) if at == i => (focused_fit.w, focused_fit.h),
        Some(_) => (m::FILM_TILE_W, focused_fit.strip_h),
        None => (fit.tile_w, fit.tile_h),
    };
    let tile_views: Vec<AnyElement> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            tile(
                &state,
                channel,
                k,
                (stop_of(i), focused.as_ref(), false, size_of(i)),
                &images,
                (values.as_ref(), &bounds),
                (silent(&state, k, &sound), own_hint.clone()),
                (&fading_meters, wid(window), cx),
            )
        })
        .collect();
    // The tile shown full screen fills the window over everything else (CallTile.tsx `requestFullscreen` on the tile);
    // Escape gives the stage back.
    let full_view = ui.fullscreen.as_ref().map(|f| {
        let k = f.key.clone();
        let view = tile(
            &state,
            channel,
            &k,
            (None, Some(&k), true, {
                let size = window.viewport_size();
                (size.width.into(), size.height.into())
            }),
            &images,
            (values.as_ref(), &bounds),
            (silent(&state, &k, &sound), own_hint.clone()),
            (&fading_meters, wid(window), cx),
        );
        let size = window.viewport_size();
        deferred(
            anchored().position(gpui::Point::default()).child(
                div()
                    .id("voice-tile-fullscreen-view")
                    .a11y(Role::Region, name_of(&state, Some(channel), k.user))
                    .track_focus(&f.focus)
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::black())
                    .occlude()
                    .on_key_down(|e: &gpui::KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            exit_tile_fullscreen(wid(window), cx);
                        }
                    })
                    // Seasonal effects: nothing under the full-screen tile holds snow.
                    .child(dilla_desktop_ui::ledge::occluder(
                        menu::layer::FULL_SCREEN_VIEW,
                    ))
                    .child(view),
            ),
        )
        .with_priority(menu::layer::FULL_SCREEN_VIEW)
        .into_any_element()
    });
    let body = if !in_call {
        preview(wid(window), &state, channel, cx)
    } else if keys.is_empty() {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(line(
                t("voice.empty"),
                text::UI,
                line_height(text::UI, 1.3),
                color::FG_2,
            ))
            .into_any_element()
    } else if let Some(at) = focused_at {
        // CallStage.tsx `focusedLayout`: the focus layout needs another tile; a lone focused tile keeps its grid place
        // (and its focused caption, face and tools).
        let mut views = tile_views;
        let mut ages = enter.tiles.clone();
        let main = views.remove(at);
        ages.remove(at);
        // CallStage.css:82: the focused tile's face rises in (`d-up` over `--duration-focus-in`) when it takes the focus; its
        // wrapper has no entrance (`animation-name: none`), and the filmstrip's tiles keep theirs.
        let main_box = div()
            .flex_none()
            .w(px(focused_fit.w))
            .h(px(focused_fit.h))
            .child(main);
        let main_box = match enter.focus {
            Some(age) => dilla_desktop_ui::motion::rise_style(
                main_box,
                age,
                std::time::Duration::ZERO,
                dilla_desktop_ui::tokens::motion::FOCUS_IN,
                dilla_desktop_ui::tokens::motion::EASE_OUT,
            ),
            None => main_box,
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(m::TILE_GAP))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pt(px(focused_fit.top))
                    .flex()
                    .items_start()
                    .justify_center()
                    .child(main_box),
            )
            // CallStage.css:64-71: the film strip, its 188px tiles together and centred, scrolls sideways when they
            // overflow; it bleeds one gap past each side of the stage body, and its row starts a gap in. The holder is the
            // body's width and adds nothing to the stage's own width (a 0 width with a 100 % minimum), so the strip's tiles
            // never widen the stage past the window.
            .child(div().flex_none().w_0().min_w_full().flex().child({
                // The tiles' holders are the scroll container's own children, which GPUI measures to scroll one into
                // view ([`reveal_selected`]). Each holder carries the gap after its tile (the first also the gap before it), so a tile revealed at either
                // end stops one gap short of it; the first and last holder's auto margins centre them
                // while they fit and leave them scrollable from the start when they do not.
                let count = views.len();
                div()
                    .id("voice-film-strip")
                    .a11y(Role::Group, t("callStage.otherTiles"))
                    .debug_selector(|| "voice-film-strip".into())
                    .track_scroll(&strip_scroll)
                    .flex_1()
                    .min_w_0()
                    .mx(px(-m::TILE_GAP))
                    .my(px(-m::RING_ROOM))
                    .py(px(m::RING_ROOM))
                    .flex()
                    .overflow_x_scroll()
                    .children(
                        views
                            .into_iter()
                            .zip(ages)
                            .enumerate()
                            .map(|(i, (v, age))| {
                                div()
                                    .flex_none()
                                    .pr(px(m::TILE_GAP))
                                    .when(i == 0, |d| d.pl(px(m::TILE_GAP)).ml_auto())
                                    .when(i + 1 == count, |d| d.mr_auto())
                                    .child(stage_tile_enter(
                                        div()
                                            .debug_selector(move || format!("voice-strip-tile-{i}"))
                                            .flex_none()
                                            .w(px(m::FILM_TILE_W))
                                            .h(px(focused_fit.strip_h))
                                            .child(v),
                                        age,
                                    ))
                            }),
                    )
            }))
            .into_any_element()
    } else {
        let tiles = tile_views
            .into_iter()
            .zip(enter.tiles.clone())
            .map(|(v, age)| {
                let tile = div()
                    .flex_none()
                    .w(px(fit.tile_w))
                    .h(px(fit.tile_h))
                    .child(v);
                stage_tile_enter(tile, age)
            })
            .collect();
        if std::mem::take(&mut ui_mut(w, cx).grid_reveal) {
            let from = -f32::from(grid_scroll.offset().y);
            let y = grid::reveal(&fit, keys.len(), selected, from, body_h);
            grid_scroll.set_offset(gpui::point(gpui::Pixels::ZERO, px(-y)));
        }
        grid_rows(tiles, &fit, &grid_scroll, body_h).into_any_element()
    };
    let body = div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(body)
        .child(body_probe(w));
    ui_mut(w, cx).grid_fit = (in_call && focused_at.is_none() && !keys.is_empty()).then_some(fit);
    let end = ui_mut(w, cx).title_end.take();
    let topic = stage_topic(&state, channel.id);
    let title = stage_title(channel, IconName::Volume2, topic, end);
    let step = bar_step_now(w, stage_w, cx);
    let place = grid::bar_shows_place(stage_w);
    let share_control = share_control(w, step, window, cx);
    let switches = own_switches(w, &state, cx);
    let stage = div()
        .id("voice-stage")
        .landmark(Role::Region, channel.name.clone())
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(color::BG)
        .on_key_down(|e, window, cx| {
            if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                stage_escape(window, cx);
            }
        })
        .child(title)
        // CallStage.tsx's one notice region: the stage notice, else the media notice.
        .child(ring_notice(&state, channel).unwrap_or_else(|| notice(&state)))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(m::STAGE_GAP))
                .p(px(m::STAGE_PAD))
                // CallStage.tsx's body: the now-playing bar first (`{nowPlaying ?? null}{body}`), under the notice region.
                .children(
                    in_call
                        .then(|| {
                            crate::screens::bot_admin::player::stage_bar(channel.id, window, cx)
                        })
                        .flatten(),
                )
                .child(body),
        )
        .when(in_call, |d| {
            d.child(call_bar(
                &state,
                switches,
                channel,
                (step, place),
                share_control,
            ))
        })
        .children(menu)
        .children(person_menu)
        .children(profile_card)
        .children(full_view);
    Some(tracked("voice-stage-root", stage).into_any_element())
}

/// A stage tile's box entering with `d-up` over `--duration-enter` on `--ease-out` (CallStage.css:56), `age` into it.
fn stage_tile_enter(tile: Div, age: Option<(std::time::Duration, std::time::Duration)>) -> Div {
    match age {
        Some((age, delay)) => dilla_desktop_ui::motion::rise_style(
            tile,
            age,
            delay,
            dilla_desktop_ui::tokens::motion::ENTER,
            dilla_desktop_ui::tokens::motion::EASE_OUT,
        ),
        None => tile,
    }
}

/// The film strip's index of the tile at `selected` among the stage's keys. The strip holds every tile but the focused
/// (main) one, so the main tile has none and the tiles after it sit one place earlier.
fn strip_index(selected: usize, focused_at: Option<usize>) -> Option<usize> {
    match focused_at {
        Some(at) if selected == at => None,
        Some(at) if selected > at => Some(selected - 1),
        _ => Some(selected),
    }
}

/// Scrolls the film strip, or the grid at its next draw, just enough to show the selected tile (no centring).
/// Selecting the main tile, which is not in the strip, scrolls nothing.
fn reveal_selected(ui: &mut VoiceUi) {
    let Some(channel) = ui.state.voice.call.channel else {
        return;
    };
    let keys = tiles(&ui.state, channel);
    let selected = ui.selected.min(keys.len().saturating_sub(1));
    // The same test the stage draws its strip by: a focused, shown tile and another one beside it.
    let Some(focused) = ui
        .focused
        .as_ref()
        .filter(|k| keys.len() > 1 && !media_hidden(&ui.state, channel) && keys.contains(k))
    else {
        ui.grid_reveal = true;
        return;
    };
    let focused_at = keys.iter().position(|k| k == focused);
    if let Some(i) = strip_index(selected, focused_at) {
        ui.strip_scroll.scroll_to_item(i);
    }
}

/// The focused tile's place among `keys`, when the stage draws the focus layout: it needs another tile, and media shown.
fn focused_at(state: &AppState, focused: Option<&TileKey>, keys: &[TileKey]) -> Option<usize> {
    let channel = state.voice.call.channel?;
    if keys.len() < 2 || media_hidden(state, channel) {
        return None;
    }
    let focused = focused?;
    keys.iter().position(|k| k == focused)
}

/// The strip's tab stop: the tile it was last on, the last one when that is gone from the end, else its first.
fn strip_stop(last: usize, main: usize, n: usize) -> usize {
    let end = n.saturating_sub(1);
    if last > end {
        end - usize::from(main == end)
    } else if last != main {
        last
    } else {
        usize::from(main == 0)
    }
}

/// A tile that is a tab stop, and its place for the arrows.
struct TileStop {
    focus: FocusHandle,
    index: usize,
    n: usize,
    cols: usize,
    /// The main tile's place in the focus layout.
    main: Option<usize>,
}

impl TileStop {
    /// The tile `key` goes to. In the film strip the keys pass over the main tile, a stop of its own; from that one Left
    /// and Right go into the strip.
    fn next(&self, key: &str) -> Option<usize> {
        let Some(main) = self.main else {
            return tile_name::step(self.index, self.n, self.cols, key);
        };
        let Some(from) = strip_index(self.index, self.main) else {
            return tile_name::step(self.index, self.n, 0, key);
        };
        let to = tile_name::step(from, self.n - 1, 0, key)?;
        Some(to + usize::from(to >= main))
    }
}

/// What a tile's place on the screen follows from: its place among `n`, the main tile's, and the stage's room.
#[derive(Clone, Copy, PartialEq)]
struct Placed {
    at: usize,
    n: usize,
    main: Option<usize>,
    room: (f32, f32),
}

/// Before a draw: the selection is the tile that has the focus, a focus whose tile moved to another place goes with it,
/// and the keyboard's tile, when it moved, is brought into view. One that did not is left where the wheel put it.
fn settle_selection(
    w: WindowId,
    channel: &Channel,
    room: (f32, f32),
    window: &mut Window,
    cx: &mut App,
) {
    let Some(ui) = ui_of(w, cx) else { return };
    if ui.fullscreen.is_some() || ui.state.voice.call.channel != Some(channel.id) {
        return;
    }
    let keys = tiles(&ui.state, channel.id);
    let (Some(on_tile), Some(on_strip)) = (ui.tiles_focus.clone(), ui.strip_focus.clone()) else {
        return;
    };
    if keys.is_empty() {
        return;
    }
    let on = (on_tile.is_focused(window), on_strip.is_focused(window));
    let main = focused_at(&ui.state, ui.focused.as_ref(), &keys);
    let stood_on = ui.stood_on.as_ref().and_then(|(tile, strip)| {
        let key = if on.0 { tile } else { strip };
        keys.iter().position(|k| Some(k) == key.as_ref())
    });
    let at = match (stood_on.filter(|_| on.0 || on.1), main) {
        (Some(at), _) => at,
        (None, Some(main)) if on.0 || ui.tiles_take_focus => main,
        (None, Some(main)) if on.1 => strip_stop(ui.strip_at, main, keys.len()),
        (None, _) => ui.selected.min(keys.len() - 1),
    };
    let ui = ui_mut(w, cx);
    ui.stood_on = None;
    ui.select(at);
    let take = std::mem::take(&mut ui.tiles_take_focus);
    let holds = on.0 || on.1 || take;
    let placed = holds.then_some(Placed {
        at,
        n: keys.len(),
        main,
        room,
    });
    if ui.placed.moved(placed, window.last_input_was_keyboard()) {
        reveal_selected(ui);
    }
    let focus = ui.tile_focus(&keys, at).filter(|_| holds);
    if let Some(focus) = focus.filter(|f| !f.is_focused(window)) {
        window.focus(&focus, cx);
    }
}

/// Escape on the stage: "Your share" closes, and a focused tile goes back to the grid, which keeps the focus on the tile
/// it was on. A focus elsewhere on the stage (the call bar) stays where it is.
fn stage_escape(window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else { return };
    // Grid, full screen and Add sound are the focused tile's own.
    let on_tile = ui.tiles_focus.clone();
    let on_tile = on_tile.filter(|f| f.contains_focused(window, cx) && !f.is_focused(window));
    let channel = ui.state.voice.call.channel;
    let ui = ui_mut(w, cx);
    ui.your_share = None;
    ui.stood_on = None;
    if let Some(gone) = ui.focused.take() {
        // Back to the grid is the person's choice too; an Escape that only closes "Your share" is none.
        ui.user_focused = true;
        let keys = channel.map(|ch| tiles(&ui.state, ch)).unwrap_or_default();
        if on_tile.is_some() {
            ui.selected = keys.iter().position(|k| *k == gone).unwrap_or(ui.selected);
        }
        reveal_selected(ui);
        if let Some(on_tile) = on_tile {
            window.focus(&on_tile, cx);
        }
    }
    window.refresh();
    crate::screens::effects::wake(w, cx);
}

/// A key on a tile: the arrows, Home and End move the selection and the focus with it; Enter and Space give the tile the
/// stage, and again the grid; Shift+F10 and the Menu key open the person menu under it. Handled keys stop here, so that
/// the key-up is no click on the tile (the vendored GPUI's activation).
fn tile_key(
    e: &gpui::KeyDownEvent,
    key: &TileKey,
    at: &TileStop,
    window: &mut Window,
    cx: &mut App,
) {
    let k = &e.keystroke;
    let w = wid(window);
    if !at.focus.is_focused(window) || ui_of(w, cx).is_none() {
        return;
    }
    if dilla_desktop_ui::components::action_menu::opens_context_menu(k) {
        cx.stop_propagation();
        menu::open_from_key(w, key.clone(), cx);
    } else if k.modifiers.modified() {
        return;
    } else if matches!(k.key.as_str(), "enter" | "space") {
        cx.stop_propagation();
        if !e.is_held {
            focus_or_grid(key, window, cx);
        }
    } else if let Some(next) = at.next(&k.key) {
        cx.stop_propagation();
        let ui = ui_mut(w, cx);
        let keys = ui.state.voice.call.channel;
        let keys = keys.map(|ch| tiles(&ui.state, ch)).unwrap_or_default();
        let handle = ui.tile_focus(&keys, next);
        ui.stood_on = None;
        ui.select(next);
        reveal_selected(ui);
        if let Some(handle) = handle {
            window.focus(&handle, cx);
        }
    }
    window.refresh();
    crate::screens::effects::wake(w, cx);
}

/// `key` takes the stage, or gives it back to the grid when it has it. The keyboard's focus stays on the tile.
fn focus_or_grid(key: &TileKey, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    if ui_of(w, cx).is_none() {
        return;
    }
    let ui = ui_mut(w, cx);
    let keys = ui.state.voice.call.channel;
    let keys = keys.map(|ch| tiles(&ui.state, ch)).unwrap_or_default();
    if let Some(at) = keys.iter().position(|k| k == key) {
        ui.selected = at;
    }
    ui.stood_on = None;
    ui.user_focused = true;
    ui.focused = if ui.focused.as_ref() == Some(key) {
        None
    } else {
        Some(key.clone())
    };
    // The tile that takes the stage is not in the strip: this scrolls the grid alone.
    reveal_selected(ui);
    let focus = ui.tiles_focus.clone();
    if let Some(focus) = focus {
        window.focus(&focus, cx);
    }
    window.refresh();
    crate::screens::effects::wake(w, cx);
}

/// This device's id on the stage: the room's own row when it lists one, else the account's (as [`tiles`] keys the own
/// tiles).
fn own_device(state: &AppState) -> Option<DeviceId> {
    state
        .voice
        .call
        .channel
        .and_then(|c| {
            state
                .voice
                .participants(c)
                .iter()
                .find(|p| p.own)
                .map(|p| p.device_id)
        })
        .or(state.account.device_id)
}

/// The stage's frames: every remote stream's, and what this device sends under its own id, the own tiles' self-view
/// (session.ts `localCamera` / `localScreen`: a local view, never a received stream).
fn stage_videos(
    state: &AppState,
    remote: HashMap<StreamKey, frames::VideoImage>,
    local: HashMap<ShareKind, frames::VideoImage>,
) -> HashMap<StreamKey, frames::VideoImage> {
    let Some(own) = own_device(state).map(|d| d.hex()) else {
        return remote;
    };
    let mut videos = remote;
    for (kind, frame) in local {
        videos.insert(
            StreamKey {
                device: own.clone(),
                kind,
            },
            frame,
        );
    }
    videos
}

type TileImages = HashMap<StreamKey, Arc<RenderImage>>;
/// What a tile draws in its picture's corner (a share's badge, the own tile's codec), drawn with the picture.
type TileCorner = Rc<dyn Fn(&App) -> Option<AnyElement>>;
type TileBounds = Rc<std::cell::RefCell<HashMap<TileKey, gpui::Bounds<gpui::Pixels>>>>;

/// CallTile.tsx `voiceStateWords`'s stream state word: "connecting" with the dashed pending dot, "not heard yet" with
/// a "?", "unverified stream" with a "!". A person who says they are muted or deafened and sends no camera or screen is
/// not expected to send a frame, so a not-heard tile of theirs shows the muted glyph alone (`silentByChoice`). `None`
/// for an `ok` tile.
/// What the stream state says, as `(glyph, copy key)`: `None` for no word (an `ok` tile, or a not-heard one whose person is
/// silent by choice); the glyph `None` is the dashed pending dot.
fn state_word_text(
    tile_state: TileState,
    silent_by_choice: bool,
) -> Option<(Option<&'static str>, &'static str)> {
    match tile_state {
        TileState::Ok => None,
        TileState::Connecting => Some((None, "voice.state.connecting")),
        TileState::NotHeard if silent_by_choice => None,
        TileState::NotHeard => Some((Some("?"), "voice.state.notHeard")),
        TileState::Unverified => Some((Some("!"), "voice.state.unverified")),
    }
}

/// CallTile.tsx `silentByChoice`: a person who says they are muted or deafened, and sends no camera or screen, is not
/// expected to send a frame. Jonas 2026-12-18: neither is a playback-only Bot while it plays nothing (`idle_bot`), so its
/// idle tile says no "not heard yet" either; while it plays, an unheard Bot is warned about as anyone is.
fn silent_by_choice(muted: bool, idle_bot: bool, sends_video: bool) -> bool {
    (muted || idle_bot) && !sends_video
}

/// Whether the music Bot of `channel` plays now: the player's snapshot (the one the now-playing bar reads) has a track
/// and is not paused.
fn music_plays(state: &AppState, channel: ChannelId) -> bool {
    matches!(
        state.bot_admin.music.get(&channel),
        Some(dilla_client::state::bot_admin::MusicState::Available(s)) if s.track.is_some() && !s.paused
    )
}

fn state_word(
    id: String,
    tile_state: TileState,
    silent_by_choice: bool,
    glyph_alone: bool,
    size: gpui::Pixels,
    height: f32,
) -> Option<AnyElement> {
    let (glyph, text_key) = state_word_text(tile_state, silent_by_choice)?;
    let tone = if tile_state == TileState::Unverified {
        color::WARN
    } else {
        color::FG_2
    };
    let glyph = match glyph {
        Some(g) => line(g.to_owned(), size, height, tone).into_any_element(),
        None => dilla_desktop_ui::components::state_dot::StateDot::new(
            ElementId::Name(format!("{id}-dot").into()),
            dilla_desktop_ui::components::state_dot::StateDotTone::Pending,
        )
        .into_any_element(),
    };
    let selector = id.clone();
    Some(
        div()
            .id(ElementId::Name(id.into()))
            .debug_selector(move || selector.clone())
            // Whole while the name can give way; then the word is cut with an ellipsis, and its glyph stays.
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(m::STATE_WORD_GAP))
            .child(div().flex_none().child(glyph))
            .map(|d| {
                if glyph_alone {
                    // The tile's name says the words to a reader.
                    return d
                        .flex_none()
                        .tooltip(dilla_desktop_ui::components::tooltip::tooltip(
                            t(text_key),
                            &[],
                        ));
                }
                d.child(
                    div().min_w_0().child(
                        line(t(text_key), size, height, tone)
                            .weight(font::WEIGHT_BODY)
                            .ellipsis(),
                    ),
                )
            })
            .into_any_element(),
    )
}

/// A tile's live meter: the three `--ok` bars, bouncing (the equaliser's helper).
fn meter(device: &DeviceId, cx: &App) -> gpui::Div {
    div().flex_none().child(dilla_desktop_ui::motion::equaliser(
        format!("voice-tile-meter-{}", device.hex()),
        m::METER_H,
        cx,
    ))
}

/// The room a tile's meter takes, drawn nothing: a silent tile's, and a speaking one's in place while the video layer
/// draws its meter.
fn meter_room() -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_end()
        .gap(px(m::METER_GAP))
        .h(px(m::METER_H))
        .invisible()
        .children((0..3).map(|_| div().w(px(m::METER_W)).h(px(m::METER_H)).bg(color::OK)))
        .into_any_element()
}

/// A tile's meter while its person speaks (it fades in as the web's meter does, `opacity: 0` to 1 over
/// `--duration-fast`, while it bounces) or, `fading`, once they went quiet (it fades out while it still bounces, then the
/// next draw leaves its room empty).
fn bouncing(device: &DeviceId, fading: bool, cx: &App) -> AnyElement {
    if fading {
        dilla_desktop_ui::motion::transition_out(
            meter(device, cx),
            format!("voice-tile-meter-out-{}", device.hex()),
            dilla_desktop_ui::tokens::motion::FAST,
            cx,
        )
    } else {
        dilla_desktop_ui::motion::transition_in(
            meter(device, cx),
            format!("voice-tile-meter-in-{}", device.hex()),
            dilla_desktop_ui::tokens::motion::FAST,
            cx,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn tile(
    state: &AppState,
    channel: &Channel,
    k: &TileKey,
    (stop, focused, full, (tile_w, tile_h)): (Option<TileStop>, Option<&TileKey>, bool, (f32, f32)),
    images: &TileImages,
    (values, bounds): (
        Option<&dilla_client::features::voice_prefs::values::VoiceValues>,
        &TileBounds,
    ),
    (silent, hint): (bool, Option<(SoundHint, FocusHandle)>),
    (meters_fading, win, cx): (&std::collections::HashSet<DeviceId>, WindowId, &App),
) -> AnyElement {
    let p = state
        .voice
        .participants(channel.id)
        .iter()
        .find(|p| p.device_id == k.device);
    let name = name_of(state, Some(channel), k.user);
    let speaking = !k.screen && shows_speaking(state, channel.id, k.device);
    let stream = StreamKey {
        device: k.device.hex(),
        kind: if k.screen {
            ShareKind::Screen
        } else {
            ShareKind::Camera
        },
    };
    // A tile that is not `ok` shows no media: unverified frames are never shown (session.ts `show`).
    let tile_state = if k.screen {
        TileState::Ok
    } else {
        tile_state(state, channel.id, k.device)
    };
    let video = images
        .get(&stream)
        .cloned()
        .filter(|_| shows_media(state, channel.id, tile_state));
    let has_media = video.is_some();
    let own = p.is_some_and(|p| p.own);
    // VoiceView.tsx `withTileStats`: a screen says its frames (here its quality badge, share quality badge Task 2,
    // drawn with its picture); the own person tile what its microphone sends (this client's capture is always Opus at
    // 48 kHz: `dilla_media`), once the call is up. Another person's camera says nothing.
    // VoiceView.tsx: no stats are read while the call is paused (`useTileStats(.., !paused)` gives `null`,
    // tile-stats.ts :17), so `withTileStats` leaves even the own tile's codec off.
    let codec = (own
        && !k.screen
        && tile_w >= m::STAT_FROM_W
        && !media_hidden(state, channel.id)
        && state.voice.call.phase == CallPhase::In)
        .then(|| {
            tf(
                "callStage.stat.codec",
                &[("codec", OWN_CODEC.0), ("khz", OWN_CODEC.1)],
            )
        });
    // Signal §5.6: the own tile is "{name} (you)", a share "{name} · screen" with the LIVE tag.
    let (title, live) = tile_caption(state, channel, k);
    // #37: your own share that sends no sound says so after "Your screen", with Add sound.
    let own_share = k.screen && own_device(state) == Some(k.device);
    // A share tile's accessible name says its quality badge ("Ada’s screen, 1080p 60 frames per second"), as of this
    // draw: the badge itself is drawn by the window's video layer and is no node of its own.
    // Share quality badge Task 3: who watches the share (as the stage shows it), counted in its name too.
    let watchers = if k.screen {
        shown_watchers(win, k.device, cx)
    } else {
        Vec::new()
    };
    let screen_name = k.screen.then(|| {
        let screen = if own_share {
            t("callStage.screenYours").to_owned()
        } else {
            tf("stage.screen", &[("name", &name)])
        };
        watching_name(badge::tile_name(screen, win, &stream, cx), watchers.len())
    });
    let hint = hint.filter(|_| own_share);
    // The no-sound glyph is another person's share's (`silent`); your own share says it with the hint.
    let silent = silent && !own_share;
    // Your own are your switches as you last pressed them; the call's list says the same a moment later.
    let (muted, deafened) = if own && !k.screen {
        let own = own_switches(win, state, cx);
        (own.muted || own.deafened, own.deafened)
    } else {
        (
            p.is_some_and(|p| p.muted() || p.deafened()),
            p.is_some_and(VoiceParticipant::deafened),
        )
    };
    // Jonas 2026-12-18: a Bot (playback only) is drawn as the sidebar draws it, with its face and its tag.
    let bot = !k.screen && is_bot(state, Some(channel), k.user);
    // Task 14: a moderator's server mute or deafen has its own marker on the person's tile, which takes the place of the
    // person's own glyph it covers (a deafen covers both).
    let mod_bits = if k.screen {
        0
    } else {
        dilla_client::features::voice_moderation::moderated(state, channel.community_id, k.user)
    };
    let marks = PersonMarks {
        speaking,
        live,
        ..marks_of(muted, deafened, mod_bits)
    };
    let by_choice = silent_by_choice(
        muted,
        bot && !music_plays(state, channel.id),
        p.is_some_and(|p| p.video() || p.screen()),
    );
    let said = screen_name.unwrap_or_else(|| {
        tile_name::tile_name(&tile_name::TileSaid {
            name: &title,
            marks,
            playback_only: bot,
            trust: state_word_text(tile_state, by_choice).map(|(_, word)| t(word)),
        })
    });
    // CallTile.tsx: another person's tile says their volume while it is not 100 (the own tile and a screen have none).
    let volume = values
        .filter(|_| !own && !k.screen)
        .map(|v| menu::volume_of(v, k.user, false))
        .filter(|v| *v != 100);
    // T15: a blocked person's tile says so, with a chip that mutes them for you (they are still heard until it is pressed).
    let blocked = !own && !k.screen && dilla_client::features::blocks::is_blocked(state, k.user);
    let is_focused = focused == Some(k);
    let face = if focused.is_some() && !is_focused {
        AvatarSize::Confirm
    } else if is_focused && tile_h >= m::FOCUSED_FACE_FULL_FROM_H {
        AvatarSize::StageFocused
    } else if is_focused || tile_w >= m::FACE_FULL_FROM_W {
        AvatarSize::Stage
    } else {
        AvatarSize::StageSmall
    };
    // The web draws the tile's edge as an inset shadow, which moves nothing; here it is a border, inside which absolute
    // children are placed, so their insets are counted from the tile's outer edge.
    let (edge, edge_color) = tile_edge(speaking);
    // With the window's video layer the picture and the meter are the layer's; the full-screen view is itself drawn
    // deferred (`FULL_SCREEN_VIEW`), so its tile's picture and meter go to the layer's late pass at that priority, and
    // what sits over them is drawn deferred at it too.
    let layered = layer::active(win, cx);
    let over = if full { layer::late::FULL_SCREEN } else { 0 };
    // `.d-call-stage__tile[data-focused] .d-call-tile__stat`: the focused tile's stat sits 10px over its bottom right in
    // 10px, under the tools.
    let stat_chip = move |stat: String| {
        let at = div().absolute();
        let at = if is_focused {
            at.bottom(px(m::TOOLS_INSET - edge))
                .right(px(m::TOOLS_INSET - edge))
        } else {
            at.top(px(m::STAT_TOP - edge))
                .right(px(m::STAT_RIGHT - edge))
        };
        let size = if is_focused { text::MICRO } else { text::CHIP };
        at.child(line(
            stat,
            size,
            dilla_desktop_ui::text::root_line_height(size),
            color::FG_3,
        ))
        .into_any_element()
    };
    // Share quality badge Task 2: a share's badge, in the caption's chip, in the corner the stat had: the top right, 8px
    // in as the caption is; the focused tile's bottom right, under its tools, 10px in as they are. Task 3: the watch
    // count sits at the row's outer end (drawn over the picture by the shell); the layer leaves its room beside the badge.
    let badge_id = format!("voice-tile-{}-screen-badge", k.device.hex());
    let watch_room = watchers.len();
    let badge_at = move |text: String| {
        // The row spans the tile inside its insets, the badge at its right end: in a narrow tile the badge is cut there.
        let at = div().absolute().flex().justify_end();
        let (at, look) = if is_focused {
            (
                at.bottom(px(m::TOOLS_INSET - edge))
                    .right(px(m::TOOLS_INSET - edge))
                    .left(px(m::TOOLS_INSET - edge)),
                BadgeLook::Focused,
            )
        } else {
            (
                at.top(px(m::CAPTION_INSET - edge))
                    .right(px(m::CAPTION_INSET - edge))
                    .left(px(m::CAPTION_INSET - edge)),
                BadgeLook::Tile,
            )
        };
        at.child(watch_row(
            ShareBadgePill::new(badge_id.clone(), text, look),
            watch_room,
            look,
        ))
        .into_any_element()
    };
    let (watch_look, watch_top, watch_inset) = if is_focused {
        (BadgeLook::Focused, false, m::TOOLS_INSET - edge)
    } else {
        (BadgeLook::Tile, true, m::CAPTION_INSET - edge)
    };
    let watch = watch_pill(
        state,
        Some(channel),
        (
            k.device,
            &format!("voice-tile-{}-screen", k.device.hex()),
            true,
        ),
        &watchers,
        (
            watch_look,
            watch_top,
            watch_inset,
            if full {
                layer::late::FULL_SCREEN + 1
            } else {
                2
            },
        ),
        win,
        cx,
    );
    // With the window's video layer, what sits in a picture's corner (a share's badge, which changes once a second at
    // most, and the own tile's codec) is drawn with the picture, by the layer: neither a frame nor a badge change redraws
    // the stage. A share's badge is drawn with its picture in place too (no badge without a picture).
    let layer_stat = layered && video.is_some();
    let stat = codec.clone().filter(|_| !layer_stat);
    let corner: TileCorner = if k.screen {
        let key = stream.clone();
        Rc::new(move |cx: &App| badge::of(win, &key, cx).map(&badge_at))
    } else {
        let codec = codec.clone().filter(|_| layer_stat);
        Rc::new(move |_: &App| codec.clone().map(stat_chip))
    };
    let media = match video {
        Some(image) => {
            let selector = format!(
                "voice-tile-{}{}-media",
                k.device.hex(),
                if k.screen { "-screen" } else { "" }
            );
            div()
                .debug_selector(move || selector.clone())
                .size_full()
                // The window's video layer draws it (fix round 2: a frame redraws the picture alone).
                .child(
                    layer::slot(
                        stream.clone(),
                        Some(channel.id),
                        image,
                        Rc::new(move |i, cx: &App| {
                            div()
                                .size_full()
                                .relative()
                                .child(stage_video(i, edge))
                                .children(corner(cx))
                                .into_any_element()
                        }),
                    )
                    .late_at(full.then_some(layer::late::FULL_SCREEN)),
                )
                .into_any_element()
        }
        None if k.screen => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(line(
                t("voice.state.screen"),
                text::MICRO,
                14.0,
                color::FG_4,
            ))
            .into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex_none()
                    .debug_selector({
                        let selector = format!("voice-tile-face-{}", k.device.hex());
                        move || selector.clone()
                    })
                    .child(
                        // Jonas 2026-12-18: a Bot's face is the sidebar's (`avatar_shape`): the brand square, not the
                        // colour its name would pick.
                        Avatar::new(
                            ElementId::Name(format!("voice-tile-face-{}", k.device.hex()).into()),
                            name.clone(),
                        )
                        .size(face)
                        .shape(avatar_shape(bot))
                        .picture(crate::screens::avatars::person_picture(
                            win,
                            k.user,
                            bot,
                            FetchPriority::Call,
                            cx,
                        )),
                    ),
            )
            .into_any_element(),
    };
    // CallStage.css: the focused tile's caption is 24px over its top left (10px in), 8px in, on the tile scrim.
    let caption = if is_focused {
        div()
            .h(px(m::FOCUSED_CAPTION_H))
            .px(px(m::FOCUSED_CAPTION_PAD_X))
            .rounded(radius::MD)
            .bg(color::SCRIM_TILE)
    } else {
        div()
            .h(px(m::CAPTION_H))
            .px(px(m::CAPTION_CHIP_PAD_X))
            .rounded(radius::ROW)
            .bg(color::SCRIM_CAPTION)
    };
    let caption_inset = if is_focused {
        m::TOOLS_INSET
    } else {
        m::CAPTION_INSET
    } - edge;
    let place = move |d: Div| {
        if is_focused {
            d.top(px(caption_inset))
        } else {
            d.bottom(px(caption_inset))
        }
    };
    let caption_text = if is_focused { text::BTN } else { text::XS };
    let caption_id = format!("voice-tile-caption-{}", k.device.hex());
    // A stranger's stream has no name to make room for.
    let glyph_alone = tile_state == TileState::Unverified
        && tile_w < m::UNVERIFIED_WORDS_FROM_W
        && !title.is_empty();
    let caption = caption
        .debug_selector(move || caption_id)
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(m::CAPTION_GAP))
        // CallTile.tsx's stage caption: a share's LIVE tag (the prototype's, §5.6), the mute and deafen glyphs (both when
        // both, Jonas), the name, then the three-bar live meter (drawn while speaking; it holds its room otherwise).
        .children(person_marks(
            "voice-tile",
            &k.device.hex(),
            &marks,
            mark_label,
        ))
        // CallTile.tsx `noSound`: a remote screen that carries no sound says so (`--fg-2`, 12px).
        .when(silent, |d| {
            d.child(
                Icon::new(IconName::VolumeOff)
                    .size(px(m::GLYPH))
                    .color(color::FG_2),
            )
        })
        // The first to give way on a narrow tile, with an ellipsis; beside the hint, after the hint's words.
        .child(
            div()
                .debug_selector({
                    let selector = format!("voice-tile-name-{}", k.device.hex());
                    move || selector.clone()
                })
                .min_w_0()
                .flex_shrink(if hint.is_some() { 1.0 } else { NAME_SHRINK })
                .child(
                    line(
                        title,
                        caption_text,
                        dilla_desktop_ui::text::root_line_height(caption_text),
                        color::FG,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .ellipsis(),
                ),
        )
        // VoiceChannelRow.tsx's tag after a Bot's name, as its sidebar row has it (Jonas 2026-12-18).
        .when(bot, |d| {
            d.child(
                div()
                    .flex_none()
                    .debug_selector({
                        let selector = format!("voice-tile-playback-only-{}", k.device.hex());
                        move || selector.clone()
                    })
                    .child(dilla_desktop_ui::components::tag::Tag::new(
                        ElementId::Name(format!("voice-tile-tag-{}", k.device.hex()).into()),
                        dilla_desktop_ui::components::tag::TagKind::PlaybackOnly,
                    )),
            )
        })
        .children(
            hint.as_ref()
                .map(|(h, focus)| caption_hint(*h, focus, caption_text))
                .into_iter()
                .flatten(),
        )
        // The bars bounce only while speaking (`d-bar`, the equaliser's helper); a silent tile holds the meter's room
        // and schedules no frames.
        // With the window's video layer, the layer draws and animates it (fix round 3: its frames redraw the layer alone).
        // An unverified stream is never heard: its word has that room.
        .when(tile_state != TileState::Unverified, |d| {
            d.child(if speaking || meters_fading.contains(&k.device) {
                let device = k.device;
                let fading = !speaking;
                let make: layer::MakeElement =
                    Rc::new(move |cx: &App| bouncing(&device, fading, cx));
                if layered {
                    let hold: layer::MakeElement = Rc::new(|_: &App| meter_room());
                    layer::element(make, hold, if full { over } else { layer::late::METER })
                        .into_any_element()
                } else {
                    make(cx)
                }
            } else {
                meter_room()
            })
        })
        .children(state_word(
            format!("voice-tile-state-{}", k.device.hex()),
            tile_state,
            by_choice,
            glyph_alone,
            caption_text,
            dilla_desktop_ui::text::root_line_height(caption_text),
        ))
        .children(volume.map(menu::volume_chip))
        .children(
            blocked
                .then(|| {
                    blocked_tags(
                        k,
                        values.is_some_and(|v| menu::volume_of(v, k.user, false) == 0),
                        caption_text,
                    )
                })
                .into_iter()
                .flatten(),
        );
    // Every caption is bounded by its tile, one inset from each side (board N-900-Twelve: `max-width: calc(100% - 16px)`).
    let caption = place(
        div()
            .absolute()
            .left(px(caption_inset))
            .right(px(if is_focused {
                caption_inset + m::TOOLS_W + m::TOOLS_GAP
            } else {
                caption_inset
            }))
            .flex(),
    )
    .child(caption.min_w_0());
    #[cfg(feature = "automation")]
    let probe = (own && !k.screen).then(|| crate::automation::bounds_probe("voice-tile-own"));
    #[cfg(not(feature = "automation"))]
    let probe: Option<Div> = None;
    let key = k.clone();
    let menu_key = k.clone();
    let menu_channel = channel.id;
    let bounds_key = k.clone();
    let bounds = bounds.clone();
    div()
        .id(ElementId::Name(
            format!(
                "voice-tile-{}{}",
                k.device.hex(),
                if k.screen { "-screen" } else { "" }
            )
            .into(),
        ))
        // Full screen, the region round it has the focus.
        .a11y(if full { Role::Group } else { Role::Button }, said)
        .when_some(stop, |d, stop| {
            let key = k.clone();
            d.track_focus(&stop.focus.clone().tab_stop(true))
                .focus_visible(|s| s.shadow(focus_ring()))
                .on_key_down(move |e, window, cx| tile_key(e, &key, &stop, window, cx))
        })
        .debug_selector({
            let (device, screen) = (k.device, k.screen);
            move || {
                format!(
                    "voice-tile-box-{}{}",
                    device.hex(),
                    if screen { "-screen" } else { "" }
                )
            }
        })
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(radius::XL)
        .bg(color::STAGE_TILE)
        .border(px(edge))
        .border_color(edge_color)
        .cursor_pointer()
        .on_mouse_down(gpui::MouseButton::Right, move |e, window, cx| {
            // The menu gives the focus back to the tile it was opened on.
            let w = wid(window);
            if ui_of(w, cx).is_some() {
                let ui = ui_mut(w, cx);
                let at = tiles(&ui.state, menu_channel);
                if let Some(at) = at.iter().position(|k| *k == menu_key) {
                    ui.select(at);
                }
            }
            menu::open(
                w,
                menu_key.clone(),
                e.position,
                (menu_channel, menu::Origin::Stage),
                cx,
            );
            window.refresh();
        })
        // The padding box's corner (tests: the border moves it, the outer box does not).
        .map(|tile| inner_probe(tile, k.device, k.screen))
        // Seasonal effects: snow piles on the card's top edge, its outer box (a speaking ring's border does not move it).
        .child(dilla_desktop_ui::ledge::ledge_outset(
            dilla_desktop_ui::ledge::LedgeKind::VoiceTile,
            dilla_desktop_ui::ledge::LedgeShape::Rounded(radius::XL),
            px(m::TILE_GAP),
            if full { layer::late::FULL_SCREEN } else { 0 },
            px(edge),
        ))
        .child(
            gpui::canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(bounds_key.clone(), b);
                },
                |_, (), _, _| {},
            )
            // The tile's outer box (the web's `li`), border included: absolute children sit inside the border.
            .absolute()
            .top(px(-edge))
            .left(px(-edge))
            .right(px(-edge))
            .bottom(px(-edge)),
        )
        .when(!full, |d| {
            let key = k.clone();
            // Not GPUI's press at the tile's middle: scrolled away, that is another control.
            d.a11y_activate(move |window, cx| focus_or_grid(&key, window, cx))
        })
        .on_click(move |e, window, cx| {
            // CallTile.tsx: a double-click on a tile with media goes full screen (the second click of it focuses
            // nothing more).
            if e.click_count() == 2 && has_media {
                toggle_tile_fullscreen(key.clone(), window, cx);
                return;
            }
            // CallTile.tsx: the tile is a focus button: a press moves the keyboard there too.
            focus_or_grid(&key, window, cx);
        })
        .child(media)
        // Over the picture, which the window's video layer draws over the shell: drawn after it.
        .child(layer::overlay_at(caption, layered, over))
        .when_some(stat, |d, stat| {
            d.child(layer::overlay_at(stat_chip(stat), layered, over))
        })
        .when(is_focused, |d| {
            d.child(layer::overlay_at(
                tile_tools(edge, k.clone(), full),
                layered,
                over,
            ))
        })
        .when_some(watch, |d, watch| {
            d.child(layer::overlay_at(watch, layered, over))
        })
        .children(probe)
        .into_any_element()
}

/// The focused tile's tools over its top right (CallTile.tsx `__tools`, 10px in, 4px apart): Grid (back to the grid; 28px
/// high, 9px in, the 13px glyph 6px before its word) and full screen (28 x 28, a 14px glyph, `--accent` while on: the
/// tile alone fills the window).
fn tile_tools(edge: f32, key: TileKey, full: bool) -> AnyElement {
    let tool = |id: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .h(px(m::TOOL))
            .min_w(px(m::TOOL))
            .rounded(radius::MD)
            .bg(color::SCRIM_TILE)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
    };
    div()
        .absolute()
        .top(px(m::TOOLS_INSET - edge))
        .right(px(m::TOOLS_INSET - edge))
        .flex()
        .gap(px(m::TOOLS_GAP))
        .child(
            tool("voice-tile-grid")
                .a11y(Role::Button, t("callStage.grid"))
                .tab_index(0)
                .debug_selector(|| "voice-tile-grid".into())
                .px(px(m::GRID_TOOL_PAD_X))
                .gap(px(m::GRID_TOOL_GAP))
                .tooltip(dilla_desktop_ui::components::tooltip::tooltip(
                    t("callStage.grid"),
                    &[],
                ))
                .on_click(|_, window, cx| {
                    cx.stop_propagation();
                    let w = wid(window);
                    exit_tile_fullscreen(w, cx);
                    if ui_of(w, cx).is_some() {
                        let ui = ui_mut(w, cx);
                        ui.focused = None;
                        ui.user_focused = true;
                        ui.tiles_take_focus = true;
                    }
                    window.refresh();
                    crate::screens::effects::wake(w, cx);
                })
                .child(
                    Icon::new(IconName::LayoutGrid)
                        .size(px(m::GRID_GLYPH))
                        .color(color::FG_STRONG),
                )
                .child(line(
                    t("callStage.grid"),
                    text::XS,
                    dilla_desktop_ui::text::root_line_height(text::XS),
                    color::FG_STRONG,
                )),
        )
        .child(
            tool("voice-tile-fullscreen")
                .a11y(Role::Button, t("stage.fullscreen"))
                .toggled(full)
                .tab_index(0)
                .debug_selector(|| "voice-tile-fullscreen".into())
                .tooltip(dilla_desktop_ui::components::tooltip::tooltip(
                    t("stage.fullscreen"),
                    &[],
                ))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    toggle_tile_fullscreen(key.clone(), window, cx);
                })
                .child(
                    Icon::new(if full {
                        IconName::Minimize
                    } else {
                        IconName::Maximize
                    })
                    .size(px(m::FULLSCREEN_GLYPH))
                    .color(if full {
                        color::ACCENT
                    } else {
                        color::FG_STRONG
                    }),
                ),
        )
        .into_any_element()
}

// ---- the DM call box ----------------------------------------------------------------------------------------------

/// The name a person shows in a DM call (VoiceView.tsx `userName`): their display name in any server this device
/// knows, else the account's own name, else the short id.
fn dm_name_of(state: &AppState, user: UserId) -> String {
    if user == STRANGER_USER {
        return String::new();
    }
    state
        .members
        .values()
        .flatten()
        .find(|m| m.user_id == user)
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
        .or_else(|| (state.account.user_id == Some(user)).then(|| state.account.username.clone()))
        .unwrap_or_else(|| user.hex()[..8].to_owned())
}

/// The DM call box's tiles (VoiceView.tsx `callTiles`): each device's person tile and, while it shares, its screen tile,
/// the shared screens first, then the people in the roster's order.
pub fn dm_tiles(state: &AppState, channel: ChannelId) -> Vec<TileKey> {
    let mut out = tiles(state, channel);
    out.sort_by_key(|k| !k.screen);
    out
}

/// The grid's columns (`repeat(auto-fill, minmax(min(100%, 11rem), 1fr))` with the stage's 10px gap) across `width`.
pub fn dm_columns(width: f32) -> usize {
    (((width + m::TILE_GAP) / (m::DM_TILE_MIN + m::TILE_GAP)).floor() as usize).max(1)
}

/// The outgoing ring's line over the tiles (VoiceView.tsx `DmCall`), while this device's DM call rings someone. Someone
/// else is in the call when a participant is another person (`userId !== self`).
fn outgoing_text(state: &AppState, channel: ChannelId) -> Option<String> {
    let out = state.ring.outgoing.as_ref()?;
    if out.channel != Some(channel) {
        return None;
    }
    let me = state.account.user_id;
    let own = state.account.device_id;
    let call = &state.voice.call;
    // `|| call.state.tiles.length > 0`: a tile is another device of the call group (the session's roster), which the
    // instance's participant read may not list yet.
    let others = state
        .voice
        .participants(channel)
        .iter()
        .any(|p| Some(p.user_id) != me)
        || (call.channel == Some(channel) && call.roster.iter().any(|r| Some(r.1) != own));
    outgoing_line(out, others, &|u| dm_name_of(state, u))
}

/// useCall.tsx `outgoingText`: `ringing {names}` while it rings and the ring has not run its 30 s, `{names} not rung`
/// for the participants the instance did not ring (with nobody else in the call), `{name} declined.` per decline, and
/// `No answer.` once every ring ended (30 s, or nobody left ringing or waiting) with nobody else in the call and nobody
/// declined; `None` when there is nothing to say.
pub fn outgoing_line(
    out: &dilla_client::state::ring::Outgoing,
    others: bool,
    name: &dyn Fn(UserId) -> String,
) -> Option<String> {
    let names = |users: &[UserId]| {
        users
            .iter()
            .map(|u| name(*u))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !out.ringing.is_empty() && !out.expired {
        parts.push(tf(
            "call.outgoing.ringing",
            &[("names", names(&out.ringing).as_str())],
        ));
    }
    if !out.not_rung.is_empty() && !others {
        parts.push(tf(
            "call.outgoing.notRung",
            &[("names", names(&out.not_rung).as_str())],
        ));
    }
    for u in &out.declined {
        parts.push(tf("call.outgoing.declined", &[("name", name(*u).as_str())]));
    }
    // useCall.tsx `unanswered`.
    let unanswered =
        !others && (out.expired || (out.ringing.is_empty() && out.not_rung.is_empty()));
    if unanswered && out.declined.is_empty() {
        parts.push(t("call.outgoing.noAnswer").to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The DM call (VoiceView.tsx `DmCall`, flow 06): while this device is in the DM's call, its box over the log, at most
/// 40 % of the conversation. It is the compact grid, never the channel stage: no focus layout, no film strip and no full
/// screen, so a shared screen shows at a card's size (e2e/voice/stage.spec.ts, WS7 review critical 1). Its head names
/// the DM, says the outgoing ring and holds the call code; the icon toolbar stays under the tiles while they scroll.
/// `None` while this device is not in the DM's call.
pub fn dm_call_box(channel: &Channel, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let w = wid(window);
    let state = ui_of(w, cx)?.state.clone();
    if !joined(&state, channel.id) {
        // CallStage.tsx's `<details>` goes with the box: the next call's code starts closed.
        if ui_of(w, cx).is_some_and(|u| u.code_open) {
            ui_mut(w, cx).code_open = false;
        }
        return None;
    }
    let images = refresh_images(window, cx);
    let sound = screen_sound_of(w, cx);
    watch_focus_handles(window, cx);
    // Before the grid's first layout its width is not measured yet: the window's width less the rail, the default
    // sidebar and the stage's padding stands in, so the first frame does not draw one tall column (review minor).
    let grid_w = match ui_of(w, cx).map_or(0.0, |u| u.dm_grid_w) {
        measured if measured > 0.0 => measured,
        _ => {
            f32::from(window.viewport_size().width - layout::RAIL - layout::SIDEBAR)
                - 2.0 * m::STAGE_PAD
        }
    };
    let keys = dm_tiles(&state, channel.id);
    let cards: Vec<AnyElement> = keys
        .iter()
        .map(|k| card(&state, k, &images, silent(&state, k, &sound), (w, cx)))
        .collect();
    let measure = gpui::canvas(
        move |bounds, window, cx| {
            let width = f32::from(bounds.size.width);
            if let Some(ui) = cx.global_mut::<VoiceAreas>().windows.get_mut(&w)
                && (ui.dm_grid_w - width).abs() > 0.5
            {
                ui.dm_grid_w = width;
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let grid = div()
        .w_full()
        .grid()
        .grid_cols(u16::try_from(dm_columns(grid_w)).unwrap_or(1))
        .gap(px(m::TILE_GAP))
        .children(cards);
    let code = state
        .voice
        .call
        .code
        .clone()
        .map(|code| code_disclosure(w, &code, cx));
    // `.d-call-stage__head` aligns its parts on their first baselines (`align-items: baseline`): each part stands as far
    // below the head's top as its baseline is above the lowest one. The call code's baseline is its summary's text,
    // centred in the 28px summary.
    let name_lh = line_height(text::MD, 1.3);
    let ring_lh = line_height(text::UI, 1.3);
    let code_lh = line_height(text::META, 1.3);
    let name_base = chromium_baseline(Face::Mono, f32::from(text::MD), name_lh);
    let ring_base = chromium_baseline(Face::Mono, f32::from(text::UI), ring_lh);
    let code_base =
        (m::CODE_H - code_lh) / 2.0 + chromium_baseline(Face::Mono, f32::from(text::META), code_lh);
    let ring = outgoing_text(&state, channel.id);
    let lowest = [
        Some(name_base),
        ring.as_ref().map(|_| ring_base),
        code.as_ref().map(|_| code_base),
    ]
    .into_iter()
    .flatten()
    .fold(0.0_f32, f32::max);
    let head = div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(px(m::HEAD_GAP_X))
        .gap_y(px(m::HEAD_GAP_Y))
        .min_w_0()
        .px(px(m::STAGE_PAD))
        .pt(px(m::STAGE_PAD))
        .child(div().mt(px(lowest - name_base)).child(
            line(channel.name.clone(), text::MD, name_lh, color::FG).weight(font::WEIGHT_LABEL),
        ))
        .children(ring.map(|s| {
            div()
                .mt(px(lowest - ring_base))
                .child(line(s, text::UI, ring_lh, color::FG_2))
        }))
        .children(code.map(|c| div().ml_auto().mt(px(lowest - code_base)).child(c)));
    let body = div()
        .p(px(m::STAGE_PAD))
        .child(div().relative().w_full().child(grid).child(measure));
    let scroll = div()
        .id("dm-call-tiles")
        .flex_shrink(1.0)
        .min_h_0()
        .overflow_y_scroll()
        .child(head)
        .children(ring_notice(&state, channel).or_else(|| notice_or_none(&state)))
        .child(body);
    Some(
        div()
            .id("dm-call-box")
            .debug_selector(|| "dm-call-box".to_owned())
            .flex_none()
            .max_h(relative(m::DM_BOX_SHARE))
            .min_h_0()
            .flex()
            .flex_col()
            .bg(color::BG)
            .border_b_1()
            .border_color(color::HAIRLINE)
            .child(scroll)
            .child(dm_controls(&state, own_switches(w, &state, cx)))
            .into_any_element(),
    )
}

/// CallStage.tsx `groupCode`: six groups of five digits; anything that is not 30 digits is shown as given.
pub fn group_code(code: &str) -> String {
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() == 30 && digits.bytes().all(|b| b.is_ascii_digit()) {
        digits
            .as_bytes()
            .chunks(5)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        code.to_owned()
    }
}

/// The DM box's call code (CallStage.tsx's `<details>`): its summary toggles on a click, Enter or Space; opened, its body
/// under the summary holds the grouped safety-code digits and the help. Escape closes it and keeps the focus on the
/// summary.
fn code_disclosure(w: WindowId, code: &str, cx: &mut App) -> AnyElement {
    let focus = {
        let have = ui_mut(w, cx).code_focus.clone();
        match have {
            Some(h) => h,
            None => {
                let h = cx.focus_handle();
                ui_mut(w, cx).code_focus = Some(h.clone());
                h
            }
        }
    };
    let open = ui_of(w, cx).is_some_and(|u| u.code_open);
    let summary = div()
        .id("dm-call-code")
        .debug_selector(move || {
            if open {
                "dm-call-code-open".to_owned()
            } else {
                "dm-call-code".to_owned()
            }
        })
        .a11y(Role::Button, t("voice.code"))
        .aria_expanded(open)
        .track_focus(&focus.clone().tab_stop(true))
        .h(px(m::CODE_H))
        .px(px(m::CODE_PAD_X))
        .flex()
        .items_center()
        .gap(px(m::CODE_GLYPH_GAP))
        .rounded(radius::MD)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(f32::from(text::META) * m::CODE_GLYPH_EM))
            .color(color::FG_2),
        )
        .child(line(
            t("voice.code"),
            text::META,
            line_height(text::META, 1.3),
            color::FG_2,
        ))
        .on_click(move |_, _, cx| {
            let ui = ui_mut(w, cx);
            ui.code_open = !ui.code_open;
            cx.refresh_windows();
        });
    let body =
        open.then(|| {
            div()
                .debug_selector(|| "dm-call-code-digits".to_owned())
                .w_full()
                .max_w(px(m::CODE_BODY_MAX_W))
                .mt(px(m::CODE_BODY_GAP))
                .py(px(m::CODE_BODY_PAD_Y))
                .px(px(m::CODE_BODY_PAD_X))
                .bg(color::SURFACE_2)
                .border_1()
                .border_color(color::LINE_STRONG)
                .rounded(radius::MD)
                .child(
                    line(
                        group_code(code),
                        text::MD,
                        line_height(text::MD, 1.3),
                        color::FG,
                    )
                    .tracking(dilla_desktop_ui::metrics::LABEL_TRACKING),
                )
                .child(div().mt(px(m::CODE_HELP_GAP)).child(
                    dilla_desktop_ui::text::flow_paragraph(
                        t("voice.codeHelp"),
                        text::XS,
                        line_height(text::XS, 1.3),
                        color::FG_2,
                    ),
                ))
        });
    div()
        .ml_auto()
        .flex()
        .flex_col()
        .items_end()
        .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" && ui_of(w, cx).is_some_and(|u| u.code_open) {
                ui_mut(w, cx).code_open = false;
                focus.focus(window, cx);
                cx.stop_propagation();
                cx.refresh_windows();
            }
        })
        .child(summary)
        .children(body)
        .into_any_element()
}

/// The media notice over the tiles, or nothing while there is none.
fn notice_or_none(state: &AppState) -> Option<AnyElement> {
    state.voice.notice.is_some().then(|| notice(state))
}

/// The padding box's corner (tests: the border moves it, the outer box does not): a zero-size
/// element that only the tests' builds have.
#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
fn inner_probe<E: ParentElement>(tile: E, device: DeviceId, screen: bool) -> E {
    tile.child(div().absolute().top_0().left_0().debug_selector(move || {
        format!(
            "voice-tile-inner-{}{}",
            device.hex(),
            if screen { "-screen" } else { "" }
        )
    }))
}

#[cfg(not(any(test, feature = "automation", feature = "test-hooks")))]
fn inner_probe<E: ParentElement>(tile: E, _device: DeviceId, _screen: bool) -> E {
    tile
}

/// One compact card of the DM call box (CallTile.tsx without `onFocusTile`): the media when a frame has come (16:9 at
/// the card's width), then the caption: the name and its glyph-only states. A person with no camera is the caption alone.
fn card(
    state: &AppState,
    k: &TileKey,
    images: &HashMap<StreamKey, Arc<RenderImage>>,
    silent: bool,
    (win, cx): (WindowId, &App),
) -> AnyElement {
    let channel = state.voice.call.channel;
    let p = channel.and_then(|c| {
        state
            .voice
            .participants(c)
            .iter()
            .find(|p| p.device_id == k.device)
    });
    let own = p.is_some_and(|p| p.own);
    let name = dm_name_of(state, k.user);
    let title_name = if k.screen {
        tf("stage.screen", &[("name", name.as_str())])
    } else if own {
        tf("callStage.tile.you", &[("name", name.as_str())])
    } else {
        name
    };
    let stream = StreamKey {
        device: k.device.hex(),
        kind: if k.screen {
            ShareKind::Screen
        } else {
            ShareKind::Camera
        },
    };
    let tile_state = if k.screen {
        TileState::Ok
    } else {
        channel.map_or(TileState::Ok, |c| tile_state(state, c, k.device))
    };
    let video = images
        .get(&stream)
        .cloned()
        .filter(|_| channel.is_some_and(|c| shows_media(state, c, tile_state)));
    let (muted, deafened) = if own {
        let own = own_switches(win, state, cx);
        (own.muted, own.deafened)
    } else {
        (
            p.is_some_and(|p| p.muted() || p.deafened()),
            p.is_some_and(VoiceParticipant::deafened),
        )
    };
    // A deafened person is muted too (they send the mute with it): both glyphs, as everywhere (Jonas).
    // A screen's caption carries no person states, only a remote share's no-sound mark (CallTile.tsx `noSound`).
    let glyphs: Vec<(IconName, gpui::Hsla)> = if k.screen {
        silent
            .then_some((IconName::VolumeOff, color::FG_2))
            .into_iter()
            .collect()
    } else {
        [
            (
                p.is_some_and(VoiceParticipant::video),
                IconName::Video,
                color::FG_2,
            ),
            (
                p.is_some_and(VoiceParticipant::screen),
                IconName::MonitorUp,
                color::FG_2,
            ),
        ]
        .into_iter()
        .filter_map(|(on, icon, tone)| on.then_some((icon, tone)))
        .collect()
    };
    let speaking = channel.is_some_and(|c| shows_speaking(state, c, k.device)) && p.is_some();
    let (edge, edge_color) = dm_tile_edge(speaking);
    let caption = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(m::CAPTION_GAP))
        .min_h(px(m::CAPTION_MIN_H))
        .max_w_full()
        .min_w_0()
        .child(
            div().min_w_0().overflow_hidden().child(
                line(
                    title_name.clone(),
                    text::XS,
                    line_height(text::XS, 1.3),
                    color::FG,
                )
                .weight(font::WEIGHT_LABEL)
                .ellipsis(),
            ),
        )
        // The mute and deafen glyphs are named images, as on a channel tile and in the sidebar (ruling R37).
        .children(person_marks(
            "dm-tile",
            &k.device.hex(),
            &PersonMarks {
                muted: muted && !k.screen,
                deafened: deafened && !k.screen,
                ..PersonMarks::default()
            },
            mark_label,
        ))
        .children(
            glyphs
                .into_iter()
                .map(|(icon, tone)| Icon::new(icon).size(px(m::GLYPH)).color(tone)),
        )
        .children(state_word(
            format!("dm-tile-state-{}", k.device.hex()),
            tile_state,
            muted && !p.is_some_and(|p| p.video() || p.screen()),
            false,
            text::XS,
            line_height(text::XS, 1.3),
        ));
    let id = format!(
        "dm-tile-{}{}",
        k.device.hex(),
        if k.screen { "-screen" } else { "" }
    );
    let selector = id.clone();
    let media_selector = format!("{id}-media");
    let badge_id = format!("{id}-badge");
    let badge_key = k.screen.then(|| stream.clone());
    let watchers = if k.screen {
        shown_watchers(win, k.device, cx)
    } else {
        Vec::new()
    };
    let watch_room = watchers.len();
    // A share card's accessible name says its quality badge, as of this draw (the badge is no node of its own), and how
    // many watch it.
    let screen_name = k.screen.then(|| {
        watching_name(
            badge::tile_name(title_name.clone(), win, &stream, cx),
            watchers.len(),
        )
    });
    let watch = watch_pill(
        state,
        None,
        (k.device, &id, true),
        &watchers,
        (BadgeLook::Tile, true, m::CAPTION_INSET, 2),
        win,
        cx,
    );
    let layered = layer::active(win, cx);
    div()
        .id(ElementId::Name(id.into()))
        .when_some(screen_name, |d, name| d.a11y(Role::Group, name))
        .debug_selector(move || selector.clone())
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(m::CARD_GAP))
        // The web's edge is an inset shadow, which takes no room: the border here stands inside the padding.
        .p(px(m::DM_TILE_PAD - edge))
        .bg(color::STAGE_TILE)
        .rounded(radius::XL)
        .border(px(edge))
        .border_color(edge_color)
        .children(video.map(|image| {
            div()
                .debug_selector(move || media_selector.clone())
                .w_full()
                .aspect_ratio(16.0 / 9.0)
                .rounded(radius::MD)
                .overflow_hidden()
                .bg(color::BG)
                .relative()
                // Share quality badge Task 2: a share's badge sits over its picture's top right, 8px in, drawn with the
                // picture by the window's video layer (a badge change redraws the layer alone).
                .child(layer::slot(
                    stream.clone(),
                    channel,
                    image,
                    Rc::new(move |i, cx: &App| {
                        div()
                            .size_full()
                            .relative()
                            .child(dm_video(i))
                            .children(
                                badge_key
                                    .as_ref()
                                    .and_then(|key| badge::of(win, key, cx))
                                    .map(|text| {
                                        div()
                                            .absolute()
                                            .flex()
                                            .justify_end()
                                            .top(px(m::CAPTION_INSET))
                                            .right(px(m::CAPTION_INSET))
                                            .left(px(m::CAPTION_INSET))
                                            .child(watch_row(
                                                ShareBadgePill::new(
                                                    badge_id.clone(),
                                                    text,
                                                    BadgeLook::Tile,
                                                ),
                                                watch_room,
                                                BadgeLook::Tile,
                                            ))
                                    }),
                            )
                            .into_any_element()
                    }),
                ))
                .when_some(watch, |d, watch| d.child(layer::overlay(watch, layered)))
        }))
        .child(caption)
        .into_any_element()
}

/// A share tile's accessible name with how many watch it ("{screen}, 3 watching"); unchanged while nobody does.
fn watching_name(screen: String, count: usize) -> String {
    if count == 0 {
        return screen;
    }
    tf(
        "callStage.tile.screenWatching",
        &[
            ("screen", &screen),
            (
                "watching",
                &tf(
                    "callStage.watching.spoken",
                    &[("count", &count.to_string())],
                ),
            ),
        ],
    )
}

/// The badge's row as the video layer draws it: the badge, then (while `count` people watch) the room the watch count
/// takes, which the shell draws over the picture there ([`watch_pill`]).
fn watch_row(badge: ShareBadgePill, count: usize, look: BadgeLook) -> Div {
    use dilla_desktop_ui::components::share_badge::{WATCH_GAP, WatchCount};
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(px(WATCH_GAP))
        .child(badge)
        .when(count > 0, |d| {
            d.child(WatchCount::new("", count, look).ghost())
        })
}

/// Share quality badge Task 3: a watch count's Tab stop for each share in the call (one that ended goes with it).
fn watch_focus_handles(window: &Window, cx: &mut App) {
    let w = wid(window);
    // The remote shares, and this device's own while it shares its screen (fix round 1: the sharer sees who watches).
    let Some(shares) = ui_of(w, cx).map(|u| {
        let mut shares = u.state.voice.screen_streams.clone();
        if u.state.voice.share.screen
            && let Some(own) = own_device(&u.state)
        {
            shares.insert(own);
        }
        shares
    }) else {
        return;
    };
    let missing: Vec<DeviceId> = {
        let ui = ui_mut(w, cx);
        ui.watch_focus.retain(|d, _| shares.contains(d));
        shares
            .iter()
            .filter(|d| !ui.watch_focus.contains_key(d))
            .copied()
            .collect()
    };
    for d in missing {
        let handle = cx.focus_handle().tab_stop(true);
        ui_mut(w, cx).watch_focus.insert(d, handle);
    }
    let ui = ui_mut(w, cx);
    ui.watch_focused = ui
        .watch_focus
        .iter()
        .find(|(_, h)| h.is_focused(window))
        .map(|(d, _)| *d);
    // The watchers each share shows: a change is shown at once after a quiet [`watching::STEADY`], else held until
    // then (a count, and the tile's accessible name with it, changes at most once every 2 s).
    let now = cx.background_executor().now();
    let told = watching::told_set(w, cx);
    let ui = ui_mut(w, cx);
    ui.watch_shown.retain(|d, _| shares.contains(d));
    // `voice-sim watching` (a screenshot's state) is shown at once.
    #[cfg(feature = "test-hooks")]
    let sim_unheld = !ui.sim.watching.is_empty();
    #[cfg(not(feature = "test-hooks"))]
    let sim_unheld = false;
    let mut due: Option<std::time::Instant> = None;
    for d in &shares {
        let list = watching::watchers_with_you(&ui.state, *d, &told);
        match ui.watch_shown.get_mut(d) {
            None => {
                ui.watch_shown.insert(*d, (list, now));
            }
            Some((shown, at)) if *shown != list => {
                let free = *at + watching::STEADY;
                if now >= free || sim_unheld {
                    *shown = list;
                    *at = now;
                } else {
                    due = Some(due.map_or(free, |t| t.min(free)));
                }
            }
            Some(_) => {}
        }
    }
    let Some(due) = due else {
        ui.watch_refresh = None;
        return;
    };
    let wait = due.saturating_duration_since(now);
    let handle = window.window_handle();
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        // The views that drew the shares' tiles draw again (as a lower flip does); with no video layer, the window.
        let _ = handle.update(cx, |_, window, cx| {
            if !layer::notify_share_owners(wid(window), cx) {
                window.refresh();
            }
        });
    });
    ui_mut(w, cx).watch_refresh = Some(task);
}

/// "Your share"'s count (fix round 1): who watches the own share, over its thumbnail's top right (the own tile holds the
/// count's Tab stop; this one shows the list on hover). `None` while nobody watches or nothing is shared.
pub(super) fn own_watch_pill(win: WindowId, priority: usize, cx: &App) -> Option<AnyElement> {
    let ui = ui_of(win, cx)?;
    let own = own_device(&ui.state).filter(|_| ui.state.voice.share.screen)?;
    let channel = ui
        .state
        .voice
        .call
        .channel
        .and_then(|c| ui.state.channel(c));
    watch_pill(
        &ui.state,
        channel,
        (own, "voice-your-share", false),
        &shown_watchers(win, own, cx),
        (BadgeLook::Tile, true, m::CAPTION_INSET, priority),
        win,
        cx,
    )
}

/// The watchers the share of `device` shows now (held as [`watch_focus_handles`] holds them).
fn shown_watchers(win: WindowId, device: DeviceId, cx: &App) -> Vec<UserId> {
    ui_of(win, cx)
        .and_then(|u| u.watch_shown.get(&device))
        .map(|(list, _)| list.clone())
        .unwrap_or_default()
}

/// Share quality badge Task 3: the count of people watching the share of `device` (the sharer never counts), an eye and
/// a number in the badge's chip, at the tile's top right (`top`; else its bottom right) `inset` in: one Tab stop whose
/// keyboard focus (or the pointer resting on it) lists the watchers, [`watching::MAX_ROWS`] of them, then "+N more".
/// `None` while nobody watches. Its tooltip is drawn at `priority` (over a full-screen view).
fn watch_pill(
    state: &AppState,
    channel: Option<&Channel>,
    (device, prefix, tab): (DeviceId, &str, bool),
    watchers: &[UserId],
    (look, top, inset, priority): (BadgeLook, bool, f32, usize),
    win: WindowId,
    cx: &App,
) -> Option<AnyElement> {
    use dilla_desktop_ui::components::share_badge::WatchCount;
    use dilla_desktop_ui::components::tooltip::WithTooltip;
    if watchers.is_empty() {
        return None;
    }
    let count = watchers.len();
    let spoken = tf(
        "callStage.watching.spoken",
        &[("count", &count.to_string())],
    );
    let handle = ui_of(win, cx)
        .and_then(|u| u.watch_focus(device))
        .filter(|_| tab);
    let mut names = Vec::new();
    let rows =
        watchers
            .iter()
            .take(watching::MAX_ROWS)
            .enumerate()
            .map(|(i, user)| {
                let name = match channel {
                    Some(c) => name_of(state, Some(c), *user),
                    None => dm_name_of(state, *user),
                };
                let bot = is_bot(state, channel, *user);
                names.push(name.clone());
                let row_selector = format!("{prefix}-watchers-row-{i}");
                div()
                    .debug_selector(move || row_selector.clone())
                    .flex()
                    .items_center()
                    .gap(px(m::CAPTION_GAP))
                    .py(px(m::WATCHER_ROW_PAD_Y))
                    .child(
                        Avatar::new(
                            ElementId::Name(format!("{prefix}-watcher-{i}").into()),
                            name.clone(),
                        )
                        .size(AvatarSize::Sm)
                        .picture(crate::screens::avatars::person_picture(
                            win,
                            *user,
                            bot,
                            FetchPriority::Call,
                            cx,
                        ))
                        .shape(if bot {
                            AvatarShape::Bot
                        } else {
                            AvatarShape::Circle
                        }),
                    )
                    .child(div().min_w_0().overflow_hidden().child(
                        line(name, text::XS, line_height(text::XS, 1.3), color::FG).ellipsis(),
                    ))
            })
            .collect::<Vec<_>>();
    let more = (count > watching::MAX_ROWS).then(|| {
        let more_selector = format!("{prefix}-watchers-more");
        div()
            .debug_selector(move || more_selector.clone())
            .py(px(m::WATCHER_ROW_PAD_Y))
            .child(line(
                tf(
                    "callStage.watching.more",
                    &[("count", &(count - watching::MAX_ROWS).to_string())],
                ),
                text::XS,
                line_height(text::XS, 1.3),
                color::FG_2,
            ))
    });
    // The count is no button (it does nothing): a group named "3 watching", its list as its description.
    let more_said = (count > watching::MAX_ROWS).then(|| {
        tf(
            "callStage.watching.more",
            &[("count", &(count - watching::MAX_ROWS).to_string())],
        )
    });
    let description = names
        .into_iter()
        .chain(more_said)
        .collect::<Vec<_>>()
        .join(", ");
    let list = div().flex().flex_col().children(rows).children(more);
    let pill_id = format!("{prefix}-watching");
    let focused = ui_of(win, cx).is_some_and(|u| u.watch_focused == Some(device));
    #[cfg(feature = "test-hooks")]
    let held_open = ui_of(win, cx).is_some_and(|u| u.sim.watchers_open == Some(device));
    #[cfg(not(feature = "test-hooks"))]
    let held_open = false;
    let control = div()
        .id(ElementId::Name(format!("{pill_id}-control").into()))
        .a11y(Role::Group, spoken)
        .node_props(move |n| n.set_description(description))
        .rounded(radius::ROW)
        .focus_visible(|s| s.shadow(focus_ring()))
        .when_some(handle, |d, h| d.track_focus(&h))
        .child(WatchCount::new(pill_id.clone(), count, look));
    let tip = WithTooltip::new(
        ElementId::Name(format!("{pill_id}-tip").into()),
        "",
        &[],
        control,
    )
    .content(list)
    .priority(priority)
    .focus(focused)
    .open(held_open);
    let at = div().absolute().right(px(inset));
    let at = if top {
        at.top(px(inset))
    } else {
        at.bottom(px(inset))
    };
    Some(at.child(tip).into_any_element())
}

/// A stage tile's video, filling the tile inside its `edge` (a border of 1px). It carries the tile's rounded corners
/// itself (radius `xl` less the edge): GPUI clips no child to its parent's corners, so a stream of the tile's aspect
/// would otherwise show square corners past them.
fn stage_video(image: Arc<RenderImage>, edge: f32) -> dilla_desktop_ui::picture::RoundedPicture {
    dilla_desktop_ui::picture::rounded_picture(
        ImageSource::Render(image),
        radius::XL,
        px(edge),
        gpui::ObjectFit::Contain,
    )
}

/// A DM call tile's video, in its 16:9 box (radius `md`, no border), carrying the box's rounded corners itself.
fn dm_video(image: Arc<RenderImage>) -> dilla_desktop_ui::picture::RoundedPicture {
    dilla_desktop_ui::picture::rounded_picture(
        ImageSource::Render(image),
        radius::MD,
        gpui::Pixels::ZERO,
        gpui::ObjectFit::Contain,
    )
}

/// The quality badge of the screen share whose tile is `key` in `window` (share quality badge Task 1): the own share's
/// preview reads its chosen setting only, a remote share what this window receives of it. `None` for a camera, a
/// stream with no frame yet, or no call.
pub fn share_badge(window: WindowId, key: &StreamKey, cx: &App) -> Option<frames::ShareBadge> {
    let ui = ui_of(window, cx)?;
    if key.kind != ShareKind::Screen {
        return None;
    }
    #[cfg(feature = "test-hooks")]
    if let Some(held) = ui.sim.badges.get(key) {
        return Some(*held);
    }
    let feed = ui.feed()?;
    if own_device(&ui.state).is_some_and(|d| d.hex() == key.device) {
        return feed.own_badge();
    }
    feed.badge(key)
}

/// A counter that moves when any of `window`'s share badges changes (once a second at most for the live values, never
/// per frame): await `changed()` and read [`share_badge`] again. It belongs to the window's current media session, so
/// a new session (a new call) needs a new subscription.
pub fn share_badge_changes(
    window: WindowId,
    cx: &App,
) -> Option<tokio::sync::watch::Receiver<u64>> {
    Some(ui_of(window, cx)?.feed()?.badge_changes())
}

/// The DM call box's controls (CallControls without the call bar's words): mute, deafen, camera, share, then leave set
/// off by a hairline, 8px above and below. `own` is [`own_switches`].
fn dm_controls(state: &AppState, own: MicAsk) -> AnyElement {
    let v = &state.voice;
    div()
        .flex_none()
        .flex()
        .justify_center()
        .px(px(m::STAGE_PAD))
        .py(px(m::DM_CONTROLS_PAD_Y))
        .bg(color::BG)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_stretch()
                .gap(px(m::TOOLBAR_GAP))
                .child(toolbar_control(
                    "dm-call-mute",
                    if own.muted {
                        IconName::MicOff
                    } else {
                        IconName::Mic
                    },
                    t("voice.mute"),
                    (Some(own.muted), false),
                    false,
                    |_, window, cx| toggle_mute_in(wid(window), cx),
                ))
                .child(toolbar_control(
                    "dm-call-deafen",
                    if own.deafened {
                        IconName::HeadphoneOff
                    } else {
                        IconName::Headphones
                    },
                    t("voice.deafen"),
                    (Some(own.deafened), false),
                    false,
                    |_, window, cx| toggle_deafen_in(wid(window), cx),
                ))
                .child({
                    // As the panel's camera button: on, and dimmed, while the camera is on its way up.
                    let (on, opening) = session::camera_button(&v.share, v.camera_start);
                    toolbar_control(
                        "dm-call-camera",
                        if on {
                            IconName::Video
                        } else {
                            IconName::VideoOff
                        },
                        t("callStage.bar.camera"),
                        (Some(on), opening),
                        false,
                        |_, window, cx| toggle_share(ShareKind::Camera, window, cx),
                    )
                })
                .child(toolbar_control(
                    "dm-call-share",
                    if v.share.screen {
                        IconName::MonitorX
                    } else {
                        IconName::MonitorUp
                    },
                    t("callStage.bar.share"),
                    (Some(v.share.screen), false),
                    false,
                    |_, window, cx| toggle_share(ShareKind::Screen, window, cx),
                ))
                .child(
                    div()
                        .flex_none()
                        .w_0()
                        .my(px(m::DIVIDER_INSET_Y))
                        .mx(px(m::DIVIDER_INSET_X))
                        .border_l_1()
                        .border_color(color::HAIRLINE_2),
                )
                .child(toolbar_control(
                    "dm-call-leave",
                    IconName::PhoneOff,
                    t("voice.leave"),
                    (None, false),
                    true,
                    |_, window, cx| leave(wid(window), cx),
                )),
        )
        .into_any_element()
}

/// One control of the DM call box's toolbar (CallControls.css `.d-voice-toolbar__control`, a `d-btn`): 40px with the
/// 16px glyph, a `--control-edge` edge on nothing; leave the `danger` variant (`--danger` on its `--danger-border` edge).
/// A toggled-on control is `--danger` on `--surface-2` with its edge and the 2px underline. `opening` (the camera on its
/// way up) dims the glyph and marks the control `<id>-opening`.
fn toolbar_control(
    id: &'static str,
    glyph: IconName,
    label: &str,
    (on, opening): (Option<bool>, bool),
    danger: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let pressed = on == Some(true);
    let (fg, edge) = if pressed || danger {
        (
            color::DANGER,
            if pressed {
                color::DANGER
            } else {
                color::DANGER_BORDER
            },
        )
    } else {
        (color::FG, color::CONTROL_EDGE)
    };
    let button = div()
        .id(id)
        .a11y(Role::Button, label.to_owned())
        .toggled(pressed)
        .tab_index(0)
        .relative()
        .flex_none()
        .min_w(px(m::BAR_BUTTON_H))
        .min_h(px(m::BAR_BUTTON_H))
        .px(px(m::TOOLBAR_PAD_X))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::MD)
        .border_1()
        .border_color(edge)
        .when(pressed, |d| d.bg(color::SURFACE_2))
        .when(opening, |d| {
            d.debug_selector(move || format!("{id}-opening"))
        })
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .tooltip(dilla_desktop_ui::components::tooltip::tooltip(
            label.to_owned(),
            &[],
        ))
        .child(
            Icon::new(glyph)
                .size(px(m::BAR_GLYPH))
                .color(dim_if(fg, opening)),
        )
        .when(pressed, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(m::TOOLBAR_UNDERLINE))
                    .bg(fg),
            )
        })
        .on_click(on_click);
    tracked_box(id, button)
}

/// Where the label's baseline of a `md` button (32px, `--text-btn`) stands below its top: the notice's action.
fn button_baseline() -> f32 {
    let lh = dilla_desktop_ui::text::root_line_height(text::BTN);
    (m::NOTICE_ACTION_H - lh) / 2.0 + chromium_baseline(Face::Mono, f32::from(text::BTN), lh)
}

/// A stage notice's box (CallStage.css `.d-call-stage__notice`): `--surface-2`, a 1px `--warn` edge 3px wide on the
/// left (`--line-strong` for `info`), 10px by 12px in, the glyph (the pause icon, `!`, or `›` in `--fg-2` for `info`), its
/// line in `--text-ui` and the action, 12px apart and on their first baselines (`align-items: baseline`); `action` is the
/// element and where its baseline stands below its top.
fn notice_box(kind: NoticeKind, text: String, action: Option<(AnyElement, f32)>) -> Div {
    use dilla_desktop_ui::text::{flow_paragraph, root_line_height};
    let (edge, tone) = match kind {
        NoticeKind::Info => (color::LINE_STRONG, color::FG_2),
        NoticeKind::Paused | NoticeKind::Blocked => (color::WARN, color::WARN),
    };
    // The glyph inherits the root's `--text-base` and line height; the pause icon stands on that line's baseline.
    let glyph_lh = root_line_height(text::BASE);
    let glyph_base = chromium_baseline(Face::Mono, f32::from(text::BASE), glyph_lh);
    let text_lh = root_line_height(text::UI);
    let text_base = chromium_baseline(Face::Mono, f32::from(text::UI), text_lh);
    let lowest = [
        Some(glyph_base),
        Some(text_base),
        action.as_ref().map(|a| a.1),
    ]
    .into_iter()
    .flatten()
    .fold(0.0_f32, f32::max);
    let glyph = match kind {
        NoticeKind::Paused => div()
            .h(px(glyph_lh))
            .child(
                div().mt(px(glyph_base - m::NOTICE_GLYPH)).child(
                    Icon::new(IconName::Pause)
                        .size(px(m::NOTICE_GLYPH))
                        .color(tone),
                ),
            )
            .into_any_element(),
        NoticeKind::Blocked => line("!", text::BASE, glyph_lh, tone).into_any_element(),
        NoticeKind::Info => line("›", text::BASE, glyph_lh, tone).into_any_element(),
    };
    div()
        .mx(px(m::STAGE_PAD))
        .mt(px(m::STAGE_PAD))
        .px(px(m::NOTICE_PAD_X))
        .py(px(m::NOTICE_PAD_Y))
        .flex()
        .items_start()
        .gap(px(m::NOTICE_GAP))
        .bg(color::SURFACE_2)
        .border_1()
        .border_l(px(m::NOTICE_EDGE_LEFT))
        .border_color(edge)
        .rounded(radius::MD)
        .child(div().flex_none().mt(px(lowest - glyph_base)).child(glyph))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .mt(px(lowest - text_base))
                .child(flow_paragraph(text, text::UI, text_lh, color::FG)),
        )
        .children(action.map(|(a, base)| div().flex_none().mt(px(lowest - base)).child(a)))
}

/// What a media notice says. A device that went names its side, in native-only copy: the web's `voice.outputFailed`
/// ("The output device did not change") is for a requested output switch the browser refused, which the desktop never
/// shows.
fn notice_text(notice: VoiceNotice) -> &'static str {
    use crate::screens::voice_settings::{
        MIC_SWITCHED, SPEAKER_LOST, SPEAKER_NOT_OPENED, SPEAKER_SWITCHED,
    };
    match notice {
        VoiceNotice::MicLost => t("voice.micMissing"),
        VoiceNotice::MicDenied => t("voice.micDenied"),
        VoiceNotice::SpeakerLost => SPEAKER_LOST,
        VoiceNotice::MicSwitched => MIC_SWITCHED,
        VoiceNotice::SpeakerSwitched => SPEAKER_SWITCHED,
        VoiceNotice::SpeakerNotOpened => SPEAKER_NOT_OPENED,
        VoiceNotice::EnhancedUnavailable
        | VoiceNotice::EnhancedFailed
        | VoiceNotice::MicNotRepublished => t("voice.micFailed"),
        VoiceNotice::ShareCancelled => t("voice.why.noShare"),
        VoiceNotice::ShareSlotsFull => t("voice.sharersFull"),
        VoiceNotice::ShareWithoutSound => t("voice.shareAudio.none.application"),
        VoiceNotice::MediaFailed => t("voice.failed"),
    }
}

/// The media notice over the tiles, until dismissed.
fn notice(state: &AppState) -> AnyElement {
    let Some(text) = state.voice.notice.map(notice_text) else {
        return div().into_any_element();
    };
    // A transient notice (`info`); the close button is the desktop's own, an icon-only control whose baseline Chromium
    // would put at its bottom edge.
    let close = IconButton::new(
        "voice-notice-close",
        IconName::X,
        t("voice.unsupported.close"),
    )
    .size(IconButtonSize::S28)
    .on_click(|_, window, cx| {
        if let Some(v) = voice(wid(window), cx) {
            v.set_notice(None);
        }
    });
    notice_box(
        NoticeKind::Info,
        text.to_owned(),
        Some((close.into_any_element(), m::NOTICE_CLOSE)),
    )
    .id("voice-notice")
    .a11y(Role::Status, text)
    .live(dilla_desktop_ui::a11y::Live::Polite)
    .into_any_element()
}

/// The not-joined preview (CallStage.tsx `preview`, Signal §5.6): the faces of who is inside (each 48px, 10px over the
/// one before with a 3px `--bg` ring, a 5px `--ok` ring on whoever speaks), the room (16px 700), who is there (12px
/// `--fg-2`) and the green Join voice. No join while a block holds it back (Flow 06, Task 18's `join_held`).
fn preview(win: WindowId, state: &AppState, channel: &Channel, cx: &App) -> AnyElement {
    let people = people(state, channel);
    let names: Vec<&str> = people.iter().map(|p| p.name.as_str()).collect();
    let who = match names.as_slice() {
        [] => t("callStage.preview.nobody").to_owned(),
        [one] => tf("callStage.preview.one", &[("name", one)]),
        many => tf(
            "callStage.preview.many",
            &[("names", &many.join(t("callStage.preview.and")))],
        ),
    };
    let faces = div().flex().children(people.iter().map(|p| {
        let ring = div()
            .absolute()
            .top(px(-m::FACE_RING))
            .left(px(-m::FACE_RING))
            .size(px(m::FACE + 2.0 * m::FACE_RING))
            .rounded(radius::AVATAR)
            .bg(color::BG);
        let ring = if p.speaking {
            ring.border(px(m::FACE_SPEAKING - m::FACE_RING))
                .border_color(color::OK)
                .top(px(-m::FACE_SPEAKING))
                .left(px(-m::FACE_SPEAKING))
                .size(px(m::FACE + 2.0 * m::FACE_SPEAKING))
        } else {
            ring
        };
        div()
            .relative()
            .flex_none()
            .ml(px(-m::FACE_OVERLAP))
            .size(px(m::FACE))
            .child(ring)
            .child(
                Avatar::new(
                    ElementId::Name(format!("voice-preview-face-{}", p.user.hex()).into()),
                    p.name.clone(),
                )
                .size(AvatarSize::StagePreview)
                .picture(crate::screens::avatars::person_picture(
                    win,
                    p.user,
                    p.bot,
                    FetchPriority::Call,
                    cx,
                )),
            )
    }));
    let text_block = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(m::PREVIEW_TEXT_GAP))
        .child(
            line(
                channel.name.clone(),
                text::PREVIEW,
                dilla_desktop_ui::text::root_line_height(text::PREVIEW),
                color::FG,
            )
            .weight(font::WEIGHT_DISPLAY),
        )
        .child(line(
            who,
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color::FG_2,
        ));
    let id = channel.id;
    let join_button = (!crate::screens::ring::join_held(state, channel.id)).then(|| {
        tracked_box(
            "voice-join",
            div()
                .id("voice-join-b")
                .a11y(Role::Button, t("voice.join"))
                .tab_index(0)
                .h(px(m::JOIN_H))
                .px(px(m::JOIN_PAD_X))
                .flex()
                .items_center()
                .gap(px(m::JOIN_GAP))
                .rounded(radius::LG)
                .bg(color::OK)
                .cursor_pointer()
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    Icon::new(IconName::Phone)
                        .size(px(m::JOIN_GLYPH))
                        .color(color::OK_INK),
                )
                .child(
                    line(
                        t("callStage.preview.join"),
                        text::SM,
                        dilla_desktop_ui::text::root_line_height(text::SM),
                        color::OK_INK,
                    )
                    .weight(font::WEIGHT_DISPLAY),
                )
                .on_click(move |_, window, cx| join(id, wid(window), cx)),
        )
    });
    // CallStage.css:109: the preview rises in (`d-up` over `--duration-focus-in`, `ease`) when the stage opens it.
    dilla_desktop_ui::motion::up_in(
        div()
            .id("voice-preview")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(m::PREVIEW_GAP))
            .p(px(m::PREVIEW_PAD))
            .child(faces)
            .child(text_block)
            .children(join_button),
        "voice-preview-enter",
        std::time::Duration::ZERO,
        dilla_desktop_ui::tokens::motion::FOCUS_IN,
        dilla_desktop_ui::motion::EASE,
        cx,
    )
}

/// How much of the call bar a stage `stage_w` wide has room for, with what its buttons say now.
fn bar_step_now(w: WindowId, stage_w: f32, cx: &App) -> BarStep {
    let Some(ui) = ui_of(w, cx) else {
        return BarStep::Glyphs;
    };
    let own = own_switches(w, &ui.state, cx);
    let (mod_muted, mod_deaf) = dilla_client::features::voice_moderation::own_locked(&ui.state);
    let (mute_key, deafen_key) = keycaps();
    let sharing = ui.state.voice.share.screen;
    let live = tf(
        "callStage.share.sharingName",
        &[("name", &your_share::share_name_of(ui))],
    );
    let says = BarSays {
        mute: (t(mic_word(own.muted, mod_muted)), mute_key),
        deafen: (t(speaker_word(own.deafened, mod_deaf)), deafen_key),
        camera: t("callStage.bar.camera"),
        share: if sharing {
            &live
        } else {
            t("callStage.bar.share")
        },
        sharing,
        leave: t("callStage.bar.leave"),
    };
    grid::bar_step(stage_w, &says)
}

/// The shortcut keycaps of the call bar's mute and deafen (shortcuts.ts `voiceKeycapText`).
pub fn keycaps() -> (&'static str, &'static str) {
    crate::key_labels::voice_keycaps(crate::key_labels::IS_APPLE)
}

/// A keycap split where the web's JetBrains Mono subset lacks a glyph (`mono_covers` is the embedded full face, so the
/// ⇧ is listed): `(run, drawn in the symbol face)`.
fn keycap_runs(keycap: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in keycap.char_indices() {
        if c == '⇧' {
            if start < i {
                out.push((&keycap[start..i], false));
            }
            out.push((&keycap[i..i + c.len_utf8()], true));
            start = i + c.len_utf8();
        }
    }
    if start < keycap.len() {
        out.push((&keycap[start..], false));
    }
    out
}

/// `ink` at `OPACITY_DISABLED` while `dim`: a camera button's glyph while the camera is on its way up, as the panel's
/// `action` dims its glyph.
fn dim_if(ink: gpui::Hsla, dim: bool) -> gpui::Hsla {
    if dim {
        ink.opacity(dilla_desktop_ui::metrics::OPACITY_DISABLED)
    } else {
        ink
    }
}

/// How a call bar control is tinted (CallControls.css `.d-call-controls--bar`).
#[derive(Clone, Copy, PartialEq)]
enum Tint {
    /// Idle: `--surface-tile` with a `--hairline-2` edge.
    Idle,
    /// A toggled-on mute or deafen: the `--danger` tint.
    Danger,
    /// A live camera or share: `--accent` with `--accent-ink`.
    Accent,
    /// Leave: `--danger` with `--danger-ink`, 700.
    Leave,
}

/// One control of the call bar: the 16px glyph, its word and (mute, deafen) the shortcut's keycap. What is drawn beside
/// the glyph follows `step`. A `toggle` (on, opening) reports pressed while on; while opening (the camera on its way up) the glyph is dimmed and the control
/// is marked `<id>-opening`.
#[allow(clippy::too_many_arguments)]
fn bar_control(
    id: &'static str,
    glyph: IconName,
    word: &str,
    keycap: Option<&'static str>,
    tint: Tint,
    toggle: Option<(bool, bool)>,
    step: BarStep,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    tracked_box(
        id,
        bar_button(id, glyph, word, keycap, tint, toggle, step)
            .tab_index(0)
            .on_click(on_click),
    )
}

/// [`bar_control`]'s button, without its Tab stop and its press.
fn bar_button(
    id: &'static str,
    glyph: IconName,
    word: &str,
    keycap: Option<&'static str>,
    tint: Tint,
    toggle: Option<(bool, bool)>,
    step: BarStep,
) -> gpui::Stateful<Div> {
    let (fg, bg, edge) = match tint {
        Tint::Idle => (color::FG, color::SURFACE_TILE, Some(color::HAIRLINE_2)),
        Tint::Danger => (
            color::DANGER,
            color::DANGER_SOFT,
            Some(color::DANGER_BORDER),
        ),
        Tint::Accent => (color::ACCENT_INK, color::ACCENT, Some(color::ACCENT)),
        Tint::Leave => (color::DANGER_INK, color::DANGER, None),
    };
    let leave = tint == Tint::Leave;
    let words = step.words() || leave && step == BarStep::Glyphs;
    let opening = toggle.is_some_and(|(_, opening)| opening);
    div()
        .id(id)
        .a11y(Role::Button, word.to_owned())
        .flex_none()
        .h(px(m::BAR_BUTTON_H))
        .min_w(px(m::BAR_BUTTON_MIN_W))
        .px(px(if leave {
            m::BAR_LEAVE_PAD_X
        } else {
            m::BAR_BUTTON_PAD_X
        }))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(m::BAR_BUTTON_GAP))
        .rounded(radius::SEG)
        .bg(bg)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .when_some(edge, |d, edge| d.border_1().border_color(edge))
        .when(leave, |d| {
            d.ml(px(m::BAR_LEAVE_GAP))
                .hover(|s| s.bg(color::DANGER_HOVER))
        })
        .when_some(toggle, |d, (on, _)| d.toggled(on))
        .when(opening, |d| {
            d.debug_selector(move || format!("{id}-opening"))
        })
        .child(
            Icon::new(glyph)
                .size(px(m::BAR_GLYPH))
                .color(dim_if(fg, opening)),
        )
        .when(words, |d| {
            let word = line(
                word.to_owned(),
                text::BTN,
                dilla_desktop_ui::text::root_line_height(text::BTN),
                fg,
            )
            .weight(if leave {
                font::WEIGHT_DISPLAY
            } else {
                font::WEIGHT_BTN
            });
            d.child(
                div()
                    .debug_selector(move || format!("{id}-word"))
                    .child(word),
            )
        })
        .when_some(keycap.filter(|_| step == BarStep::Keycaps), |d, keycap| {
            // The web's JetBrains Mono has no ⇧: Chromium draws it in DejaVu Sans (`Face::Symbol`), the rest in the mono.
            let ink = fg.opacity(m::KEYCAP_OPACITY);
            let lh = dilla_desktop_ui::text::root_line_height(text::MICRO);
            let runs = keycap_runs(keycap).into_iter().map(move |(run, symbol)| {
                let l = line(run.to_owned(), text::MICRO, lh, ink);
                if symbol { l.face(Face::Symbol) } else { l }
            });
            d.child(
                div()
                    .debug_selector(move || format!("{id}-keycap"))
                    .flex()
                    .children(runs),
            )
        })
}

/// The 64px call bar (CallStage.tsx `bar`, Signal §5.6): the room with its `--ok` dot and the stats line under it on the
/// left while there is room for them (`place`), then mute, deafen, camera, share (with the stream-quality chevron while sharing) and leave, worded. The stats
/// are the dock's link line ([`link_text`]: the ping and the rate once read, nothing before). `share` is the Share
/// control ([`share_control`]), `own` [`own_switches`].
fn call_bar(
    state: &AppState,
    own: MicAsk,
    channel: &Channel,
    (step, place): (BarStep, bool),
    share: AnyElement,
) -> AnyElement {
    let v = &state.voice;
    // Task 14: a moderator's server mute or deafen locks the microphone or the speaker: the button says so, in place of
    // its word, and a press changes nothing.
    let (mod_muted, mod_deaf) = dilla_client::features::voice_moderation::own_locked(state);
    let (mute_key, deafen_key) = keycaps();
    let where_ = div()
        .debug_selector(|| "voice-bar-place".into())
        .flex_1()
        .min_w_0()
        .mr_auto()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m::BAR_ROOM_GAP))
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .size(px(m::BAR_DOT))
                        .rounded(radius::AVATAR)
                        .bg(color::OK),
                )
                .child(
                    line(
                        channel.name.clone(),
                        text::UI,
                        line_height(text::UI, BAR_LINE),
                        color::FG,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .ellipsis(),
                ),
        )
        .child(
            line(
                link_text(v.call.ping_ms, v.call.rate_kbps),
                text::META,
                line_height(text::META, BAR_LINE),
                color::FG_3,
            )
            .ellipsis(),
        );
    div()
        .id("voice-call-bar")
        .debug_selector(|| "voice-call-bar".into())
        .landmark(Role::Region, t("voice.controls.region"))
        .flex_none()
        .min_h(px(m::CONTROLS_H))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(m::CONTROLS_GAP))
        .px(px(m::BAR_PAD_X))
        .py(px(m::BAR_PAD_Y))
        .border_t_1()
        .border_color(color::HAIRLINE)
        .bg(color::BG_2)
        .children(place.then_some(where_))
        .child(bar_control(
            "voice-mute",
            if own.muted || mod_muted {
                IconName::MicOff
            } else {
                IconName::Mic
            },
            t(mic_word(own.muted, mod_muted)),
            Some(mute_key),
            if own.muted || mod_muted {
                Tint::Danger
            } else {
                Tint::Idle
            },
            None,
            step,
            |_, window, cx| toggle_mute_in(wid(window), cx),
        ))
        .children((step < BarStep::MuteAndLeave).then(|| {
            bar_control(
                "voice-deafen",
                if own.deafened || mod_deaf {
                    IconName::HeadphoneOff
                } else {
                    IconName::Headphones
                },
                t(speaker_word(own.deafened, mod_deaf)),
                Some(deafen_key),
                if own.deafened || mod_deaf {
                    Tint::Danger
                } else {
                    Tint::Idle
                },
                None,
                step,
                |_, window, cx| toggle_deafen_in(wid(window), cx),
            )
        }))
        .children((step < BarStep::NoCamera).then(|| {
            // As the panel's camera button: on, and dimmed, while the camera is on its way up.
            let (on, opening) = session::camera_button(&v.share, v.camera_start);
            bar_control(
                "voice-camera",
                if on {
                    IconName::Video
                } else {
                    IconName::VideoOff
                },
                t("callStage.bar.camera"),
                None,
                if on { Tint::Accent } else { Tint::Idle },
                Some((on, opening)),
                step,
                |_, window, cx| toggle_share(ShareKind::Camera, window, cx),
            )
        }))
        .children((step < BarStep::NoShare).then_some(share))
        .child(bar_control(
            "voice-stage-leave",
            IconName::PhoneOff,
            t("callStage.bar.leave"),
            None,
            Tint::Leave,
            None,
            step,
            |_, window, cx| leave(wid(window), cx),
        ))
        .into_any_element()
}

/// The call bar's Share control (share flow, 2026-12-16; share-stop.html). Before a share: Share, which opens the share
/// dialog. While sharing, two parts on `--accent`: the label "Sharing {name}", which under the pointer or with keyboard
/// focus turns `--danger` and reads "Stop sharing" (over [`motion::PRESS`], keeping its width so nothing in the bar
/// moves) and stops the share in one press, its name and tooltip always "Stop sharing {name}"; and the arrow, which
/// opens "Your share" and reports pressed while it is open. The control's bounds go to `share_anchor` as it is drawn:
/// "Your share" hangs from them.
///
/// [`motion::PRESS`]: dilla_desktop_ui::tokens::motion::PRESS
fn share_control(w: WindowId, step: BarStep, window: &mut Window, cx: &mut App) -> AnyElement {
    if ui_of(w, cx).is_some_and(|u| u.share_bar_focus.is_none()) {
        let handles = (
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        );
        ui_mut(w, cx).share_bar_focus = Some(handles);
    }
    let Some(ui) = ui_of(w, cx) else {
        return div().into_any_element();
    };
    let Some((label_focus, arrow_focus)) = ui.share_bar_focus.clone() else {
        return div().into_any_element();
    };
    let sharing = ui.state.voice.share.screen;
    let share_anchor = ui.share_anchor.clone();
    let open = ui.your_share == Some(YourShareAt::Bar);
    // `:hover` or `:focus-visible`: the pointer, or the keyboard's focus (a press's focus is not a keyboard's).
    let stop = sharing
        && (ui.share_hover || (label_focus.is_focused(window) && window.last_input_was_keyboard()));
    let name = your_share::share_name_of(ui);
    let was_red = ui.share_was_red;
    if stop && !was_red {
        ui_mut(w, cx).share_was_red = true;
    }
    let label = if sharing {
        share_label(&name, (stop, was_red), step, &label_focus, cx)
    } else {
        tracked_box(
            "voice-share",
            bar_button(
                "voice-share",
                IconName::MonitorUp,
                t("callStage.bar.share"),
                None,
                Tint::Idle,
                None,
                step,
            )
            .track_focus(&label_focus)
            .on_click(|_, window, cx| press_bar_share(window, cx)),
        )
        .into_any_element()
    };
    div()
        .debug_selector(|| "voice-share-anchor".to_owned())
        .relative()
        .flex()
        .items_center()
        .child(
            gpui::canvas(
                move |b, window, _| {
                    // Review m2: the control changed (the arrow came with a share going live in the same frame as the
                    // popover opening): the next frame hangs the popover from where the control is now.
                    if share_anchor.replace(Some(b)) != Some(b) {
                        window.request_animation_frame();
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(label)
        .when(sharing, |d| {
            d.child(tracked_box(
                "voice-share-quality",
                div()
                    .relative()
                    .flex_none()
                    .ml(px(m::QUALITY_SEAM))
                    // Pressed while "Your share" is open: share-stop.html's ring, drawn as the CSS shadows are. A spread
                    // shadow's corners grow with it (the arrow's square left corners stay square, its 6px right ones are
                    // 8px at the gap and 9.5px at the edge), where GPUI's keep the element's own radius; so the ring is
                    // two boxes behind the arrow, over the label's edge as the web's shadow is.
                    .when(open, |d| {
                        let layer = |inset: f32, fill: gpui::Hsla| {
                            div()
                                .absolute()
                                .top(px(-inset))
                                .left(px(-inset))
                                .w(px(m::QUALITY_W + 2.0 * inset))
                                .h(px(m::BAR_BUTTON_H + 2.0 * inset))
                                .rounded_r(radius::MD + px(inset))
                                .bg(fill)
                        };
                        d.child(layer(m::RING_EDGE, color::ACCENT_2))
                            .child(layer(m::RING_GAP, color::BG_2))
                    })
                    .child(
                        div()
                            .id("voice-share-quality-b")
                            .a11y(Role::Button, t("callStage.share.yours"))
                            .toggled(open)
                            .track_focus(&arrow_focus)
                            .relative()
                            .w(px(m::QUALITY_W))
                            .h(px(m::BAR_BUTTON_H))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(color::ACCENT)
                            .rounded_r(radius::MD)
                            .cursor_pointer()
                            .focus_visible(|s| s.shadow(focus_ring()))
                            .child(
                                Icon::new(IconName::ChevronUp)
                                    .size(px(m::QUALITY_GLYPH))
                                    .color(color::ACCENT_INK),
                            )
                            .on_click(|_, window, cx| {
                                // The arrow's press is its own: it never reaches the label beside it.
                                cx.stop_propagation();
                                toggle_your_share(YourShareAt::Bar, window, cx);
                            }),
                    ),
            ))
        })
        .into_any_element()
}

/// The live share's label part: "Sharing {name}" on `--accent`, or "Stop sharing" on `--danger` while `stop`. Both are
/// laid out, so the part keeps the width of the wider; the one showing fades in over `motion::PRESS`.
fn share_label(
    name: &str,
    (stop, was_red): (bool, bool),
    step: BarStep,
    focus: &FocusHandle,
    cx: &App,
) -> AnyElement {
    use dilla_desktop_ui::motion::transition_in;
    use dilla_desktop_ui::tokens::motion;
    let wide = step.words();
    let stop_name = tf("callStage.share.stopName", &[("name", name)]);
    let words = |glyph: IconName, word: String, fg: gpui::Hsla| {
        div()
            .flex()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(m::BAR_BUTTON_GAP))
            .child(
                div()
                    .flex_none()
                    .child(Icon::new(glyph).size(px(m::BAR_GLYPH)).color(fg)),
            )
            .when(wide, |d| {
                d.child(
                    line(
                        word,
                        text::BTN,
                        dilla_desktop_ui::text::root_line_height(text::BTN),
                        fg,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .ellipsis(),
                )
            })
    };
    let sharing = words(
        IconName::MonitorUp,
        tf("callStage.share.sharingName", &[("name", name)]),
        color::ACCENT_INK,
    )
    .debug_selector(|| "voice-share-sharing".to_owned());
    let sharing = if stop {
        sharing.opacity(0.0).into_any_element()
    } else {
        transition_in(sharing, "voice-share-sharing-in", motion::PRESS, cx)
    };
    let w_min = if wide {
        m::SHARE_LABEL_MIN_W
    } else {
        m::BAR_BUTTON_MIN_W
    };
    // `.stopb { transition: background 120ms, color 120ms }`: "Stop sharing" on `--danger` lies over the label and
    // fades in; going back, it fades out (once it was shown: a label that never was red does not flash red).
    let danger = |selector: Option<&'static str>| {
        div()
            .when_some(selector, |d, s| d.debug_selector(move || s.to_owned()))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded_l(radius::MD)
            .bg(color::DANGER)
            .flex()
            .items_center()
            .justify_center()
            .child(words(
                IconName::X,
                t("callStage.bar.stopShare").to_owned(),
                color::DANGER_INK,
            ))
    };
    let red = if stop {
        Some(transition_in(
            danger(Some("voice-share-stop")),
            "voice-share-stop-in",
            motion::PRESS,
            cx,
        ))
    } else {
        was_red.then(|| {
            dilla_desktop_ui::motion::transition_out(
                danger(None),
                "voice-share-stop-out",
                motion::PRESS,
                cx,
            )
        })
    };
    let part = div()
        .id("voice-share")
        .a11y(Role::Button, stop_name.clone())
        .track_focus(focus)
        .relative()
        .flex_none()
        .h(px(m::BAR_BUTTON_H))
        .min_w(px(w_min))
        .max_w(px(m::SHARE_LABEL_MAX_W))
        .px(px(m::BAR_BUTTON_PAD_X))
        .flex()
        .items_center()
        .justify_center()
        // share-stop.html: `border-radius: 6px 0 0 6px`, the arrow's corners close the control.
        .rounded_l(radius::MD)
        .bg(color::ACCENT)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_hover(move |on, window, cx| {
            let id = wid(window);
            if ui_of(id, cx).is_some_and(|u| u.share_hover != *on) {
                ui_mut(id, cx).share_hover = *on;
                window.refresh();
            }
        })
        .on_click(|_, window, cx| press_bar_share(window, cx))
        .child(sharing)
        .children(red);
    // share-stop.html frame 2: the tooltip sits above the control, centred (GPUI's own tooltip hangs from the pointer,
    // over the bar at the window's foot).
    let part = dilla_desktop_ui::components::tooltip::WithTooltip::new(
        "voice-share-tip",
        stop_name,
        &[],
        part,
    );
    tracked_box("voice-share", part).into_any_element()
}

use dilla_desktop_ui::popover::{
    POPOVER_EDGE as SHARE_PANEL_EDGE, corner_above_right as share_panel_corner,
};

/// Tests: [`own_sound_hint`], what `window`'s own share tile says of its sound.
#[cfg(feature = "test-hooks")]
pub fn own_share_hint(window: WindowId, cx: &App) -> Option<SoundHint> {
    own_sound_hint(window, cx)
}

/// Tests: `window`'s media session becomes `session` (a recording one, [`MediaSession::recording`]), as if its client's
/// had started.
#[cfg(feature = "test-hooks")]
pub fn set_test_session(window: WindowId, session: Rc<MediaSession>, cx: &mut App) {
    ui_mut(window, cx).session = Some(session);
}

/// Tests: `window` acts through `client` and has no media session: one live call per process has media, so another
/// person's window of the same test goes without.
#[cfg(feature = "test-hooks")]
pub fn set_test_client(window: WindowId, client: Rc<Client>, cx: &mut App) {
    ui_mut(window, cx).client = Some(client);
}

/// #37: the hint of `window`'s own live share ([`sound_hint`]): the running session's application sound, where
/// application audio exists.
fn own_sound_hint(window: WindowId, cx: &App) -> Option<SoundHint> {
    let ui = ui_of(window, cx)?;
    sound_hint(
        crate::screens::share_picker::apps::available_now(),
        ui.state.voice.share.screen,
        shown_sound(ui).as_ref(),
    )
}

/// The application whose sound the share carries: a running share's is what its session publishes (a source switch
/// that is still opening, or one that failed, keeps the old share's sound); before a share, the choice made.
fn shown_sound(ui: &VoiceUi) -> Option<dilla_media::app_audio::AppSource> {
    match (&ui.session, ui.state.voice.share.screen) {
        (Some(session), true) => session.app_sound(),
        _ => ui.share_sound.app().cloned(),
    }
}

/// #37: the own share tile's caption after "Your screen": the muted-sound glyph and "Sharing without sound" in `--warn`,
/// then Add sound (`--accent`), which opens the application chooser; where application audio does not exist, the
/// "can't" line alone. On a narrow tile the words give way with an ellipsis; the glyph and Add sound stay whole.
///
/// The parts are the caption chip's own flex items (not one row of their own: a row's least width would still count the
/// words), so the words shrink first, then the title, and the glyph and Add sound never do.
fn caption_hint(hint: SoundHint, focus: &FocusHandle, size: gpui::Pixels) -> Vec<AnyElement> {
    let lh = dilla_desktop_ui::text::root_line_height(size);
    let words = match hint {
        SoundHint::AddSound => t("callStage.share.noSound"),
        SoundHint::Unsupported => t("callStage.share.soundUnsupported"),
    };
    let mut parts = vec![
        div()
            .flex_none()
            .child(
                Icon::new(IconName::VolumeOff)
                    .size(px(m::GLYPH))
                    .color(color::WARN),
            )
            .into_any_element(),
        div()
            .debug_selector(|| "voice-tile-sound-words".to_owned())
            .min_w_0()
            // The words give way before the title does (a flex item's shrink is weighted by this factor).
            .flex_shrink(HINT_WORDS_SHRINK)
            .child(line(words, size, lh, color::WARN).ellipsis())
            .into_any_element(),
    ];
    if hint == SoundHint::AddSound {
        parts.push(add_sound_button("voice-tile-add-sound", focus, size, lh).into_any_element());
    }
    parts
}

/// T15: the caption's blocked marker (`block.tile`) and its one-click chip (`callStage.menu.muteForMe`, the person menu's
/// Mute for me: the volume to 0, and back). A person you blocked is still heard in a shared voice channel until it is
/// pressed. The chip's press stops there, so it does not focus the tile.
fn blocked_tags(k: &TileKey, muted: bool, size: gpui::Pixels) -> Vec<AnyElement> {
    let lh = dilla_desktop_ui::text::root_line_height(size);
    let (user, device) = (k.user, k.device.hex());
    let chip_id = format!("voice-tile-blocked-mute-{device}");
    let selector = chip_id.clone();
    vec![
        div()
            .flex_none()
            .debug_selector({
                let id = format!("voice-tile-blocked-{device}");
                move || id.clone()
            })
            .child(line(t("block.tile"), size, lh, color::DANGER).weight(font::WEIGHT_LABEL))
            .into_any_element(),
        div()
            .id(ElementId::Name(chip_id.into()))
            .debug_selector(move || selector.clone())
            .a11y(Role::Button, t("callStage.menu.muteForMe"))
            .tab_stop(true)
            // Beside "blocked" on the narrowest tile its words give way; its name says them whole.
            .min_w_0()
            .px(px(m::CAPTION_CHIP_PAD_X))
            .rounded(radius::MD)
            .bg(if muted {
                color::ACCENT
            } else {
                color::SURFACE_HI
            })
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .a11y_activate(move |window, cx| {
                menu::toggle_mute_for_me(wid(window), user, false, cx);
                window.refresh();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                menu::toggle_mute_for_me(wid(window), user, false, cx);
                window.refresh();
            })
            .child(
                line(
                    t("callStage.menu.muteForMe"),
                    size,
                    lh,
                    if muted { color::BG } else { color::FG_2 },
                )
                .ellipsis(),
            )
            .into_any_element(),
    ]
}

/// #37 fix round 1: how much faster the hint's words shrink than the tile's title on a narrow tile, so the words go
/// first (to their ellipsis) and "Your screen" gives way only after them.
const HINT_WORDS_SHRINK: f32 = 1000.0;

/// How much faster a caption's name shrinks than what stands beside it. So much, that the rest loses nothing at all while
/// the name can still give: a hundredth of a pixel would cost a word its last letters.
const NAME_SHRINK: f32 = 1e9;

/// #37: Add sound, in `--accent`: a Tab stop with the app's focus ring; a press, Enter or Space opens "Your share" (share
/// flow: its sound pills), which gives the focus back here when it closes (and nothing under it: the tile's own press
/// focuses it).
fn add_sound_button(
    id: &'static str,
    focus: &FocusHandle,
    size: gpui::Pixels,
    line_h: f32,
) -> impl IntoElement {
    tracked_box(
        id,
        div()
            .id(ElementId::Name(format!("{id}-b").into()))
            .a11y(Role::Button, t("callStage.share.addSound"))
            .track_focus(focus)
            .tab_stop(true)
            .rounded(radius::SM)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .a11y_activate({
                let back = focus.clone();
                move |window, cx| {
                    open_your_share(YourShareAt::Bar, Some(back.clone()), window, cx);
                }
            })
            .on_click({
                let back = focus.clone();
                move |_, window, cx| {
                    cx.stop_propagation();
                    open_your_share(YourShareAt::Bar, Some(back.clone()), window, cx);
                }
            })
            .relative()
            .child(
                gpui::canvas(
                    |b, window, cx| {
                        let w = wid(window);
                        if ui_of(w, cx).is_some() {
                            ui_mut(w, cx).add_sound_at = Some(b);
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                line(t("callStage.share.addSound"), size, line_h, color::ACCENT)
                    .weight(font::WEIGHT_LABEL),
            ),
    )
}

/// The devices (hex) of `window`'s call whose screen share carries sound.
fn screen_sound_of(window: WindowId, cx: &App) -> std::collections::BTreeSet<String> {
    ui_of(window, cx)
        .and_then(|u| u.session.as_ref())
        .map(|s| s.screen_sound())
        .unwrap_or_default()
}

/// VoiceView.tsx `remoteScreen: { screenAudio }`: another device's screen tile whose share carries no sound.
pub fn silent(state: &AppState, k: &TileKey, sound: &std::collections::BTreeSet<String>) -> bool {
    k.screen && Some(k.device) != state.account.device_id && !sound.contains(&k.device.hex())
}

#[allow(
    dead_code,
    reason = "the count label the voice row's screen-reader text uses (Task 8 draws the row)"
)]
fn count_label(n: usize) -> String {
    tf("voice.count", &[("n", &n.to_string())])
}

#[cfg(test)]
mod tests {
    /// The handover task's refresh handle does not own the client (Forget needs the last `Rc`), and it upgrades while it lives.
    #[test]
    fn the_handover_refresh_handle_does_not_keep_the_client_alive() {
        let strong = std::rc::Rc::new(7u8);
        let weak = super::weak_handle(Some(strong.clone())).expect("a handle");
        assert_eq!(std::rc::Rc::strong_count(&strong), 1);
        assert_eq!(weak.upgrade().as_deref(), Some(&7));
        drop(strong);
        assert!(weak.upgrade().is_none());
        assert!(super::weak_handle::<u8>(None).is_none());
    }

    /// A refused sharing slot (a full call) says so, not "not available here".
    #[test]
    fn a_full_call_s_share_notice_says_sharers_full() {
        use super::{VoiceNotice, notice_text};
        assert_eq!(
            notice_text(VoiceNotice::ShareSlotsFull),
            crate::strings::t("voice.sharersFull")
        );
        assert_ne!(
            notice_text(VoiceNotice::ShareSlotsFull),
            notice_text(VoiceNotice::ShareCancelled)
        );
    }

    /// Final review I1: a device that went names its side, and "did not change" (a refused output switch) is never
    /// shown for a device that went.
    #[test]
    fn a_lost_device_s_notice_names_its_side() {
        use super::{VoiceNotice, notice_text};
        assert_eq!(
            notice_text(VoiceNotice::MicSwitched),
            "Your microphone was disconnected. Dilla switched to System default."
        );
        assert_eq!(
            notice_text(VoiceNotice::SpeakerSwitched),
            "Your speaker was disconnected. Dilla switched to System default."
        );
        // Task 6 review Minor 1: a picked speaker that could not be opened was not disconnected.
        assert_eq!(
            notice_text(VoiceNotice::SpeakerNotOpened),
            "Your speaker could not be opened. Dilla is using System default."
        );
        let refused = crate::strings::t("voice.outputFailed");
        for n in [
            VoiceNotice::MicSwitched,
            VoiceNotice::SpeakerSwitched,
            VoiceNotice::SpeakerNotOpened,
            VoiceNotice::SpeakerLost,
        ] {
            assert_ne!(notice_text(n), refused);
        }
    }

    /// A video's picture carries its tile's rounded corners itself, at the border's inside (GPUI clips no child to its
    /// parent's corners): a stage tile's (`xl` less its edge, 1px) and a DM call tile's (`md`, no border).
    #[gpui::test]
    fn a_video_follows_its_tile_s_rounded_corners(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, ParentElement, Styled, div, px};

        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                (self.0)()
            }
        }
        const PROBE_W: f32 = 160.0;
        const PROBE_H: f32 = 90.0;
        let frame = || {
            let f = image::Frame::new(image::ImageBuffer::from_pixel(
                160,
                90,
                image::Rgba([40, 80, 120, 255]),
            ));
            std::sync::Arc::new(gpui::RenderImage::new(vec![f]))
        };
        let corner = |cx: &mut gpui::TestAppContext, build: Box<dyn Fn() -> gpui::AnyElement>| {
            let (_, vcx) = cx.add_window_view(|_, _| Host(build));
            vcx.run_until_parked();
            vcx.update(|w, _| {
                let s = *w.painted_sprites().last().expect("the video is painted");
                let c = s.corner_radii;
                let min = c
                    .top_left
                    .0
                    .min(c.top_right.0)
                    .min(c.bottom_left.0)
                    .min(c.bottom_right.0);
                px(min / w.painted_scale_factor())
            })
        };
        let edge = super::m::TILE_EDGE;
        let image = frame();
        let got = corner(
            cx,
            Box::new(move || {
                div()
                    .w(px(PROBE_W))
                    .h(px(PROBE_H))
                    .child(super::stage_video(image.clone(), edge))
                    .into_any_element()
            }),
        );
        assert_eq!(
            got,
            dilla_desktop_ui::tokens::radius::XL - px(edge),
            "stage, edge {edge}"
        );
        let image = frame();
        let got = corner(
            cx,
            Box::new(move || {
                div()
                    .w(px(PROBE_W))
                    .h(px(PROBE_H))
                    .child(super::dm_video(image.clone()))
                    .into_any_element()
            }),
        );
        assert_eq!(got, dilla_desktop_ui::tokens::radius::MD, "DM");
    }

    /// Final review I1: a frame's bytes are already BGRA (dilla-media converts to libyuv's ARGB), so the stage passes
    /// them through as they are; only the own camera is mirrored, pixel by pixel, never channel-swapped. Synthetic
    /// two-pixel rows only.
    #[test]
    fn a_frame_s_bgra_is_drawn_as_it_is_and_only_mirrored() {
        let frame = || dilla_media::RemoteFrame {
            width: 2,
            height: 1,
            bgra: std::sync::Arc::new(vec![1, 2, 3, 4, 5, 6, 7, 8]),
            frames: 1,
            stream_height: 1,
        };
        let bytes = |mirror: bool| {
            super::frames::image_of(&frame(), mirror)
                .and_then(|i| i.as_bytes(0).map(<[u8]>::to_vec))
        };
        assert_eq!(bytes(false), Some(vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(bytes(true), Some(vec![5, 6, 7, 8, 1, 2, 3, 4]));
    }

    /// Self-view review m1: a new frame repaints the window only while a stage or DM call box drew video since the
    /// last repaint. A window that shows a text channel (the call's frames still arrive) is not repainted per frame;
    /// the next draw of the stage picks up the newest frame.
    #[test]
    fn a_new_frame_repaints_only_while_video_is_drawn() {
        assert!(matches!(super::video_tick(3, 3, true), super::Tick::Wait));
        assert!(matches!(
            super::video_tick(4, 3, true),
            super::Tick::Repaint(4)
        ));
        assert!(matches!(super::video_tick(4, 3, false), super::Tick::Wait));
    }

    /// Jonas 2026-11-25 (a screenshot of "Rejoining {where}. This can take up…"): while a rejoin waits for this device's
    /// earlier Remove, the panel's label says "Connecting…", as the old client's dock did (useCall.tsx :1101-1102: "the
    /// dock says connecting"); the rejoining sentence is only spoken (useCall.tsx :1105). No label carries a raw
    /// placeholder.
    #[test]
    fn the_dock_says_connecting_while_a_rejoin_waits() {
        use dilla_client::state::voice::OwnCall;
        let at = |phase| OwnCall {
            phase,
            ..OwnCall::default()
        };
        let label = |phase| {
            super::panel::label_text(super::panel::panel_status(&at(phase), "Lounge").label)
        };
        assert_eq!(label(super::CallPhase::WaitingForRemove), "Connecting…");
        assert_eq!(label(super::CallPhase::Joining), "Connecting…");
        for phase in [
            super::CallPhase::Joining,
            super::CallPhase::WaitingForRemove,
            super::CallPhase::In,
        ] {
            assert!(!label(phase).contains('{'), "{phase:?}");
        }
    }

    /// VoiceView.tsx :283/:293: the paused notice's Compare opens Privacy when the window holds no trust record of the
    /// changed contact (its trust not read yet), instead of doing nothing.
    #[gpui::test]
    fn compare_with_no_trust_record_opens_privacy(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        use crate::screens::dms::{self, Nav};
        let went: Rc<RefCell<Vec<Nav>>> = Rc::default();
        let window = cx.add_empty_window();
        let seen = went.clone();
        window.update(|window, cx| {
            dms::set_navigator(
                window.window_handle().window_id(),
                Rc::new(move |to, _, _| seen.borrow_mut().push(to)),
                cx,
            );
            super::compare_changed(dilla_client::state::UserId([7; 16]), window, cx);
        });
        assert_eq!(*went.borrow(), vec![Nav::Privacy]);
    }

    #[test]
    fn the_share_sound_follows_the_window_unless_the_person_chose() {
        use super::ShareSound::{Person, Unset, Window};
        use dilla_media::app_audio::AppSource;
        let app = |pid: u32, label: &str| AppSource {
            serial: u64::from(pid),
            pid,
            label: label.to_owned(),
        };
        let (a, m) = (app(1, "a"), app(2, "m"));
        assert_eq!(Unset.on_share().found(Some(a.clone())), Window(a.clone()));
        assert_eq!(
            Person(Some(m.clone())).found(Some(a.clone())),
            Person(Some(m.clone()))
        );
        // A choice made during the share is not replaced by the window's lookup landing late.
        assert_eq!(Person(None).found(Some(a.clone())), Person(None));
        assert_eq!(Unset.found(None), Unset);
        // Review I4: every share starts fresh; nothing is remembered past a share.
        assert_eq!(Window(a.clone()).on_share(), Unset);
        assert_eq!(Person(Some(m.clone())).on_share(), Unset);
        assert_eq!(Person(None).on_share(), Unset);
        assert_eq!(Window(a).ended(), Unset);
        assert_eq!(Person(None).ended(), Unset);
        assert_eq!(Person(Some(m)).ended(), Unset);
        // Jonas 2026-12-16: a whole screen brings every application's sound but Dilla's, and a choice still wins.
        let all = AppSource::all_but_own();
        assert_eq!(Unset.found(Some(all.clone())), Window(all.clone()));
        assert_eq!(Window(all.clone()).app(), Some(&all));
        assert_eq!(Person(None).found(Some(all.clone())), Person(None));
        assert_eq!(Window(all).on_share(), Unset);
    }

    /// #37: your own live share that sends no sound says so, with Add sound where application audio exists and the
    /// "can't" line where it does not; a share with an application's sound, or no share, says nothing.
    #[test]
    fn sound_hint_states() {
        use super::{SoundHint, sound_hint};
        let app = dilla_media::app_audio::AppSource {
            serial: 1,
            pid: 1,
            label: "Music".to_owned(),
        };
        assert_eq!(sound_hint(true, true, None), Some(SoundHint::AddSound));
        assert_eq!(sound_hint(false, true, None), Some(SoundHint::Unsupported));
        assert_eq!(sound_hint(true, true, Some(&app)), None);
        assert_eq!(sound_hint(true, false, None), None);
        assert_eq!(sound_hint(false, false, None), None);
        assert_eq!(
            crate::strings::t("callStage.share.noSound"),
            "Sharing without sound"
        );
        assert_eq!(crate::strings::t("callStage.share.addSound"), "Add sound");
        assert_eq!(
            crate::strings::t("callStage.share.soundUnsupported"),
            "This system can’t share an app’s sound"
        );
    }

    /// Wave 2 review I-G1, useCall.tsx `outgoingText` (VoiceView.wb2.test.tsx's cases): the ring's line before and after
    /// its 30 s, with and without someone else in the call, declined and not rung.
    #[test]
    fn the_outgoing_line_follows_the_ring_clock() {
        use dilla_client::state::ring::Outgoing;
        let (bob, cy) = (UserId([2; 16]), UserId([3; 16]));
        let name = |u: UserId| {
            if u == bob {
                "bob".to_owned()
            } else {
                "cy".to_owned()
            }
        };
        let line = |out: &Outgoing, others: bool| outgoing_line(out, others, &name);
        let ringing = Outgoing {
            ringing: vec![bob],
            ..Outgoing::default()
        };
        assert_eq!(line(&ringing, false).as_deref(), Some("ringing bob"));
        // 30 s on with nobody answering: no longer ringing, "No answer.".
        let expired = Outgoing {
            expired: true,
            ..ringing.clone()
        };
        assert_eq!(line(&expired, false).as_deref(), Some("No answer."));
        // Someone else is in the call: nothing to say once expired.
        assert_eq!(line(&expired, true), None);
        // Not rung: said, and "No answer." waits for the ring time.
        let not_rung = Outgoing {
            not_rung: vec![bob],
            ..Outgoing::default()
        };
        let said = line(&not_rung, false).unwrap();
        assert!(!said.contains("No answer."), "{said}");
        assert!(!said.contains("ringing"), "{said}");
        let said = line(
            &Outgoing {
                expired: true,
                ..not_rung
            },
            false,
        )
        .unwrap();
        assert!(said.ends_with("No answer."), "{said}");
        // A decline is said, and no "No answer." after it, expired or not.
        let declined = Outgoing {
            declined: vec![cy],
            expired: true,
            ..Outgoing::default()
        };
        assert_eq!(line(&declined, false).as_deref(), Some("cy declined."));
    }

    use super::*;
    use dilla_client::state::voice::flags;

    /// VoiceView.tsx `DmCall`'s `others`: someone else is in the call when a participant is another person, or when the
    /// call has a tile of another device (`call.state.tiles.length > 0`: another member of the call group, the roster here,
    /// before the instance's participant read lists them). Then an expired ring says nothing, not "No answer.".
    #[test]
    fn another_device_in_the_call_group_is_someone_else_in_the_call() {
        use dilla_client::calls::CallPhase;
        use dilla_client::state::ring::Outgoing;
        use dilla_client::state::voice::OwnCall;
        let (me, bob) = (UserId([1; 16]), UserId([2; 16]));
        let (mine, bobs) = (DeviceId([0x11; 16]), DeviceId([0x22; 16]));
        let dm = ChannelId([0xd4; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.account.device_id = Some(mine);
        s.ring.outgoing = Some(Outgoing {
            channel: Some(dm),
            ringing: vec![bob],
            expired: true,
            ..Outgoing::default()
        });
        s.voice.call = OwnCall {
            phase: CallPhase::In,
            channel: Some(dm),
            roster: vec![(me, mine, 0)],
            ..OwnCall::default()
        };
        assert_eq!(outgoing_text(&s, dm).as_deref(), Some("No answer."));
        s.voice.call.roster.push((bob, bobs, 1));
        assert_eq!(outgoing_text(&s, dm), None, "bob's device is in the call");
    }

    /// stats.ts `linkQuality` and VoiceDock.tsx's spoken line.
    #[test]
    fn the_link_quality_follows_the_web_s_thresholds() {
        assert_eq!(link_quality(149, 0.0), LinkQuality::Good);
        assert_eq!(link_quality(150, 0.0), LinkQuality::Poor);
        assert_eq!(link_quality(300, 5.0), LinkQuality::Poor);
        assert_eq!(link_quality(301, 0.0), LinkQuality::Bad);
        assert_eq!(link_quality(20, 5.1), LinkQuality::Bad);
        assert_eq!(
            link_spoken(24, LinkQuality::Poor, Some((38, 71))),
            "Ping 24 milliseconds, poor. Sending 38, receiving 71 kilobits per second."
        );
        assert!(link_spoken(24, LinkQuality::Good, None).contains("Sending —, receiving —"));
    }

    /// VoiceView.tsx `Dock`'s ping: nothing until a ping is read (desktop polish 1: "— ms" is never drawn), "<1 ms" under
    /// a millisecond, else "{ms} ms".
    #[test]
    fn the_ping_reads_as_the_web_s_dock_says_it() {
        assert_eq!(ping_text(None), None);
        assert_eq!(ping_text(Some(0)).as_deref(), Some("<1 ms"));
        assert_eq!(ping_text(Some(42)).as_deref(), Some("42 ms"));
        // Package 8c: the rate follows the ping once one was read.
        assert_eq!(link_text(Some(24), None), "24 ms");
        assert_eq!(
            link_text(Some(24), Some((38, 71))),
            "24 ms · ↑ 38 ↓ 71 kb/s"
        );
    }

    /// Desktop polish 1 (design, Voice): with no ping read yet the line shows the rate alone, or nothing; "— ms" is never
    /// drawn.
    #[test]
    fn no_ping_draws_no_ping() {
        assert_eq!(link_text(None, None), "");
        assert_eq!(link_text(None, Some((38, 71))), "↑ 38 ↓ 71 kb/s");
    }

    /// A voice channel's call (`state_with`'s Lounge) and a DM's, in phase `In`.
    fn own_call_in(channel: ChannelId) -> AppState {
        let (mut s, _) = state_with(&[]);
        s.voice.call = dilla_client::state::voice::OwnCall {
            phase: CallPhase::In,
            channel: Some(channel),
            ..Default::default()
        };
        s
    }

    const LOUNGE: ChannelId = ChannelId([9; 16]);

    /// R13, F1: the panel is shown while a call is not idle, whatever the route (the call's own stage, its DM, the DM
    /// list), and hidden only when the call is truly idle. `dock_shown` takes no route.
    #[test]
    fn dock_shown_holds_on_its_own_stage_and_hides_only_when_idle() {
        assert!(dock_shown(&own_call_in(LOUNGE)), "a voice call");
        assert!(dock_shown(&own_call_in(ChannelId([0xd4; 16]))), "a DM call");
        let mut joining = own_call_in(LOUNGE);
        joining.voice.call.phase = CallPhase::Joining;
        assert!(dock_shown(&joining), "a join");
        let (idle, _) = state_with(&[]);
        assert!(!dock_shown(&idle), "no call");
    }

    /// F2: a rejoin through `Idle` (the next channel set) keeps the panel; a plain `Idle` does not.
    #[test]
    fn a_rejoin_through_idle_keeps_the_dock_shown() {
        let (mut s, _) = state_with(&[]);
        s.voice.call.next = Some(LOUNGE);
        assert!(dock_shown(&s), "between two channels");
        s.voice.call.next = None;
        assert!(!dock_shown(&s), "a real leave");
    }

    /// Design, Voice: while `OwnCall::paused()` the panel says "Call paused" with the place alone (no ping), and the call
    /// is paused; once the epoch passes again the label is the link's and the ping comes back.
    #[test]
    fn a_paused_call_says_paused() {
        let mut s = own_call_in(LOUNGE);
        s.voice.call.ping_ms = Some(24);
        s.voice.call.error = Some("E_UMK_CHANGED".into());
        assert!(s.voice.call.paused());
        let status = panel::panel_status(&s.voice.call, "Lounge");
        assert_eq!(panel::label_text(status.label), "Call paused");
        assert_eq!((status.place.as_str(), status.ping), ("Lounge", None));
        s.voice.call.error = None;
        let status = panel::panel_status(&s.voice.call, "Lounge");
        assert_eq!(panel::label_text(status.label), "Voice connected");
        assert_eq!(status.ping.as_deref(), Some(" · 24 ms"));
    }

    fn state_with(people: &[(u8, u8, u8)]) -> (AppState, Channel) {
        let ch = Channel {
            id: ChannelId([9; 16]),
            community_id: dilla_client::state::CommunityId([1; 16]),
            kind: 1,
            mode: 0,
            name: "Lounge".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: dilla_client::state::ChannelGroupState::Unsupported,
            private: false,
        };
        let mut s = AppState::default();
        s.channels.push(ch.clone());
        s.voice.place(
            ch.id,
            Some(ch.id.0),
            people
                .iter()
                .map(|(u, d, f)| VoiceParticipant {
                    user_id: UserId([*u; 16]),
                    device_id: DeviceId([*d; 16]),
                    flags: *f,
                    own: false,
                })
                .collect(),
        );
        (s, ch)
    }

    #[test]
    fn people_group_devices_by_user_and_a_mute_counts_when_every_device_is_muted() {
        let (s, ch) = state_with(&[
            (1, 1, flags::IN_CALL | flags::SELF_MUTE),
            (1, 2, flags::IN_CALL),
            (2, 3, 7),
        ]);
        let p = people(&s, &ch);
        assert_eq!(p.len(), 2);
        assert!(!p[0].muted, "one live device keeps the person unmuted");
        assert!(p[1].muted && p[1].deafened);
        assert_eq!(count(&s, ch.id), 2);
    }

    /// `state_with`'s call as this device's own: `me` is the viewer's device. `rostered` are the call group's roster (the
    /// MLS members), `room` the SFU room's remote devices, `verified` those whose frames authenticated and `screens`
    /// those a screen stream arrives from.
    fn in_call(
        s: &mut AppState,
        ch: &Channel,
        me: u8,
        (rostered, room, verified, screens): (&[u8], &[u8], &[u8], &[u8]),
    ) {
        let dev = |d: &u8| DeviceId([*d; 16]);
        s.account.device_id = Some(DeviceId([me; 16]));
        s.account.user_id = Some(UserId([me; 16]));
        s.voice.call.channel = Some(ch.id);
        s.voice.call.roster = rostered
            .iter()
            .map(|d| (UserId([*d; 16]), dev(d), u16::from(*d)))
            .collect();
        s.voice.sfu_remotes = room.iter().map(|d| SfuRemote::Device(dev(d))).collect();
        s.voice.verified_peers = verified.iter().map(dev).collect();
        s.voice.screen_streams = screens.iter().map(dev).collect();
    }

    fn devices(t: &[TileKey]) -> Vec<(u8, bool)> {
        t.iter().map(|k| (k.device.0[0], k.screen)).collect()
    }

    fn state_of(s: &AppState, ch: &Channel, device: u8) -> TileState {
        tile_state(s, ch.id, DeviceId([device; 16]))
    }

    /// VoiceView.tsx `callTiles`: a tile is a device of the call. Somebody who is only in the voice list has none, the own
    /// tile is always there (the stage-group parity fixtures hold exactly this).
    #[test]
    fn a_voice_state_only_member_has_no_tile_and_the_own_tile_always_shows() {
        let (mut s, ch) = state_with(&[
            (1, 1, flags::IN_CALL),
            (2, 2, flags::IN_CALL | flags::SELF_MUTE),
            (3, 3, flags::IN_CALL | flags::SCREEN),
        ]);
        in_call(&mut s, &ch, 1, (&[], &[], &[], &[]));
        assert_eq!(devices(&tiles(&s, ch.id)), vec![(1, false)]);
    }

    /// session.ts `tiles()`: a room device is `unverified` when the roster does not list it, `not-heard` when it does and
    /// no frame authenticated, `ok` when one did.
    #[test]
    fn a_room_device_is_unverified_not_heard_or_ok() {
        let (mut s, ch) = state_with(&[
            (1, 1, flags::IN_CALL),
            (2, 2, flags::IN_CALL),
            (3, 3, flags::IN_CALL),
            (4, 4, flags::IN_CALL),
        ]);
        // 2: in the room only; 3: in the room and the roster; 4: in both and heard.
        in_call(&mut s, &ch, 1, (&[3, 4], &[2, 3, 4], &[4], &[]));
        assert_eq!(state_of(&s, &ch, 2), TileState::Unverified);
        assert_eq!(state_of(&s, &ch, 3), TileState::NotHeard);
        assert_eq!(state_of(&s, &ch, 4), TileState::Ok);
        assert_eq!(state_of(&s, &ch, 1), TileState::Ok, "the own tile");
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(1, false), (2, false), (3, false), (4, false)],
            "every one of them has a tile"
        );
    }

    /// A roster member who is not in the SFU room yet has a `connecting` tile, after the room's devices (and the voice
    /// list's order wins among the tiles built).
    #[test]
    fn a_roster_member_not_in_the_room_is_connecting() {
        let (mut s, ch) = state_with(&[(2, 2, flags::IN_CALL), (3, 3, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2, 3, 5], &[3], &[3], &[]));
        assert_eq!(state_of(&s, &ch, 2), TileState::Connecting);
        assert_eq!(state_of(&s, &ch, 5), TileState::Connecting);
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(2, false), (3, false), (1, false), (5, false)],
            "the room's order first, then the unlisted ones with the own device ahead of them"
        );
    }

    /// A device the voice list does not list still gets a tile after the listed ones; the own device leads the unlisted.
    #[test]
    fn an_unlisted_device_gets_a_tile_after_the_listed_ones_and_the_own_device_leads_them() {
        let (mut s, ch) = state_with(&[(2, 2, flags::IN_CALL), (4, 4, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2, 4, 7], &[4, 2, 7], &[4, 2, 7], &[]));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(2, false), (4, false), (1, false), (7, false)],
        );
        // The room lists this device: it takes the room's place.
        let (mut s, ch) = state_with(&[(1, 1, flags::IN_CALL), (2, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 2, (&[1], &[1], &[1], &[]));
        assert_eq!(devices(&tiles(&s, ch.id)), vec![(1, false), (2, false)]);
    }

    /// A remote screen tile needs a real screen stream of an `ok` device; the voice list's `screen` flag alone gives none,
    /// and a stream of a device that is not heard gives none either (media is shown only when `ok`).
    /// The web draws a tile for every SFU remote, a stranger's stream included: a remote in neither the roster nor the voice
    /// list, and one whose identity is no device id at all, is an unverified stream of `userId ''` with no name.
    #[test]
    fn a_stranger_s_stream_is_an_unverified_tile_with_no_name() {
        let (mut s, ch) = state_with(&[(2, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[], &[2, 9], &[], &[]));
        s.voice
            .sfu_remotes
            .push(SfuRemote::Other("guest-7".to_owned()));
        let other = SfuRemote::Other("guest-7".to_owned()).device();
        let t = tiles(&s, ch.id);
        assert_eq!(
            t.len(),
            4,
            "own, device 2, device 9 and the stranger: {t:?}"
        );
        let of = |device: DeviceId| t.iter().find(|k| k.device == device).expect("a tile");
        assert_eq!(of(DeviceId([9; 16])).user, STRANGER_USER);
        assert_eq!(of(other).user, STRANGER_USER);
        for device in [DeviceId([9; 16]), other, DeviceId([2; 16])] {
            assert_eq!(tile_state(&s, ch.id, device), TileState::Unverified);
        }
        assert_eq!(
            name_of(&s, Some(&ch), STRANGER_USER),
            "",
            "userName('') is nothing"
        );
        assert_ne!(
            other,
            SfuRemote::Other("guest-8".to_owned()).device(),
            "each identity has its own tile key"
        );
    }

    /// The SFU's participant order, not the device ids', orders the devices the voice list does not list.
    #[test]
    fn unlisted_remotes_follow_the_room_s_participant_order() {
        let (mut s, ch) = state_with(&[]);
        in_call(&mut s, &ch, 1, (&[9, 5], &[9, 5], &[9, 5], &[]));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(1, false), (9, false), (5, false)],
            "joined 9 then 5: that is the order, not the ids'"
        );
    }

    /// What each state says (CallTile `voiceStateWords`): the words and glyphs, and when a muted person's not-heard tile
    /// says nothing.
    #[test]
    fn each_tile_state_says_its_word() {
        assert_eq!(state_word_text(TileState::Ok, false), None);
        assert_eq!(
            state_word_text(TileState::Connecting, false),
            Some((None, "voice.state.connecting"))
        );
        assert_eq!(
            state_word_text(TileState::NotHeard, false),
            Some((Some("?"), "voice.state.notHeard"))
        );
        assert_eq!(state_word_text(TileState::NotHeard, true), None);
        assert_eq!(
            state_word_text(TileState::Unverified, true),
            Some((Some("!"), "voice.state.unverified")),
            "an unverified stream keeps its word whoever the person is"
        );
        assert_eq!(t("voice.state.connecting"), "connecting");
        assert_eq!(t("voice.state.notHeard"), "not heard yet");
        assert_eq!(t("voice.state.unverified"), "unverified stream");
    }

    #[test]
    fn a_remote_screen_tile_needs_a_stream_of_an_ok_device() {
        let (mut s, ch) = state_with(&[
            (1, 1, flags::IN_CALL),
            (3, 3, flags::IN_CALL | flags::SCREEN),
        ]);
        in_call(&mut s, &ch, 1, (&[3], &[3], &[3], &[]));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(1, false), (3, false)],
            "the flag without a stream: the person only"
        );
        in_call(&mut s, &ch, 1, (&[3], &[3], &[3], &[3]));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(3, true), (1, false), (3, false)],
            "the stream is there: the screen leads"
        );
        in_call(&mut s, &ch, 1, (&[3], &[3], &[], &[3]));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(1, false), (3, false)],
            "not heard yet: no media is shown"
        );
        // The own share is the own device's (`call.state.sharing`), whatever the voice list says.
        s.voice.share.screen = true;
        in_call(&mut s, &ch, 1, (&[], &[], &[], &[]));
        assert_eq!(devices(&tiles(&s, ch.id)), vec![(1, true), (1, false)]);
    }

    /// VoiceView.tsx `stageNotice` (:268-307), per kind: a call paused by a refusal other than a changed identity says
    /// `voice.held`; one paused by a changed identity says `voice.paused` with the contact's name (empty when none is
    /// known) and offers the comparison; a pause comes before a block; a block is `blocked` with Task 18's line; an AFK
    /// move is `info`; an error outside a joined call is no pause. Only `paused` and `blocked` hide media.
    #[test]
    fn the_stage_notice_follows_the_web_s_kinds() {
        use dilla_client::state::ring::{AfkNotice, BlockWhen, CallBlock};
        use dilla_client::state::voice::OwnCall;
        let (mut s, ch) = state_with(&[(1, 1, flags::IN_CALL), (2, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2], &[2], &[2], &[]));
        s.voice.call.phase = CallPhase::In;
        assert_eq!(
            stage_notice(&s, &ch),
            None,
            "a call that runs has no notice"
        );

        s.voice.call.error = Some("E_DEVICE_LIST_STALE".into());
        let held = stage_notice(&s, &ch).expect("held");
        assert_eq!(
            (held.kind, held.text.as_str(), held.compare),
            (NoticeKind::Paused, t("voice.held"), None)
        );

        s.voice.call.error = Some("E_UMK_CHANGED".into());
        let unnamed = stage_notice(&s, &ch).expect("paused, nobody named");
        assert_eq!(
            (unnamed.kind, unnamed.text, unnamed.compare),
            (
                NoticeKind::Paused,
                tf("voice.paused", &[("name", "")]),
                None
            )
        );
        let bea = UserId([2; 16]);
        s.voice.call.changed_user = Some(bea);
        let name = dilla_client::features::ring::name_of(&s, bea);
        let named = stage_notice(&s, &ch).expect("paused, named");
        assert_eq!(
            (named.kind, named.text, named.compare, named.id),
            (
                NoticeKind::Paused,
                tf("voice.paused", &[("name", &name)]),
                Some(bea),
                "voice-paused"
            )
        );

        // A pause stands before a block of the same channel.
        s.ring.blocked = Some(CallBlock {
            channel: ch.id,
            code: "E_DEVICE_UNLISTED".into(),
            changed_user: None,
            when: BlockWhen::Left,
        });
        assert_eq!(
            stage_notice(&s, &ch).map(|n| n.kind),
            Some(NoticeKind::Paused)
        );

        // The call left: the block shows, with Task 18's line.
        s.voice.call = OwnCall {
            error: Some("E_DEVICE_UNLISTED".into()),
            ..OwnCall::default()
        };
        let blocked = stage_notice(&s, &ch).expect("blocked");
        let line = crate::screens::ring::block_notice(&s, ch.id, |_| String::new())
            .expect("Task 18's block notice")
            .text;
        assert_eq!(
            (blocked.kind, blocked.text, blocked.id),
            (NoticeKind::Blocked, line, "voice-blocked")
        );

        // An error outside a joined call (a refused join) is no pause; an AFK move elsewhere is `info`.
        s.ring.blocked = None;
        assert_eq!(stage_notice(&s, &ch), None);
        s.ring.afk_notice = Some(AfkNotice {
            community: ch.community_id,
            channel: None,
            reason: 2,
            seq: 1,
        });
        let info = stage_notice(&s, &ch).expect("the AFK move");
        assert_eq!(
            (info.kind, info.text.as_str(), info.id),
            (NoticeKind::Info, t("afk.elsewhere"), "voice-afk-moved")
        );

        assert!(NoticeKind::Paused.hides_media() && NoticeKind::Blocked.hides_media());
        assert!(!NoticeKind::Info.hides_media());
    }

    /// CallStage.tsx `hideMedia` and session.ts `paused`: a paused call (its epoch refused, `RefusedEpoch::Pause`) keeps
    /// every person tile but draws no frame, no screen tile and nobody speaking; once an epoch passes again (the error
    /// clears) all of it comes back.
    #[test]
    fn a_paused_call_hides_media_and_speaking() {
        let (mut s, ch) = state_with(&[(1, 1, flags::IN_CALL), (2, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2], &[2], &[2], &[2]));
        s.voice.call.phase = CallPhase::In;
        s.voice.speaking.insert(DeviceId([2; 16]));
        let running = (
            devices(&tiles(&s, ch.id)),
            shows_media(&s, ch.id, state_of(&s, &ch, 2)),
            shows_speaking(&s, ch.id, DeviceId([2; 16])),
        );
        assert_eq!(
            running,
            (vec![(2, true), (1, false), (2, false)], true, true)
        );

        s.voice.call.error = Some("E_UMK_CHANGED".into());
        assert!(media_hidden(&s, ch.id));
        assert_eq!(
            devices(&tiles(&s, ch.id)),
            vec![(1, false), (2, false)],
            "the person tiles stay, the screen tile goes"
        );
        assert_eq!(devices(&dm_tiles(&s, ch.id)), vec![(1, false), (2, false)]);
        assert!(!shows_media(&s, ch.id, state_of(&s, &ch, 2)), "no frame");
        assert!(
            !shows_speaking(&s, ch.id, DeviceId([2; 16])),
            "nobody speaks"
        );

        s.voice.call.error = None;
        let resumed = (
            devices(&tiles(&s, ch.id)),
            shows_media(&s, ch.id, state_of(&s, &ch, 2)),
            shows_speaking(&s, ch.id, DeviceId([2; 16])),
        );
        assert_eq!(resumed, running);
    }

    /// One person on two devices is one person, in the stage's title as in the sidebar.
    #[test]
    fn the_topic_counts_people() {
        let (mut s, ch) = state_with(&[(1, 1, flags::IN_CALL), (1, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2], &[2], &[2], &[]));
        s.voice.call.phase = CallPhase::In;
        assert_eq!(stage_topic(&s, ch.id), "1 in voice");
        assert_eq!(count(&s, ch.id), 1);
    }

    /// Task 11: `state_with`'s call with this device (1) and person 2 heard, in phase `In`; `screens` are the devices a
    /// screen stream arrives from, and `own_share` this device's own share.
    fn share_call(screens: &[u8], own_share: bool) -> AppState {
        let (mut s, ch) = state_with(&[(1, 1, flags::IN_CALL), (2, 2, flags::IN_CALL)]);
        in_call(&mut s, &ch, 1, (&[2], &[2], &[2], screens));
        s.voice.call.phase = CallPhase::In;
        s.voice.share.screen = own_share;
        s
    }

    fn share_of(device: u8) -> TileKey {
        TileKey {
            user: UserId([device; 16]),
            device: DeviceId([device; 16]),
            screen: true,
        }
    }

    /// Desktop polish 1 (§5.6): a remote share that appears in the call takes the stage's focus.
    #[test]
    fn a_new_remote_share_takes_focus() {
        let ui = VoiceUi::default();
        let before = share_call(&[], false);
        let after = share_call(&[2], false);
        assert_eq!(auto_focus(&before, &after, &ui), Some(share_of(2)));
        assert_eq!(
            auto_focus(&after, &after, &ui),
            None,
            "a share that was there already takes nothing"
        );
        // A DM call's box has no focus layout: its shares take nothing.
        let mut dm_before = before.clone();
        let mut dm_after = after.clone();
        for s in [&mut dm_before, &mut dm_after] {
            s.channels[0].kind = 3;
        }
        assert_eq!(auto_focus(&dm_before, &dm_after, &ui), None, "a DM call");
    }

    /// Your own share never takes the focus.
    #[test]
    fn your_own_share_does_not() {
        let ui = VoiceUi::default();
        let before = share_call(&[], false);
        let after = share_call(&[], true);
        assert!(
            tiles(&after, LOUNGE).contains(&share_of(1)),
            "the own share's tile"
        );
        assert_eq!(auto_focus(&before, &after, &ui), None);
    }

    /// A tile the person focused (or the grid they went back to) during this call keeps the stage as they left it; the
    /// choice goes with the call.
    #[test]
    fn a_tile_you_focused_keeps_focus() {
        let ui = VoiceUi {
            user_focused: true,
            ..VoiceUi::default()
        };
        let before = share_call(&[], false);
        let after = share_call(&[2], false);
        assert_eq!(auto_focus(&before, &after, &ui), None);
        assert!(user_focus_kept(&before, &after, true), "the call goes on");
        let mut ended = after.clone();
        ended.voice.call.phase = CallPhase::Idle;
        ended.voice.call.channel = None;
        assert!(!user_focus_kept(&after, &ended, true), "the call ended");
        let mut moved = after.clone();
        moved.voice.call.channel = Some(ChannelId([8; 16]));
        assert!(!user_focus_kept(&after, &moved, true), "another call");
    }

    /// Desktop polish 1 (§5.6): a share tile's caption is "{name} · screen" with the LIVE tag; a person tile's is their
    /// name and no tag.
    #[test]
    fn a_share_tile_says_screen_and_live() {
        let s = share_call(&[2], true);
        let ch = s.channels[0].clone();
        let name = name_of(&s, Some(&ch), UserId([2; 16]));
        assert_eq!(
            tile_caption(&s, &ch, &share_of(2)),
            (tf("callStage.screenOf", &[("name", &name)]), true)
        );
        assert_eq!(tf("callStage.screenOf", &[("name", "Sam")]), "Sam · screen");
        let person = TileKey {
            screen: false,
            ..share_of(2)
        };
        assert_eq!(tile_caption(&s, &ch, &person), (name, false));
    }

    /// Desktop polish 1 (§5.6): the speaking edge is a 1px inset `rgba(124,255,142,.6)`, a quiet tile's the 1px hairline.
    #[test]
    fn the_speaking_edge_is_one_px_soft() {
        let (w, c) = tile_edge(true);
        assert_eq!(w, 1.0);
        assert_eq!(
            c,
            gpui::Hsla {
                a: 0.6,
                ..color::OK
            }
        );
        assert_eq!(tile_edge(false), (m::TILE_EDGE, color::HAIRLINE));
    }

    /// Ruling (Signal design wins): a DM call card's speaking edge is the stage tile's 1px soft one.
    #[test]
    fn a_dm_card_s_speaking_edge_is_the_stage_s() {
        assert_eq!(dm_tile_edge(true), tile_edge(true));
        assert_eq!(dm_tile_edge(false), (m::TILE_EDGE, color::HAIRLINE));
    }

    /// Ruling (the prototype's copy): your own share's caption is "Your screen", with the LIVE tag.
    #[test]
    fn your_own_share_says_your_screen() {
        let s = share_call(&[], true);
        let ch = s.channels[0].clone();
        assert_eq!(
            tile_caption(&s, &ch, &share_of(1)),
            (t("callStage.screenYours").to_owned(), true)
        );
        assert_eq!(t("callStage.screenYours"), "Your screen");
    }

    /// Review minor 2: a focused share that ended is dropped as the state moves on, so an Escape on the grid it left is
    /// no choice of the person's and the next share still takes the focus.
    #[test]
    fn a_focused_share_that_ended_is_dropped() {
        let mut ui = VoiceUi {
            state: Arc::new(share_call(&[2], false)),
            focused: Some(share_of(2)),
            ..VoiceUi::default()
        };
        ui.take_state(Arc::new(share_call(&[], false)));
        assert_eq!(ui.focused, None, "the share is gone");
        let person = TileKey {
            screen: false,
            ..share_of(2)
        };
        ui.focused = Some(person.clone());
        ui.take_state(Arc::new(share_call(&[], false)));
        assert_eq!(ui.focused, Some(person), "a tile still there keeps it");
    }
}

#[cfg(test)]
mod strip_tests {
    use super::strip_index;

    /// Desktop polish 2 (§3): the film strip holds every tile but the main one.
    #[test]
    fn strip_index_skips_the_main_tile() {
        assert_eq!(strip_index(0, Some(0)), None);
        assert_eq!(strip_index(3, Some(1)), Some(2));
        assert_eq!(strip_index(0, Some(2)), Some(0));
        assert_eq!(strip_index(4, None), Some(4));
    }
}

#[cfg(test)]
mod entrance_tests {
    use super::*;
    use dilla_desktop_ui::tokens::motion as token;
    use std::time::{Duration, Instant};

    fn key(n: u8) -> TileKey {
        TileKey {
            user: UserId([n; 16]),
            device: DeviceId([n; 16]),
            screen: false,
        }
    }

    /// CallStage.css:59-62: the tiles' delays are 0, 1.5, 3, 4.5, then 6 times `--duration-stagger`.
    #[test]
    fn the_tile_delays_follow_the_nth_child_rules() {
        let ms = |n| tile_delay(n).as_millis();
        assert_eq!(
            [ms(0), ms(1), ms(2), ms(3), ms(4), ms(5), ms(9)],
            [0, 60, 120, 180, 240, 240, 240]
        );
    }

    /// A tile enters once, delayed by its place; a redraw, or the focus layout moving the tiles, enters none again; the
    /// focused tile's face enters when it takes the focus; nothing is remembered once the call's grid is not shown; reduced
    /// motion draws every tile over and plays nothing back when motion returns.
    #[test]
    fn stage_tiles_enter_once_and_the_focused_face_when_it_takes_the_focus() {
        let mut ui = VoiceUi::default();
        let keys = [key(1), key(2), key(3)];
        let t0 = Instant::now();
        let first = ui.enter_stage(&keys, None, true, t0, false);
        assert!(first.running && first.focus.is_none());
        assert_eq!(first.tiles[1], Some((Duration::ZERO, tile_delay(1))));
        // 50ms later: the tiles run on, nothing re-enters.
        let mid = ui.enter_stage(&keys, None, true, t0 + Duration::from_millis(50), false);
        assert_eq!(mid.tiles[0].unwrap().0, Duration::from_millis(50));
        // Focus one: its face enters, the tiles keep their clocks (the layout moved them under other parents).
        let at = t0 + Duration::from_secs(5);
        let calm = ui.enter_stage(&keys, None, true, at, false);
        assert!(!calm.running && calm.tiles.iter().all(Option::is_none));
        let focus = ui.enter_stage(&keys, Some(&keys[1]), true, at, false);
        assert!(focus.running && focus.tiles.iter().all(Option::is_none));
        assert_eq!(focus.focus, Some(Duration::ZERO));
        let over = ui.enter_stage(&keys, Some(&keys[1]), true, at + token::FOCUS_IN, false);
        assert_eq!(
            over,
            StageEnter {
                tiles: vec![None; 3],
                focus: None,
                running: false
            }
        );
        // A new tile joins: it enters now, delayed by its place.
        let more = [key(1), key(2), key(3), key(4)];
        let joined = ui.enter_stage(&more, None, true, at + token::FOCUS_IN, false);
        assert_eq!(joined.tiles[3], Some((Duration::ZERO, tile_delay(3))));
        assert!(joined.tiles[..3].iter().all(Option::is_none));
        // The call's grid goes (leave, preview): everything is forgotten and enters again.
        ui.enter_stage(&more, None, false, at, false);
        assert!(ui.enter_stage(&more, None, true, at, false).tiles[0].is_some());
        // Reduced motion.
        let mut ui = VoiceUi::default();
        let still = ui.enter_stage(&keys, Some(&keys[0]), true, t0, true);
        assert_eq!(
            still,
            StageEnter {
                tiles: vec![None; 3],
                focus: None,
                running: false
            }
        );
        let on = ui.enter_stage(
            &keys,
            Some(&keys[0]),
            true,
            t0 + Duration::from_millis(10),
            false,
        );
        assert!(
            !on.running && on.tiles.iter().all(Option::is_none),
            "{on:?}"
        );
    }
}
