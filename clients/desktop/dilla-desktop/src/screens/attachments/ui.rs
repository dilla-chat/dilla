//! The attachments area's view state (one [`AttachmentsUi`] global per app) and its actions: the trays (one per client and
//! channel, as the worker keeps `trays`), the opened thumbnails and images, the cards' open and save states, the
//! lightbox, the players, the GIF picker and whether files are dragged over the window.
//!
//! Not zeroized (a known limit): the decoded PCM blocks of a player and the copies GPUI keeps of a picture
//! (`gpui::Image` bytes and its decoded frames) are plain buffers; they are freed, not wiped, when let go. The
//! decrypted files themselves are `Zeroizing` until they are handed to a decoder or to GPUI.
//!
//! Decrypted bytes live only here, in memory, as the decoded images GPUI draws and the players' buffers; they go when
//! the card, the lightbox or the player lets them go, and with the app. Nothing is written to disk except a file the
//! person saves (after their choice of path) and a video handed to the system player (`media::write_for_system_player`,
//! in the instance's own directory, wiped at start and exit): only a video the inline player cannot decode
//! ([`super::video`], parity plan Package 12) goes there.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

use dilla_client::Client;
use dilla_client::features::attachments::{
    ATTACHMENT_CAP, AttachmentKind, NewFile, SendCancel, Tray, attachment_kind, safe_name,
};
use dilla_client::features::gifs::{GifItem, GifVariant};
use dilla_client::state::{ChannelId, CommunityId, TimelineItem};
use gpui::{
    App, AppContext as _, FocusHandle, Global, Image, ImageFormat, SharedString, Window, WindowId,
};

use super::media::{self, MediaDecoder, MediaError, Playback};
use super::video::{self, VideoPlayback};
use crate::screens::messages::anew::shown_message;
use crate::strings::{t, tf};

/// Which opened picture: a message's attachment, its thumbnail or the whole file, as one client opened it (review M2:
/// two accounts of one server see the same channel and seq; each keeps its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey {
    /// The opening client's [`Client::serial`].
    pub client: u64,
    pub channel: ChannelId,
    pub seq: u64,
    pub index: u32,
    pub thumb: bool,
}

/// How many opened thumbnails are kept in a session; the least recently used goes first.
pub const THUMBS_KEPT: usize = 512;

/// An entry of the images, the cards or the players, for [`AttachmentsUi::media_owners`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKey {
    Image(ImageKey),
    Player(CardKey),
}

/// A card's attachment, as one client shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardKey {
    /// The client's [`Client::serial`].
    pub client: u64,
    pub channel: ChannelId,
    pub seq: u64,
    pub index: u32,
}

#[derive(Clone)]
pub enum Slot {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

/// A card's open or save in flight, or its failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardStatus {
    Loading,
    Failed(String),
}

/// A media card's player (Attachments.tsx `playState` and the media element).
pub enum Player {
    Loading,
    Ready(Box<Playback>), // boxed: a Windows Playback is 240+ bytes (clippy large_enum_variant)
    /// A video playing in its card (parity plan Package 12).
    Video(Box<VideoState>),
    Error,
}

/// A card's inline video and when the pointer last moved over it (Chromium shows its controls for a moment after).
pub struct VideoState {
    pub playback: VideoPlayback,
    pub motion: Option<Instant>,
    pub menu: VideoMenu,
    /// The card's save, for the ⋮ menu's Download (set as the card draws: it holds the client and the file's name).
    pub save: Option<SaveFn>,
}

/// A card's save, as the ⋮ menu's Download runs it.
pub type SaveFn = Rc<dyn Fn(&mut App)>;

/// The ⋮ menu's state.
#[derive(Clone, Copy, Default)]
pub struct VideoMenu {
    pub open: bool,
    pub at: gpui::Point<gpui::Pixels>,
    pub speed_page: bool,
    /// A page change is under way: the menu's close that follows the pick is not a close.
    pub turning: bool,
}

/// The picture-in-picture window: the card it plays and the window.
pub struct Pip {
    pub key: CardKey,
    pub window: gpui::AnyWindowHandle,
}

/// How long the controls of a playing video stay after the pointer last moved over it.
pub const CONTROLS_LINGER: Duration = Duration::from_millis(2500);

impl VideoState {
    /// Chromium's rule: the controls show while paused or ended, and for a moment after the pointer moves.
    pub fn controls(&self) -> bool {
        self.playback.is_paused()
            || self.playback.ended()
            || self.motion.is_some_and(|m| m.elapsed() < CONTROLS_LINGER)
    }
}

/// A video shown full screen: its card, the window it fills, the focus that takes Escape, and whether the window was
/// made full screen for it (and goes back when it ends).
pub struct Fullscreen {
    pub key: CardKey,
    pub owner: WindowId,
    pub focus: FocusHandle,
    pub made_window_fullscreen: bool,
}

/// The lightbox (Attachments.tsx `LightboxState`): the images of one message and the one shown.
pub struct LightboxState {
    pub channel: ChannelId,
    pub seq: u64,
    /// `(index, name, size)` of each image of the message, in order.
    pub images: Vec<(u32, String, u64)>,
    pub at: usize,
    pub close_focus: FocusHandle,
    /// The button of the picture's menu.
    pub more_focus: FocusHandle,
    /// What has the focus once it is closed: the picture in the conversation, or its message when the picture is gone.
    pub back: Option<FocusHandle>,
    /// The picture shown went while it was open.
    pub gone: bool,
    /// The client whose message it shows (`None` in a drawn fixture, whose whole pictures are already in `images`), and
    /// the window it is drawn in (multi-instance: never another window's).
    pub client: Option<Rc<Client>>,
    pub owner: WindowId,
}

/// The GIF picker (GifPicker.tsx's state).
#[derive(Default)]
pub struct GifState {
    pub channel: Option<ChannelId>,
    pub community: Option<CommunityId>,
    pub query: String,
    pub items: Vec<GifItem>,
    pub previews: HashMap<String, Arc<Image>>,
    pub next: Option<u32>,
    pub loading: bool,
    pub error: bool,
    pub active: Option<usize>,
    pub picking: Option<String>,
    /// Bumped on every search, so a late answer is dropped.
    pub turn: u64,
    /// The search field, made when the picker first draws.
    pub search: Option<gpui::Entity<gpui_component::input::InputState>>,
    /// The client that searches and sends the pick, and the window the picker is drawn in.
    pub client: Option<Rc<Client>>,
    pub owner: Option<WindowId>,
    /// What had the focus when the picker took it (the message box): a pick gives it back.
    pub return_focus: Option<FocusHandle>,
}

/// A tray entry's picture, kept by its tray id (Attachments.tsx `trayPreviews`).
#[derive(Clone)]
pub enum TrayPreview {
    Image(Arc<Image>),
    Gif,
}

/// Attachments.tsx `GIF_PLAY_MS`: a posted GIF plays in its card for at most this long from when it first played.
pub const GIF_PLAY: Duration = Duration::from_secs(5 * 60);

/// A posted GIF's play (Attachments.tsx's autoplay rules): whether at least half of its card was visible when it last
/// painted, and when it first played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GifPlay {
    pub visible: bool,
    pub since: Option<Instant>,
}

impl GifPlay {
    /// Whether it may play at `now`: at least half visible, and within [`GIF_PLAY`] of its first play. After that it
    /// shows its still.
    pub fn may_play(&self, now: Instant) -> bool {
        self.visible
            && self
                .since
                .is_none_or(|s| now.saturating_duration_since(s) < GIF_PLAY)
    }
}

/// Records whether at least half of the GIF card `key` is visible in `window`; answers whether the card's visibility
/// changed. Per window (polish 3 Task 4): the card is visible while any window shows it at least half
/// ([`AttachmentsUi::gif_visible_in`]), so two windows on one channel, one showing it and one not, never flip it.
pub fn set_gif_visible(key: CardKey, window: WindowId, visible: bool, cx: &mut App) -> bool {
    let u = ui(cx);
    let shown = u.gif_visible_in.entry(key).or_default();
    shown.retain(|w| *w != window);
    if visible {
        shown.push(window);
    }
    let any = !shown.is_empty();
    if !any {
        u.gif_visible_in.remove(&key);
    }
    let play = u.gif_plays.entry(key).or_default();
    let changed = play.visible != any;
    play.visible = any;
    changed
}

/// `window` no longer shows any GIF card (closed, or no message log drawn): its visibility flags go, and a card no
/// other window shows is no longer visible.
fn forget_gif_visibility(window: WindowId, cx: &mut App) {
    let u = ui(cx);
    let mut hidden = Vec::new();
    u.gif_visible_in.retain(|card, shown| {
        shown.retain(|w| *w != window);
        if shown.is_empty() {
            hidden.push(*card);
        }
        !shown.is_empty()
    });
    for card in hidden {
        if let Some(play) = u.gif_plays.get_mut(&card) {
            play.visible = false;
        }
    }
}

/// The total decoded size of the whole pictures held for display (polish 3 Task 5): every picture with a holder, the
/// GIFs that play in their cards and the lightbox's pictures, stills and GIFs alike. Past it [`fit_display_budget`]
/// lets go of the lightbox's neighbours, then of the least recently visible cards (which show their stills); the
/// picture the lightbox shows always stays. Thumbnails have their own bound ([`THUMB_BYTES_KEPT`]).
pub const DISPLAY_BYTES_HELD: u64 = 256 * 1024 * 1024;

/// The total decoded size of the opened thumbnails kept (with [`THUMBS_KEPT`]); the least recently used goes first.
pub const THUMB_BYTES_KEPT: u64 = 128 * 1024 * 1024;

/// Who draws a whole picture: an inline GIF card that plays it, or the lightbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Card,
    Lightbox,
}

/// Which holders draw a whole picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Holders {
    pub card: bool,
    pub lightbox: bool,
}

/// One window's sighting of a playing GIF card ([`GifCard::windows`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GifSighting {
    pub window: WindowId,
    /// Seen at least half visible in `window` since that window's last [`gifs_frame_done`].
    pub seen: bool,
    /// The [`AttachmentsUi::gif_ticks`] of `window`'s last sighting (or of its first draw, when not yet seen).
    pub tick: u64,
}

/// A GIF card that plays ([`AttachmentsUi::gif_cards`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifCard {
    /// The windows that drew it, and whether each saw it this frame (polish 3 Task 4: sightings are per (card,
    /// window)). A window's [`gifs_frame_done`] drops its own entry when it did not see the card; the card lets go of
    /// its decode only when no entry is left, so two windows on one channel never flap it.
    pub windows: Vec<GifSighting>,
    /// The [`AttachmentsUi::gif_ticks`] of its last sighting in any window, or of its landing ([`land_image`]).
    pub last_seen: u64,
    /// Let go by [`DISPLAY_BYTES_HELD`] while on screen: it shows its still until it scrolls off.
    pub evicted: bool,
}

impl Holders {
    fn set(&mut self, holder: Holder, on: bool) {
        match holder {
            Holder::Card => self.card = on,
            Holder::Lightbox => self.lightbox = on,
        }
    }

    fn any(&self) -> bool {
        self.card || self.lightbox
    }
}

/// `holder` draws the whole picture `key` (a thumbnail is never held: the LRU keeps those). Its decode stays until every
/// holder has let go.
pub fn hold_whole(key: ImageKey, holder: Holder, cx: &mut App) {
    if !key.thumb {
        ui(cx).holders.entry(key).or_default().set(holder, true);
    }
}

/// `holder` no longer draws the whole picture `key`. When it was the last, the slot (loading or landed), its decoded
/// size and its owner entry go, and GPUI's decode is released ([`release_pictures`]); while another holder draws it,
/// nothing is freed (review focus 3: the card and the lightbox share one decode).
pub fn let_go_whole(key: ImageKey, holder: Holder, cx: &mut App) {
    let u = ui(cx);
    let Some(h) = u.holders.get_mut(&key) else {
        return;
    };
    h.set(holder, false);
    if h.any() {
        return;
    }
    u.holders.remove(&key);
    let gone = u.drop_slot(key);
    release_unshared(gone, cx);
}

/// The playing GIF card of the whole picture `key` paints at least half visible in `window` this frame: it holds its
/// decode (as [`Holder::Card`]) and becomes the most recently visible. One the budget let go while it stayed on screen
/// is only marked seen: it keeps its still.
pub fn gif_seen(key: ImageKey, window: WindowId, cx: &mut App) {
    let u = ui(cx);
    u.gif_ticks += 1;
    let tick = u.gif_ticks;
    let card = u.gif_cards.entry(key).or_insert(GifCard {
        windows: Vec::new(),
        last_seen: tick,
        evicted: false,
    });
    let sighting = GifSighting {
        window,
        seen: true,
        tick,
    };
    match card.windows.iter_mut().find(|s| s.window == window) {
        Some(s) => *s = sighting,
        None => card.windows.push(sighting),
    }
    card.last_seen = tick;
    let evicted = card.evicted;
    if !evicted {
        hold_whole(key, Holder::Card, cx);
    }
}

/// `window` painted its message log (called once a frame, after the rows): each playing GIF `window` drew but did not
/// see since the last call loses `window`'s entry. Per window (polish 3 Task 4): only a card no window's entry is left
/// for lets go of its decode (as [`Holder::Card`]) and is no longer counted visible, so it opens again only once it is
/// back at least half in view; a card another window still shows stays. Its play record (`gif_plays`) stays: the five
/// minutes keep counting.
pub fn gifs_frame_done(window: WindowId, cx: &mut App) {
    let u = ui(cx);
    u.sharp_frames += 1;
    let mut gone = Vec::new();
    u.gif_cards.retain(|key, card| {
        let Some(at) = card.windows.iter().position(|s| s.window == window) else {
            return true;
        };
        if std::mem::take(&mut card.windows[at].seen) {
            return true;
        }
        card.windows.remove(at);
        if !card.windows.is_empty() {
            return true;
        }
        gone.push(*key);
        false
    });
    for key in gone {
        let card = card_of_whole(key);
        let u = ui(cx);
        u.gif_visible_in.remove(&card);
        if let Some(play) = u.gif_plays.get_mut(&card) {
            play.visible = false;
        }
        let_go_whole(key, Holder::Card, cx);
    }
}

/// No message log is drawn in `window` (a stage in its place, no channel, or the window closed): its sightings and
/// visibility flags go, and the playing GIFs no other window shows let go of their decodes.
pub fn gifs_off_screen(window: WindowId, cx: &mut App) {
    if !cx.has_global::<AttachmentsUi>() {
        return;
    }
    forget_gif_visibility(window, cx);
    if !ui(cx)
        .gif_cards
        .values()
        .any(|c| c.windows.iter().any(|s| s.window == window))
    {
        return;
    }
    // Two passes: the first clears this frame's sightings, the second lets go of every card left unseen.
    gifs_frame_done(window, cx);
    gifs_frame_done(window, cx);
}

/// The GIF card `card` as it draws in `window` at `now`: whether it may play, and the whole picture it animates (`None`:
/// its still). A card that may play holds its whole picture and opens it through `open` when it is not there; one the
/// budget let go while on screen ([`GifCard::evicted`]) keeps its still and opens nothing until it scrolls off. A play
/// starts the card's five minutes (`gif_played`) only once its frames are there.
pub fn gif_frames(
    card: CardKey,
    window: WindowId,
    now: Instant,
    open: impl FnOnce(ImageKey, &mut App),
    cx: &mut App,
) -> (bool, Option<Arc<Image>>) {
    if !ui(cx).gif_plays.get(&card).is_some_and(|p| p.may_play(now)) {
        return (false, None);
    }
    let key = whole_of(card);
    let u = ui(cx);
    u.gif_ticks += 1;
    let tick = u.gif_ticks;
    // Drawn in `window`, not yet seen there: this frame's paint marks it seen; `window`'s frame end before that drops
    // its entry, and the last entry's drop lets it go (no open left unheld).
    let shown = u.gif_cards.entry(key).or_insert(GifCard {
        windows: Vec::new(),
        last_seen: tick,
        evicted: false,
    });
    if !shown.windows.iter().any(|s| s.window == window) {
        shown.windows.push(GifSighting {
            window,
            seen: false,
            tick,
        });
    }
    if shown.evicted {
        return (true, None);
    }
    hold_whole(key, Holder::Card, cx);
    if !ui(cx).images.contains_key(&key) {
        open(key, cx);
    }
    let moving = match ui(cx).images.get(&key) {
        Some(Slot::Ready(i)) => Some(i.clone()),
        _ => None,
    };
    if moving.is_some() {
        gif_played(card, now, cx);
    }
    (true, moving)
}

/// The whole picture of the card `card`.
pub fn whole_of(card: CardKey) -> ImageKey {
    ImageKey {
        client: card.client,
        channel: card.channel,
        seq: card.seq,
        index: card.index,
        thumb: false,
    }
}

/// The card of the whole picture `key`.
fn card_of_whole(key: ImageKey) -> CardKey {
    CardKey {
        client: key.client,
        channel: key.channel,
        seq: key.seq,
        index: key.index,
    }
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    static RELEASED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many pictures went through [`release_pictures`] on this thread (a GPUI app and its tests run on one).
#[cfg(any(test, feature = "test-hooks"))]
pub fn released_count() -> usize {
    RELEASED.with(|n| n.get())
}

/// Releases the decodes of `images` that no slot left in `images` (nor the GIF picker) draws: GPUI keys a decode by the
/// picture's bytes, so the same GIF posted twice, or opened by two accounts, shares one, which goes with its last slot.
fn release_unshared(images: Vec<Arc<Image>>, cx: &mut App) {
    if images.is_empty() {
        return;
    }
    let u = ui(cx);
    let live: HashSet<u64> = u
        .images
        .values()
        .filter_map(|s| match s {
            Slot::Ready(i) => Some(i.id()),
            _ => None,
        })
        .chain(
            u.gif
                .iter()
                .flat_map(|g| g.previews.values().map(|i| i.id())),
        )
        .collect();
    let gone: Vec<Arc<Image>> = images
        .into_iter()
        .filter(|i| !live.contains(&i.id()))
        .collect();
    release_pictures(gone, cx);
}

/// Every whole picture of `images` no holder draws goes (a drawn fixture's lightbox puts in all of its message's whole
/// pictures at once), with its decode.
fn sweep_unheld(cx: &mut App) {
    let u = ui(cx);
    let unheld: Vec<ImageKey> = u
        .images
        .keys()
        .filter(|k| !k.thumb && !u.holders.contains_key(k))
        .copied()
        .collect();
    let gone: Vec<Arc<Image>> = unheld.into_iter().flat_map(|k| u.drop_slot(k)).collect();
    release_unshared(gone, cx);
}

/// Past [`DISPLAY_BYTES_HELD`] of decoded pictures held for display, victims are let go in this order (polish 3 Task 5):
/// the lightbox's neighbours (as [`Holder::Lightbox`], in key order; one opens again while it stays a neighbour only
/// once its size fits, [`AttachmentsUi::lightbox_unfit`]), then the playing cards by the lowest [`eviction_rank`] (as
/// [`Holder::Card`]; they keep their stills until they scroll off, [`GifCard::evicted`]), then nothing. The picture the
/// lightbox shows ([`AttachmentsUi::lightbox_current`]) is never picked: alone over the budget it still shows, and
/// everything else goes. Each candidate is tried once per fit (letting go clears the hold that made it one): a
/// neighbour its card also plays keeps its bytes, and the cards come next.
///
/// The card that just `landed` is never picked in its own fit (polish 3 Task 4): the oldest other card goes instead,
/// and when only it is left over the budget it still plays (ruling R9); a later fit may evict it as the oldest. Only
/// while the lightbox shows a decoded picture does it go last, as nothing else may be held beside a picture shown over
/// the budget.
fn fit_display_budget(landed: Option<ImageKey>, cx: &mut App) {
    loop {
        let u = ui(cx);
        if u.display_bytes_held() <= DISPLAY_BYTES_HELD {
            return;
        }
        let current = u.lightbox_current;
        let neighbour = u
            .holders
            .iter()
            .filter(|(k, h)| h.lightbox && Some(**k) != current)
            .map(|(k, _)| *k)
            .min_by_key(|k| (k.client, k.channel.0, k.seq, k.index));
        if let Some(key) = neighbour {
            let size = u.image_bytes.get(&key).copied().unwrap_or(0);
            u.lightbox_unfit.insert(key, size);
            let_go_whole(key, Holder::Lightbox, cx);
            continue;
        }
        let playing = || {
            u.gif_cards.iter().filter(|(k, c)| {
                !c.evicted
                    && Some(**k) != current
                    && u.image_bytes.contains_key(k)
                    && u.holders.get(k).is_some_and(|h| h.card)
            })
        };
        let shown = current.is_some_and(|k| u.image_bytes.contains_key(&k));
        let Some(victim) = playing()
            .filter(|(k, _)| Some(**k) != landed)
            .min_by_key(|(k, c)| eviction_rank(k, c))
            .or_else(|| playing().find(|_| shown))
            .map(|(k, _)| *k)
        else {
            return;
        };
        if let Some(c) = u.gif_cards.get_mut(&victim) {
            c.evicted = true;
        }
        let_go_whole(victim, Holder::Card, cx);
    }
}

/// The order [`fit_display_budget`] evicts playing cards in, lowest first: the least recently visible (`last_seen`).
/// A tie on `last_seen` (ruling R4) breaks by the older sighting tick, which is the card's newest sighting in any
/// window, then by the stable key order (client, channel, seq, index), never by `HashMap` order.
type EvictionRank = (u64, u64, u64, [u8; 16], u64, u32);

fn eviction_rank(key: &ImageKey, card: &GifCard) -> EvictionRank {
    let sighted = card.windows.iter().map(|s| s.tick).max().unwrap_or(0);
    (
        card.last_seen,
        sighted,
        key.client,
        key.channel.0,
        key.seq,
        key.index,
    )
}

/// The GIF card `key` plays now: its first play starts its [`GIF_PLAY`] window.
pub fn gif_played(key: CardKey, now: Instant, cx: &mut App) {
    ui(cx)
        .gif_plays
        .entry(key)
        .or_default()
        .since
        .get_or_insert(now);
}

/// The attachments area's state. One per app, and that is safe by construction (final review sweep): what belongs to a
/// window is keyed by it (`targets`) or carries its owner window and is drawn only there (the lightbox, the GIF picker,
/// the DM notice); what belongs to a client is keyed by its [`Client::serial`] (review M2: trays, previews, images,
/// cards and players) and goes with it in [`release`]; the played-video directories are per instance and are wiped at
/// open and at quit.
#[derive(Default)]
pub struct AttachmentsUi {
    /// Each client's tray of each channel, by `(Client::serial, channel)`.
    pub trays: HashMap<(u64, ChannelId), Tray>,
    pub tray_previews: HashMap<(u64, ChannelId, String), TrayPreview>,
    /// The files, by their tray ids, that each window has said were not cleaned, of a client's tray of a channel: each is
    /// news once.
    not_cleaned: HashMap<(WindowId, u64, ChannelId), HashSet<String>>,
    pub images: HashMap<ImageKey, Slot>,
    /// The landed thumbnails of `images`, least recently used first; at most [`THUMBS_KEPT`] and [`THUMB_BYTES_KEPT`]. A
    /// whole picture is not listed: it goes when its last holder lets go ([`let_go_whole`]), never by this bound.
    pub thumb_lru: VecDeque<ImageKey>,
    /// Who draws each whole picture of `images` (its playing card, the lightbox): one decode for both, which goes with the
    /// last of them ([`hold_whole`], [`let_go_whole`]).
    pub holders: HashMap<ImageKey, Holders>,
    /// The decoded size (all frames, RGBA) of each landed picture of `images`, as its headers say.
    pub image_bytes: HashMap<ImageKey, u64>,
    /// Each image card's sharp picture ([`card_drawn`]), by the thumbnail slot it takes: under way, landed, or failed
    /// (the card keeps its preview and opens nothing again until that slot goes).
    pub sharp: HashMap<ImageKey, Sharp>,
    /// The sharp opens waiting for a free place ([`SHARP_IN_FLIGHT`]), oldest first.
    pub sharp_queue: VecDeque<SharpOpen>,
    /// The cards' sharp pictures made, waiting for GPUI's decode before they take their previews' slots
    /// ([`promote_sharp`]): the preview shows until then, never a blank frame. With their decoded sizes.
    pub sharp_decoded: HashMap<ImageKey, (Arc<Image>, u64)>,
    /// Counts message-log frames ([`gifs_frame_done`]): a waiting sharp open whose card was not drawn since the last
    /// one is dropped before it starts.
    pub sharp_frames: u64,
    /// The GIF cards that play, by their whole picture: the windows that drew each and when it was last seen.
    pub gif_cards: HashMap<ImageKey, GifCard>,
    /// Counts sightings, draws and landings of playing GIFs: a playing GIF's `last_seen` orders the least recently
    /// visible first.
    pub gif_ticks: u64,
    /// The windows that show each posted GIF card at least half ([`set_gif_visible`]); its `GifPlay::visible` is whether
    /// any does. Kept beside `gif_plays`, whose shape the integration tests seed.
    pub gif_visible_in: HashMap<CardKey, Vec<WindowId>>,
    pub cards: HashMap<CardKey, CardStatus>,
    pub players: HashMap<CardKey, Player>,
    /// Each posted GIF's play (its visibility and its first play), by card.
    pub gif_plays: HashMap<CardKey, GifPlay>,
    /// The newest open's generation of each image, card and player (the key names its client): [`release`] drops what
    /// that client opened, whatever channel it is in (a DM's, a left channel's, a thread's; re-review N3).
    pub media_owners: HashMap<MediaKey, u64>,
    /// The saves in flight, by generation: each one writes the path its own dialog chose.
    pub saves: HashMap<u64, CardKey>,
    /// The last open's generation (images, players, saves).
    pub opens: u64,
    pub lightbox: Option<LightboxState>,
    /// The whole picture the lightbox shows ([`lightbox_showing`]): [`fit_display_budget`] never lets go of it.
    pub lightbox_current: Option<ImageKey>,
    /// The lightbox's neighbours [`fit_display_budget`] let go of, with their decoded size then (0 while unknown): one
    /// opens again while it stays a neighbour only once that size fits beside what is held (no decode loop, and a step
    /// to it stays instant once the cards scrolled off); one opens once it is the picture shown.
    pub lightbox_unfit: HashMap<ImageKey, u64>,
    pub gif: Option<GifState>,
    /// The clients released so far (by `Client::serial`, never reused): a DM GIF notice whose read answers after its
    /// client was released is not shown (final review I5). Never pruned: one serial per released client for the
    /// process's life, like the lazily pruned per-client registries of final review M9 (ids only, no client).
    pub released: BTreeSet<u64>,
    /// The picked GIFs being sealed, uploaded and posted ([`send_gif`]): the composer of their client and channel says
    /// "Sending GIF…" until each is sent or failed, and a release cancels its client's before they post.
    pub gif_sends: Vec<GifSend>,
    /// `gifStatus` per server: `None` while asked.
    pub gif_on: HashMap<CommunityId, Option<bool>>,
    /// Per window, what its composer last drew for: where a paste, a drop or a pick in that window goes. Keyed by
    /// window, so with two instances open a file never goes to the other window's client or channel.
    pub targets: HashMap<WindowId, Target>,
    /// Every opened instance's data directory: each one's played-video directory is wiped at quit.
    pub instance_dirs: BTreeSet<PathBuf>,
    /// The video shown full screen, if any.
    pub fullscreen: Option<Fullscreen>,
    /// The video in the picture-in-picture window, if any (one at a time, as in Chromium).
    pub pip: Option<Pip>,
}

/// One picked GIF on its way ([`AttachmentsUi::gif_sends`]): its client (by serial), its channel, and the switch that
/// stops it before it posts.
pub struct GifSend {
    pub owner: u64,
    pub channel: ChannelId,
    pub cancel: SendCancel,
}

/// Whether `client` is sending a picked GIF to `channel` now: its composer says "Sending GIF…".
pub fn gif_sending(client: &Client, channel: ChannelId, cx: &App) -> bool {
    let owner = owner_of(client);
    cx.try_global::<AttachmentsUi>().is_some_and(|u| {
        u.gif_sends
            .iter()
            .any(|g| g.owner == owner && g.channel == channel)
    })
}

/// A window's composer target: its client and its open channel, and the window (its toasts show there).
#[derive(Clone, Default)]
pub struct Target {
    pub client: Option<Rc<Client>>,
    pub channel: Option<ChannelId>,
    pub window: Option<WindowId>,
}

/// The composer target of `window` (empty until its composer draws).
pub fn target(window: &Window, cx: &mut App) -> Target {
    let id = window_id(window);
    ui(cx).targets.get(&id).cloned().unwrap_or_default()
}

pub(crate) fn window_id(window: &Window) -> WindowId {
    window.window_handle().window_id()
}

impl Global for AttachmentsUi {}

/// The global, made on first use.
pub fn ui(cx: &mut App) -> &mut AttachmentsUi {
    cx.default_global::<AttachmentsUi>()
}

/// shell-model.ts `formatSize`.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return tf("shell.attachment.bytes", &[("n", &bytes.to_string())]);
    }
    let mb = bytes >= 1_048_576;
    let value = bytes as f64 / if mb { 1_048_576.0 } else { 1024.0 };
    // JS `toFixed(1)` under 10, else `Math.round` (half up).
    let n = if value < 10.0 {
        format!("{value:.1}")
    } else {
        format!("{}", (value + 0.5).floor())
    };
    tf(
        if mb {
            "shell.attachment.mb"
        } else {
            "shell.attachment.kb"
        },
        &[("n", &n)],
    )
}

/// The format GPUI decodes a picture as, by its signature; `None` for anything that is not one of the four image
/// types drawn inline (an SVG never is).
pub fn image_format(b: &[u8]) -> Option<ImageFormat> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else {
        None
    }
}

/// A picture's pixel size from its header alone (no decode); `None` when the header does not say.
pub(crate) fn dimensions(image: &Image) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(image.bytes()))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// A picture GPUI may decode: one of the four inline types whose headers say all its frames fit `DECODE_BUDGET` (a
/// decompression bomb is never handed over; the card keeps its still or its neutral box).
pub(crate) fn picture(bytes: &[u8]) -> Option<Arc<Image>> {
    if !dilla_client::features::attachments::fits_decode_budget(bytes) {
        return None;
    }
    image_format(bytes).map(|f| Arc::new(Image::from_bytes(f, bytes.to_vec())))
}

/// Remembers the client and the channel `window`'s composer draws for. Windows that are gone are let go (with the
/// client they held).
pub fn track(
    window: &Window,
    client: Option<Rc<Client>>,
    channel: Option<ChannelId>,
    cx: &mut App,
) {
    let live: HashSet<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let dir = client
        .as_ref()
        .and_then(|c| c.prefs().path().parent().map(PathBuf::from));
    let u = ui(cx);
    if let Some(dir) = dir {
        u.instance_dirs.insert(dir);
    }
    u.targets.retain(|w, _| live.contains(w));
    let id = window_id(window);
    u.targets.insert(
        id,
        Target {
            client,
            channel,
            window: Some(id),
        },
    );
}

/// The instance at `data_dir` opens (its client is about to start): a video an earlier run left for the system
/// player (a crash, a kill) is wiped. The app calls it from `start_client` (the controller's hook, Task 12's report).
pub fn instance_opened(data_dir: &std::path::Path, cx: &mut App) {
    media::wipe_open_dir(data_dir);
    ui(cx).instance_dirs.insert(data_dir.to_owned());
}

/// The app quits: every video handed to the system player, by any instance opened in this run, is wiped (the hook in
/// `main.rs`, Task 12's report).
pub fn on_quit(cx: &mut App) {
    for d in &ui(cx).instance_dirs {
        media::wipe_open_dir(d);
    }
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): the windows' targets, the lightbox, the
/// GIF picker and the trays that hold it go, so its store can close.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    if !cx.has_global::<AttachmentsUi>() {
        return;
    }
    let owner = owner_of(client);
    let u = ui(cx);
    u.targets
        .retain(|_, t| !t.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, client)));
    let mut closed_in = None;
    if u.lightbox
        .as_ref()
        .is_some_and(|l| l.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, client)))
    {
        closed_in = u.lightbox.take().map(|l| l.owner);
    }
    let picker = u
        .gif
        .as_ref()
        .is_some_and(|g| g.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, client)));
    u.trays.retain(|(c, _), _| *c != owner);
    u.tray_previews.retain(|(c, _, _), _| *c != owner);
    u.released.insert(owner);
    // Final review R5: a GIF still uploading for this client never posts (a sign-out or Forget came first).
    u.gif_sends.retain(|g| {
        if g.owner == owner {
            g.cancel.cancel();
        }
        g.owner != owner
    });
    if picker {
        close_gifs(cx);
    }
    // Final review I5: the DM GIF notice of any window that asked with it goes.
    crate::per_window::each_mut::<Notice>(cx, |_, n| {
        if n.0.as_ref().is_some_and(|n| Rc::ptr_eq(&n.client, client)) {
            n.0 = None;
        }
    });
    // The decrypted images, the cards' state and the players the client opened go too (re-review N3: by owner, so a
    // DM's, a left channel's and a thread's go as well): a released account's media is not left in the process.
    forget_owner(owner, cx);
    // A video shown full screen whose player went with the client: the window comes back out of full screen now, not
    // only once it draws again.
    let u = ui(cx);
    let gone = u
        .fullscreen
        .as_ref()
        .is_some_and(|f| !u.players.contains_key(&f.key));
    if gone {
        end_video_fullscreen(cx);
    }
    // The lightbox that went with the client: the snow in its window comes back.
    if let Some(window) = closed_in {
        crate::screens::effects::wake(window, cx);
    }
}

/// `window` closed: its composer target, and the lightbox, GIF picker and DM GIF notice drawn in it, go with their
/// client (final review C1). The window's DM GIF notice is per window and goes with it (`per_window`).
pub fn window_closed(window: WindowId, cx: &mut App) {
    if !cx.has_global::<AttachmentsUi>() {
        return;
    }
    let u = ui(cx);
    u.targets.remove(&window);
    u.not_cleaned.retain(|(w, _, _), _| *w != window);
    if u.lightbox.as_ref().is_some_and(|l| l.owner == window) {
        u.lightbox = None;
        let_go_lightbox(cx);
    }
    if ui(cx).gif.as_ref().is_some_and(|g| g.owner == Some(window)) {
        close_gifs(cx);
    }
    // Its sightings and visibility flags go; the playing GIFs no other window shows let go of their decodes.
    gifs_off_screen(window, cx);
}

/// An open of `key` starts: it gets the next generation, which [`still_waiting`] compares (an older open's completion
/// never lands on a newer one's entry).
fn owns(key: MediaKey, cx: &mut App) -> u64 {
    let u = ui(cx);
    u.opens += 1;
    let open = u.opens;
    u.media_owners.insert(key, open);
    open
}

impl MediaKey {
    /// The client (its [`Client::serial`]) whose entry this is.
    pub fn client(&self) -> u64 {
        match self {
            MediaKey::Image(k) => k.client,
            MediaKey::Player(k) => k.client,
        }
    }
}

/// Drops the images, cards, saves and players the client `owner` (its [`Client::serial`]) opened.
pub fn forget_owner(owner: u64, cx: &mut App) {
    let u = ui(cx);
    u.not_cleaned.retain(|(_, c, _), _| *c != owner);
    let gone: Vec<MediaKey> = u
        .media_owners
        .keys()
        .filter(|k| k.client() == owner)
        .copied()
        .collect();
    let mut pictures = Vec::new();
    for key in gone {
        u.media_owners.remove(&key);
        match key {
            MediaKey::Image(k) => pictures.extend(u.drop_slot(k)),
            MediaKey::Player(k) => {
                u.players.remove(&k);
            }
        }
    }
    // Every entry names its client: a card's save state (kept by `saves`, not `media_owners`) goes too.
    let rest: Vec<ImageKey> = u
        .images
        .keys()
        .filter(|k| k.client == owner)
        .copied()
        .collect();
    for k in rest {
        pictures.extend(u.drop_slot(k));
    }
    u.image_bytes.retain(|k, _| k.client != owner);
    u.sharp.retain(|k, _| k.client != owner);
    pictures.extend(
        u.sharp_decoded
            .extract_if(|k, _| k.client == owner)
            .map(|(_, (i, _))| i),
    );
    u.sharp_queue.retain(|o| o.thumb.client != owner);
    u.holders.retain(|k, _| k.client != owner);
    u.lightbox_current = u.lightbox_current.filter(|k| k.client != owner);
    u.lightbox_unfit.retain(|k, _| k.client != owner);
    u.gif_cards.retain(|k, _| k.client != owner);
    u.thumb_lru.retain(|k| k.client != owner);
    u.cards.retain(|k, _| k.client != owner);
    u.players.retain(|k, _| k.client != owner);
    u.gif_plays.retain(|k, _| k.client != owner);
    u.gif_visible_in.retain(|k, _| k.client != owner);
    u.saves.retain(|_, k| k.client != owner);
    // Its decodes leave GPUI too (one another account's slot shares stays).
    release_unshared(pictures, cx);
}

/// What the keys record for `client`: its serial, never reused within the process.
pub fn owner_of(client: &Client) -> u64 {
    client.serial()
}

/// Whether the open of `key` with generation `open` may still land: it is still the entry's newest open and the entry
/// still waits for it. A release ([`forget_owner`]) while the open was in flight drops both, and the completion then
/// keeps nothing (re-review N3: a late completion never brings plaintext or a player back without an owner).
fn still_waiting(open: u64, key: MediaKey, cx: &mut App) -> bool {
    let u = ui(cx);
    u.media_owners.get(&key) == Some(&open)
        && match key {
            MediaKey::Image(k) => matches!(u.images.get(&k), Some(Slot::Loading)),
            MediaKey::Player(k) => matches!(u.players.get(&k), Some(Player::Loading)),
        }
}

/// An image's open landed: `slot` is kept only while [`still_waiting`]; otherwise it is dropped. Answers whether it was
/// kept.
fn land_image(open: u64, key: ImageKey, slot: Slot, bytes: u64, cx: &mut App) -> bool {
    if !still_waiting(open, MediaKey::Image(key), cx) {
        return false;
    }
    let u = ui(cx);
    if matches!(slot, Slot::Ready(_)) {
        u.image_bytes.insert(key, bytes);
    }
    u.images.insert(key, slot);
    if key.thumb {
        if !u.thumb_lru.contains(&key) {
            u.thumb_lru.push_back(key);
        }
        u.touch_thumb(key);
        let gone = u.evict_thumbs();
        release_unshared(gone, cx);
    } else {
        // Seen at landing (polish 3 Task 4): a playing card's last sighting may date from the frame that opened it, so
        // it would be the oldest and evict itself. It is the most recently visible now, and its own fit skips it.
        u.gif_ticks += 1;
        let tick = u.gif_ticks;
        if let Some(card) = u.gif_cards.get_mut(&key) {
            card.last_seen = tick;
        }
        fit_display_budget(Some(key), cx);
    }
    true
}

impl AttachmentsUi {
    /// The decoded size of the whole pictures a holder draws (playing cards and the lightbox), for
    /// [`DISPLAY_BYTES_HELD`]; one still opening counts nothing yet.
    fn display_bytes_held(&self) -> u64 {
        self.holders
            .keys()
            .map(|k| self.image_bytes.get(k).copied().unwrap_or(0))
            .sum()
    }

    /// Marks the landed thumbnail `key` the most recently used; a no-op when it is not listed.
    pub fn touch_thumb(&mut self, key: ImageKey) {
        if let Some(at) = self.thumb_lru.iter().position(|k| *k == key) {
            self.thumb_lru.remove(at);
            self.thumb_lru.push_back(key);
        }
    }

    /// Drops the least recently used thumbnails (with their decoded sizes and owner entries) beyond [`THUMBS_KEPT`] or
    /// [`THUMB_BYTES_KEPT`]; the newest always stays. Answers the pictures dropped, whose decodes the caller releases.
    #[must_use]
    pub fn evict_thumbs(&mut self) -> Vec<Arc<Image>> {
        let mut bytes: u64 = self
            .thumb_lru
            .iter()
            .map(|k| self.image_bytes.get(k).copied().unwrap_or(0))
            .sum();
        let mut gone = Vec::new();
        while self.thumb_lru.len() > THUMBS_KEPT
            || (bytes > THUMB_BYTES_KEPT && self.thumb_lru.len() > 1)
        {
            let Some(old) = self.thumb_lru.pop_front() else {
                break;
            };
            bytes -= self.image_bytes.get(&old).copied().unwrap_or(0);
            gone.extend(self.drop_slot(old));
        }
        gone
    }

    /// Drops the slot `key` with its decoded size and owner entry (an open in flight then lands nothing); answers its
    /// pictures that had landed (the slot's, and a card's sharp picture still waiting for its decode), for their decodes
    /// to be released.
    fn drop_slot(&mut self, key: ImageKey) -> Vec<Arc<Image>> {
        self.image_bytes.remove(&key);
        // A card's sharp picture lives in its thumbnail's slot: it goes with it (an open under way then lands nothing).
        self.sharp.remove(&key);
        let waiting = self.sharp_decoded.remove(&key).map(|(i, _)| i);
        self.media_owners.remove(&MediaKey::Image(key));
        let landed = match self.images.remove(&key) {
            Some(Slot::Ready(i)) => Some(i),
            _ => None,
        };
        landed.into_iter().chain(waiting).collect()
    }
}

/// A save starts: it has its own generation in `saves` (two saves of one card each write their own path), and the
/// card shows it opening.
fn save_started(key: CardKey, cx: &mut App) -> u64 {
    let u = ui(cx);
    u.opens += 1;
    let open = u.opens;
    u.saves.insert(open, key);
    u.cards.insert(key, CardStatus::Loading);
    open
}

/// Whether the save `open` may go on: its client was not released.
fn save_live(open: u64, cx: &mut App) -> bool {
    ui(cx).saves.contains_key(&open)
}

/// The save `open` finished: its failure (`Some`) is shown, or, once no other save of the card is in flight, the card is
/// done (`None`). A released client's save lands nothing. Answers whether it landed.
fn land_save(open: u64, status: Option<CardStatus>, cx: &mut App) -> bool {
    let u = ui(cx);
    let Some(key) = u.saves.remove(&open) else {
        return false;
    };
    match status {
        Some(s) => {
            u.cards.insert(key, s);
        }
        None if !u.saves.values().any(|k| *k == key) => {
            u.cards.remove(&key);
        }
        None => {}
    }
    true
}

/// A player's open landed: `start` (which starts the device's playback, or opens the system player) runs only while
/// [`still_waiting`], so a released client's audio never starts; its player, if any, is kept. Answers whether it ran.
fn land_player(
    open: u64,
    key: CardKey,
    start: impl FnOnce(&mut App) -> Option<Player>,
    cx: &mut App,
) -> bool {
    if !still_waiting(open, MediaKey::Player(key), cx) {
        return false;
    }
    match start(cx) {
        Some(p) => ui(cx).players.insert(key, p),
        None => ui(cx).players.remove(&key),
    };
    true
}

/// `client`'s tray of `channel`, made on first use.
pub fn tray_of(client: &Client, channel: ChannelId, cx: &mut App) -> Tray {
    ui(cx)
        .trays
        .entry((owner_of(client), channel))
        .or_insert_with(|| client.attachments().tray(channel))
        .clone()
}

/// Attachments.tsx `attachFiles`: the files join the tray (a toast for a file over 25 MB, the tray's own refusal of
/// an eleventh file), each picture with its preview.
///
/// Whether the files landed in the tray: `false` when there was nothing to attach or the tray refused them (its own
/// toast says why).
pub fn attach(
    to: Target,
    files: Vec<NewFile>,
    previews: Vec<Option<TrayPreview>>,
    cx: &mut App,
) -> bool {
    let (Some(client), Some(channel), shown_in) = (to.client, to.channel, to.window) else {
        return false;
    };
    if files.is_empty() {
        return false;
    }
    let tray = tray_of(&client, channel, cx);
    let owner = owner_of(&client);
    let sizes: Vec<u64> = files.iter().map(|f| f.size).collect();
    if super::raises_over_cap_toast(&sizes, tray.entries().len()) {
        dilla_desktop_ui::components::toast::show_error_toast_in(
            shown_in,
            t("shell.tray.overLimitToast"),
            cx,
        );
    }
    let landed = match client.attachments().attach(&tray, files) {
        Ok(ids) => {
            let u = ui(cx);
            for (id, p) in ids.into_iter().zip(previews) {
                if let Some(p) = p {
                    u.tray_previews.insert((owner, channel, id), p);
                }
            }
            true
        }
        Err(e) => {
            let text = if e.code() == "E_ATTACHMENT_COUNT" {
                t("shell.tray.tooMany").to_owned()
            } else {
                tf("shell.banner.commandError", &[("code", &e.code())])
            };
            dilla_desktop_ui::components::toast::show_error_toast_in(shown_in, text, cx);
            false
        }
    };
    cx.refresh_windows();
    landed
}

/// A file from disk, with its preview when it is a still picture (a GIF gets the GIF card).
pub fn file_from_path(path: &std::path::Path) -> Option<(NewFile, Option<TrayPreview>)> {
    let file = NewFile::from_path(path).ok()?;
    let mime = dilla_client::features::attachments::mime_of(&file.name);
    let preview = match mime {
        "image/gif" => Some(TrayPreview::Gif),
        m if attachment_kind(m) == AttachmentKind::Image && file.size <= ATTACHMENT_CAP => {
            dilla_client::features::attachments::read_bounded(path)
                .ok()
                .filter(|b| b.len() as u64 <= ATTACHMENT_CAP)
                .and_then(|b| picture(&b))
                .map(TrayPreview::Image)
        }
        _ => None,
    };
    Some((file, preview))
}

/// Pasted pictures (Ctrl+V): each becomes a PNG-named file with its preview.
pub fn attach_images(to: Target, images: Vec<Image>, cx: &mut App) {
    let mut files = Vec::new();
    let mut previews = Vec::new();
    for (i, image) in images.into_iter().enumerate() {
        let (ext, mime) = match image.format {
            ImageFormat::Png => ("png", "image/png"),
            ImageFormat::Jpeg => ("jpg", "image/jpeg"),
            ImageFormat::Webp => ("webp", "image/webp"),
            ImageFormat::Gif => ("gif", "image/gif"),
            _ => continue,
        };
        let name = if i == 0 {
            format!("image.{ext}")
        } else {
            format!("image-{}.{ext}", i + 1)
        };
        previews.push(if mime == "image/gif" {
            Some(TrayPreview::Gif)
        } else {
            picture(&image.bytes).map(TrayPreview::Image)
        });
        files.push(NewFile::from_bytes(&name, mime, image.bytes));
    }
    attach(to, files, previews, cx);
}

/// Opens the person's file dialog and attaches what they pick (the paperclip) to `window`'s channel as it is now.
pub fn pick_files(window: &Window, cx: &mut App) {
    let to = target(window, cx);
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = rx.await else {
            return;
        };
        attach_paths(to, paths, cx).await;
    })
    .detach();
}

/// Picked or dropped files: their sizes and previews are read off the UI thread, then they join the tray.
pub async fn attach_paths(to: Target, paths: Vec<PathBuf>, cx: &mut gpui::AsyncApp) {
    let picked: Vec<_> = cx
        .background_executor()
        .spawn(async move { paths.iter().filter_map(|p| file_from_path(p)).collect() })
        .await;
    cx.update(|cx| {
        let (files, previews) = picked.into_iter().unzip();
        attach(to, files, previews, cx);
    });
}

/// Removes a tray entry (and its preview).
pub fn discard(client: &Client, channel: ChannelId, id: String, cx: &mut App) {
    let tray = tray_of(client, channel, cx);
    ui(cx)
        .tray_previews
        .remove(&(owner_of(client), channel, id.clone()));
    client.attachments().discard(&tray, id);
    cx.refresh_windows();
}

/// Reads out `said` of the `files` (their tray ids) of `owner`'s tray of `channel` that were not cleaned, when one of them
/// is new. The tray asks once it reads no file any more, so files picked together are told together.
pub fn say_not_cleaned(
    (owner, channel): (u64, ChannelId),
    files: Vec<String>,
    said: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = (window.window_handle().window_id(), owner, channel);
    let told = &mut ui(cx).not_cleaned;
    let Some(said) = said else {
        told.remove(&key);
        return;
    };
    let told = told.entry(key).or_default();
    let known = told.len();
    told.extend(files);
    if told.len() > known {
        // After the frame that shows it.
        window.defer(cx, move |window, cx| {
            dilla_desktop_ui::a11y::announce_once_polite(said, window, cx);
        });
    }
}

/// Whether `client`'s tray of `channel` holds a file.
pub fn has_files(client: &Client, channel: ChannelId, cx: &mut App) -> bool {
    ui(cx)
        .trays
        .get(&(owner_of(client), channel))
        .is_some_and(|t| !t.entries().is_empty())
}

/// The descriptors a send carries, taken from `client`'s tray of `channel`; `Err` with the toast's text while a file is
/// not ready (`shell.tray.notReady`). The composer's send calls it (the integration hook named in Task 12's report).
pub fn take_for_send(
    client: &Client,
    channel: ChannelId,
    cx: &mut App,
) -> Result<Vec<dilla_client::features::attachments::Descriptor>, &'static str> {
    let owner = owner_of(client);
    let Some(tray) = ui(cx).trays.get(&(owner, channel)).cloned() else {
        return Ok(Vec::new());
    };
    if !tray.all_ready() {
        return Err(t("shell.tray.notReady"));
    }
    let out = tray.take_all().map_err(|_| t("shell.tray.notReady"))?;
    ui(cx)
        .tray_previews
        .retain(|(o, c, _), _| (*o, *c) != (owner, channel));
    Ok(out)
}

/// What an open answers: the decrypted file (`Zeroizing`), or why not.
pub type OpenAnswer = tokio::sync::oneshot::Receiver<
    Result<dilla_client::features::attachments::Opened, dilla_client::ClientError>,
>;

/// Opens a thumbnail or a whole picture once; the card or the lightbox draws it when it is ready.
pub fn ensure_image(client: &Client, key: ImageKey, cx: &mut App) {
    let u = ui(cx);
    if u.images.contains_key(&key) {
        // A thumbnail drawn again is the most recently used.
        u.touch_thumb(key);
        return;
    }
    let rx = client
        .attachments()
        .open(key.channel, key.seq, key.index, key.thumb);
    ensure_image_from(key, rx, cx);
}

/// [`ensure_image`] with the open already started (`rx`); the tests drive it with their own answers.
pub fn ensure_image_from(key: ImageKey, rx: OpenAnswer, cx: &mut App) {
    ui(cx).images.insert(key, Slot::Loading);
    let open = owns(MediaKey::Image(key), cx);
    cx.spawn(async move |cx| {
        // The decrypted bytes are `Zeroizing`: they are wiped when `opened` drops, here.
        // The decode budget check and the byte copy run off the UI thread; it receives a ready `Arc<Image>`.
        // Its decoded size (all frames, as its headers say) counts against the thumbnails' and the playing GIFs' bounds.
        let (slot, bytes) = match rx.await {
            Ok(Ok(opened)) => {
                cx.background_spawn(async move {
                    let bytes = dilla_client::features::attachments::decoded_size(&opened.bytes)
                        .unwrap_or(0);
                    (
                        picture(&opened.bytes).map_or(Slot::Failed, Slot::Ready),
                        bytes,
                    )
                })
                .await
            }
            _ => (Slot::Failed, 0),
        };
        cx.update(|cx| {
            // Released meanwhile: the decoded picture is dropped, never cached without an owner.
            if land_image(open, key, slot, bytes, cx) {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Jonas 2026-12-18: an image card opens its whole file, for a picture as sharp as the card, up to this size (the
/// attachment's own size, as its message says: nothing is downloaded to learn it); a bigger one keeps its preview until it
/// is opened in the lightbox. No setting.
pub const SHARP_MAX: u64 = 10 * 1024 * 1024;

/// Final review of #286: a card's whole file is decoded only when its header names at most this many pixels (24 MP). A
/// PNG under [`SHARP_MAX`] can name 8192 x 8192 (256 MB decoded); such a picture keeps its preview in the card, and the
/// lightbox keeps its own bound.
pub const SHARP_MAX_PIXELS: u64 = 24_000_000;

/// Final review of #286: at most this many sharp pictures are fetched and decoded at once; the other cards wait in
/// [`AttachmentsUi::sharp_queue`], so ten posted pictures never decode together on GPUI's shared background pool.
pub const SHARP_IN_FLIGHT: usize = 2;

/// An image card's sharp picture ([`AttachmentsUi::sharp`]), with the device-pixel box it is (or was) made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharp {
    /// Waiting for a free place ([`SHARP_IN_FLIGHT`]), with its open's generation and the [`AttachmentsUi::sharp_frames`]
    /// it was last drawn at: one not drawn since the last frame is dropped before it starts.
    Queued {
        generation: u64,
        target: (u32, u32),
        drawn: u64,
    },
    /// Its open and decode are under way.
    Loading { generation: u64, target: (u32, u32) },
    /// Made, waiting for GPUI's decode of it ([`AttachmentsUi::sharp_decoded`]); the preview shows meanwhile.
    Decoded { target: (u32, u32) },
    /// It took its preview's slot.
    Ready { target: (u32, u32) },
    /// It did not open or decode: the preview stays.
    Failed,
    /// Its header names more than [`SHARP_MAX_PIXELS`]: never decoded, the preview stays.
    TooLarge,
}

/// A card's open, waiting in [`AttachmentsUi::sharp_queue`]: its preview's slot, its generation, and the open itself.
pub struct SharpOpen {
    thumb: ImageKey,
    generation: u64,
    open: Box<dyn FnOnce() -> OpenAnswer>,
}

/// What a sharp open came to.
enum Sharpened {
    /// The card's slot went while the file was fetched: nothing was decoded.
    Dropped,
    Failed,
    TooLarge,
    Ready(Arc<Image>, u64),
}

/// Whether an image card of `mime` and `size` bytes opens its whole file ([`card_drawn`]): a still image up to
/// [`SHARP_MAX`]. A GIF keeps its own rules (it plays its whole file in its card, or shows its still).
pub fn sharpens(mime: &str, size: u64) -> bool {
    mime != "image/gif" && size <= SHARP_MAX
}

/// The image card of the preview `thumb` is drawn (so it is on screen; a message scrolled far off draws no card). Once
/// the preview has landed, an image that [`sharpens`] opens its whole file once, through `open` (the lightbox's own open
/// and decrypt, `Attachments::open_for_card`, which leaves the session's blob cache as it is), and its first frame is
/// scaled down to cover `target` (the card's picture box in device pixels) off the UI thread. At most
/// [`SHARP_IN_FLIGHT`] run at once; the rest wait, and one no longer drawn is dropped before it starts. The result takes
/// the preview's slot: the card's box does not change, so nothing moves, and it is kept under the previews' bounds
/// ([`THUMBS_KEPT`], [`THUMB_BYTES_KEPT`]). A card drawn again while it waits or opens (in another window too) opens
/// nothing more; one drawn for another device-pixel box (a denser screen) is made again once, at that size. An open or
/// a decode that fails leaves the preview, with one log line that names nothing.
pub fn card_drawn(
    thumb: ImageKey,
    (mime, size): (&str, u64),
    target: (u32, u32),
    open: impl FnOnce() -> OpenAnswer + 'static,
    cx: &mut App,
) {
    if !thumb.thumb || !sharpens(mime, size) {
        return;
    }
    let u = ui(cx);
    // A settled preview: shown, or (missing or unreadable) failed, which the whole file may still replace.
    if !matches!(u.images.get(&thumb), Some(Slot::Ready(_) | Slot::Failed)) {
        return;
    }
    let frames = u.sharp_frames;
    match u.sharp.get_mut(&thumb) {
        Some(Sharp::Queued { drawn, .. }) => {
            *drawn = frames;
            return;
        }
        Some(Sharp::Ready { target: made }) if *made != target => {}
        Some(_) => return,
        None => {}
    }
    u.opens += 1;
    let generation = u.opens;
    u.sharp.insert(
        thumb,
        Sharp::Queued {
            generation,
            target,
            drawn: frames,
        },
    );
    u.sharp_queue.push_back(SharpOpen {
        thumb,
        generation,
        open: Box::new(open),
    });
    pump_sharp(cx);
}

/// Starts waiting sharp opens while fewer than [`SHARP_IN_FLIGHT`] run. One whose card was not drawn since the last
/// frame, or whose preview's slot went, is dropped unstarted (its card queues it again when it is drawn).
fn pump_sharp(cx: &mut App) {
    loop {
        let u = ui(cx);
        let running = u
            .sharp
            .values()
            .filter(|s| matches!(s, Sharp::Loading { .. }))
            .count();
        if running >= SHARP_IN_FLIGHT {
            return;
        }
        let Some(next) = u.sharp_queue.pop_front() else {
            return;
        };
        let Some(Sharp::Queued {
            generation,
            target,
            drawn,
        }) = u.sharp.get(&next.thumb).copied()
        else {
            continue;
        };
        if generation != next.generation {
            continue;
        }
        let shown = matches!(
            u.images.get(&next.thumb),
            Some(Slot::Ready(_) | Slot::Failed)
        );
        if !shown || drawn + 1 < u.sharp_frames {
            u.sharp.remove(&next.thumb);
            continue;
        }
        u.sharp
            .insert(next.thumb, Sharp::Loading { generation, target });
        start_sharp(next, target, cx);
    }
}

#[cfg(test)]
thread_local! {
    /// The previews whose whole file reached the decoder, on this thread (the tests drive one app per thread).
    static SHARP_DECODES: std::cell::RefCell<Vec<ImageKey>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The whole file of a card, decoded and scaled down to `target`: refused unread past [`SHARP_MAX_PIXELS`] (or with no
/// header to read).
fn card_picture(bytes: &[u8], target: (u32, u32)) -> Sharpened {
    match dilla_client::features::attachments::header_info(bytes) {
        Some((w, h, _)) if u64::from(w) * u64::from(h) <= SHARP_MAX_PIXELS => {}
        Some(_) => return Sharpened::TooLarge,
        None => return Sharpened::Failed,
    }
    match dilla_client::features::attachments::cover_picture(bytes, target.0, target.1) {
        Some((png, w, h)) => Sharpened::Ready(
            Arc::new(Image::from_bytes(ImageFormat::Png, png)),
            u64::from(w) * u64::from(h) * 4,
        ),
        None => Sharpened::Failed,
    }
}

/// Runs one sharp open: the fetch, then (only while the card's slot and this open are still there) the decode off the UI
/// thread; then the next waiting open starts.
fn start_sharp(next: SharpOpen, target: (u32, u32), cx: &mut App) {
    let SharpOpen {
        thumb,
        generation,
        open,
    } = next;
    let rx = open();
    cx.spawn(async move |cx| {
        let answer = rx.await;
        let live = cx.update(|cx| {
            let u = ui(cx);
            u.sharp.get(&thumb) == Some(&Sharp::Loading { generation, target })
                && u.images.contains_key(&thumb)
        });
        // The decrypted file is `Zeroizing`: it is wiped when `opened` drops, after the scale-down, off the UI thread.
        let outcome = match answer {
            _ if !live => Sharpened::Dropped,
            Ok(Ok(opened)) => {
                #[cfg(test)]
                SHARP_DECODES.with(|d| d.borrow_mut().push(thumb));
                cx.background_spawn(async move { card_picture(&opened.bytes, target) })
                    .await
            }
            _ => Sharpened::Failed,
        };
        cx.update(|cx| {
            if land_sharp(generation, thumb, target, outcome, cx) {
                cx.refresh_windows();
            }
            pump_sharp(cx);
        });
    })
    .detach();
}

/// A card's sharp open came to `outcome`. Kept only while its open is still the one under way (a release, or the
/// preview's slot going, drops it); a picture waits for GPUI's decode ([`promote_sharp`]). Answers whether the card
/// should draw again.
fn land_sharp(
    generation: u64,
    thumb: ImageKey,
    target: (u32, u32),
    outcome: Sharpened,
    cx: &mut App,
) -> bool {
    let u = ui(cx);
    if u.sharp.get(&thumb) != Some(&Sharp::Loading { generation, target }) {
        return false;
    }
    let (image, bytes) = match outcome {
        Sharpened::Ready(image, bytes) => (image, bytes),
        Sharpened::Dropped => {
            u.sharp.remove(&thumb);
            return false;
        }
        Sharpened::TooLarge => {
            u.sharp.insert(thumb, Sharp::TooLarge);
            log::info!(
                "attachments: an image card's picture is too large to sharpen; it keeps its preview"
            );
            return false;
        }
        Sharpened::Failed => {
            u.sharp.insert(thumb, Sharp::Failed);
            log::warn!(
                "attachments: an image card's full picture did not open; it keeps its preview"
            );
            return false;
        }
    };
    u.sharp.insert(thumb, Sharp::Decoded { target });
    let replaced = u.sharp_decoded.insert(thumb, (image, bytes));
    release_unshared(replaced.into_iter().map(|(i, _)| i).collect(), cx);
    true
}

/// The sharp picture of the card of `thumb` made but not yet shown: the card asks GPUI to decode it
/// (`Image::use_render_image`) and calls [`promote_sharp`] once that is done, so the preview shows until then.
pub fn sharp_waiting(thumb: ImageKey, cx: &mut App) -> Option<Arc<Image>> {
    ui(cx).sharp_decoded.get(&thumb).map(|(i, _)| i.clone())
}

/// The card of `thumb`'s sharp picture is decoded: it takes the preview's slot and decoded size, as the most recently
/// used preview. Answers whether the card changed.
pub fn promote_sharp(thumb: ImageKey, cx: &mut App) -> bool {
    let u = ui(cx);
    let Some(Sharp::Decoded { target }) = u.sharp.get(&thumb).copied() else {
        return false;
    };
    let Some((image, bytes)) = u.sharp_decoded.remove(&thumb) else {
        return false;
    };
    u.sharp.insert(thumb, Sharp::Ready { target });
    let old = u.images.insert(thumb, Slot::Ready(image));
    u.image_bytes.insert(thumb, bytes);
    if !u.thumb_lru.contains(&thumb) {
        u.thumb_lru.push_back(thumb);
    }
    u.touch_thumb(thumb);
    let mut gone = u.evict_thumbs();
    if let Some(Slot::Ready(old)) = old {
        gone.push(old);
    }
    release_unshared(gone, cx);
    true
}

/// Saves an attachment, `name` as its card shows it, where the person chooses (only after their action): the save dialog
/// asks for a path, then the file is opened and its plaintext written there (review L m7: nothing is decrypted while the
/// dialog asks, for as long as it is left open). Each save is its own: a second save of the card while the first is in
/// flight writes the path its own dialog chose, or shows its own failure.
///
/// Review HL I3: the save holds only a `Weak` client while the dialog asks, upgraded once a path is chosen, so the
/// release of the client (a Forget, a sign-out) is never held up by a dialog left open; a client gone by then opens
/// nothing.
pub fn save(client: &Rc<Client>, key: CardKey, name: &str, cx: &mut App) {
    let open = move |c: &Client| c.attachments().open(key.channel, key.seq, key.index, false);
    save_weak(Rc::downgrade(client), open, key, name, dirs_home(), cx);
}

/// [`save`] over any holder of the open (the client): only `holder` (a `Weak`) is kept while the dialog asks; `open`
/// runs on it once a path is chosen, and a holder gone by then opens nothing (the save ends with no status).
pub fn save_weak<T: 'static>(
    holder: std::rc::Weak<T>,
    open: impl FnOnce(&T) -> OpenAnswer + 'static,
    key: CardKey,
    name: &str,
    home: PathBuf,
    cx: &mut App,
) {
    let open = move || match holder.upgrade() {
        Some(h) => open(&h),
        // A closed answer: the save lands with no status.
        None => tokio::sync::oneshot::channel().1,
    };
    save_from(key, name, open, home, cx);
}

/// [`save`] with the open to start once a path is chosen (`open`) and the dialog starting at `home`; the tests drive it.
pub fn save_from(
    key: CardKey,
    name: &str,
    open: impl FnOnce() -> OpenAnswer + 'static,
    home: PathBuf,
    cx: &mut App,
) {
    let save = save_started(key, cx);
    cx.refresh_windows();
    let shown = safe_name(name, t("shell.attachment.unnamed"));
    let path_rx = cx.prompt_for_new_path(&home, Some(&shown));
    cx.spawn(async move |cx| {
        let path = match path_rx.await {
            Ok(Ok(Some(path))) => path,
            _ => {
                cx.update(|cx| {
                    if land_save(save, None, cx) {
                        cx.refresh_windows();
                    }
                });
                return;
            }
        };
        // Released while the dialog asked: nothing is opened, nothing written.
        if !cx.update(|cx| save_live(save, cx)) {
            return;
        }
        let opened = match open().await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => {
                cx.update(|cx| {
                    if land_save(save, Some(CardStatus::Failed(e.to_string())), cx) {
                        cx.refresh_windows();
                    }
                });
                return;
            }
            Err(_) => {
                cx.update(|cx| land_save(save, None, cx));
                return;
            }
        };
        // Released while the file opened: the plaintext (`Zeroizing`) is wiped as it drops, unwritten.
        let result = if cx.update(|cx| save_live(save, cx)) {
            dilla_client::features::attachments::Attachments::save(&path, &opened.bytes)
                .map_err(|_| "E_SAVE".to_owned())
        } else {
            Ok(())
        };
        drop(opened);
        cx.update(|cx| {
            let status = result.err().map(CardStatus::Failed);
            if land_save(save, status, cx) {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

pub(crate) fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// The media card's play: an audio file is opened and played inline (symphonia, rodio); a video plays inline
/// ([`video`]) when its container and codec decode here, and is otherwise written to the instance's directory and
/// opened in the system player.
pub fn play(client: &Client, key: CardKey, video: bool, mime: String, cx: &mut App) {
    if matches!(ui(cx).players.get(&key), Some(Player::Loading)) {
        return;
    }
    // The video goes to this client's own instance directory, which the quit wipes.
    let dir = client.prefs().path().parent().map(PathBuf::from);
    let rx = client
        .attachments()
        .open(key.channel, key.seq, key.index, false);
    play_from(key, video, mime, dir, rx, cx);
}

/// [`play`] with the open already started (`rx`) and the instance directory a video goes to (`dir`); the tests drive
/// it.
pub fn play_from(
    key: CardKey,
    video: bool,
    mime: String,
    dir: Option<PathBuf>,
    rx: OpenAnswer,
    cx: &mut App,
) {
    if let Some(d) = &dir {
        ui(cx).instance_dirs.insert(d.clone());
    }
    ui(cx).players.insert(key, Player::Loading);
    let owner = owns(MediaKey::Player(key), cx);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let opened = match rx.await {
            Ok(Ok(o)) => o,
            _ => {
                cx.update(|cx| {
                    if land_player(owner, key, |_| Some(Player::Error), cx) {
                        cx.refresh_windows();
                    }
                });
                return;
            }
        };
        // Released meanwhile: the plaintext (`Zeroizing`) is wiped as it drops; nothing is written or decoded.
        if !cx.update(|cx| still_waiting(owner, MediaKey::Player(key), cx)) {
            return;
        }
        // The file write or the decoder's probe runs off the UI thread; only the device's player starts on it.
        let prepared = cx
            .background_executor()
            .spawn(async move {
                let bytes = Arc::new(opened.bytes);
                if !video {
                    let decoder = media::open_audio(bytes.clone(), &mime);
                    return Ok(Prepared::Audio(decoder, bytes, mime));
                }
                match video::open(bytes.clone(), &mime) {
                    Ok(v) => Ok(Prepared::Video(Box::new(v))),
                    // Not decodable here: the system player, as before (the fallback for unsupported formats).
                    Err(MediaError::Unsupported(_)) => Err(dir.map(|d| {
                        media::write_for_system_player(&d, &mime, &bytes)
                    })),
                    Err(_) => Err(None),
                }
            })
            .await;
        let landed = cx.update(|cx| {
            // A released client's video, written while it was prepared, goes again unopened; its audio never starts (the
            // decoder drops with its `Zeroizing` buffer).
            let written = match &prepared {
                Err(Some(Ok(path))) => Some(path.clone()),
                _ => None,
            };
            let landed = land_player(
                owner,
                key,
                move |cx| match prepared {
                    Err(Some(Ok(path))) => {
                        cx.open_with_system(&path);
                        None
                    }
                    Err(_) => Some(Player::Error),
                    Ok(Prepared::Video(v)) => Some(Player::Video(Box::new(VideoState {
                        playback: VideoPlayback::start(*v),
                        motion: None,
                        menu: VideoMenu::default(),
                        save: None,
                    }))),
                    Ok(Prepared::Audio(decoder, bytes, mime)) => match decoder
                        .map(|d| Box::new(d) as Box<dyn MediaDecoder>)
                        .and_then(Playback::start)
                    {
                        Ok(p) => Some(Player::Ready(Box::new(p.with_source(bytes, &mime)))),
                        Err(_) => Some(Player::Error),
                    },
                },
                cx,
            );
            if landed {
                cx.refresh_windows();
            } else if let Some(path) = written {
                let _ = std::fs::remove_file(path);
            }
            landed
        });
        if !landed {
            return;
        }
        // Redraw the position while it plays; a video's pictures as they come due.
        let mut shown: Option<Arc<gpui::RenderImage>> = None;
        let mut redrawn = Instant::now();
        loop {
            let video = cx.update(|cx| matches!(ui(cx).players.get(&key), Some(Player::Video(_))));
            let every = if video { VIDEO_TICK } else { Duration::from_millis(250) };
            cx.background_executor().timer(every).await;
            let go = cx.update(|cx| {
                if let Some(Player::Video(v)) = ui(cx).players.get_mut(&key) {
                    let gone = v.playback.tick();
                    let changed = !gone.is_empty();
                    shown = Some(v.playback.frame().image.clone());
                    let live = !v.playback.is_paused() && !v.playback.ended();
                    // The pictures that left the screen leave the GPU atlas too.
                    for g in gone {
                        cx.drop_image(g, None);
                    }
                    if changed || (live && redrawn.elapsed() >= Duration::from_millis(250)) {
                        redrawn = Instant::now();
                        cx.refresh_windows();
                    }
                    return true;
                }
                if let Some(image) = shown.take() {
                    // The video was let go (released, or replaced): its last picture leaves the atlas.
                    cx.drop_image(image, None);
                }
                let playing = matches!(ui(cx).players.get(&key), Some(Player::Ready(p)) if !p.is_paused() && !p.ended());
                if playing {
                    cx.refresh_windows();
                }
                matches!(ui(cx).players.get(&key), Some(Player::Ready(_)))
            });
            if !go {
                return;
            }
        }
    })
    .detach();
}

/// How often a playing video checks for a picture due (a little over 60 a second).
const VIDEO_TICK: Duration = Duration::from_millis(15);

/// What a player's open prepared off the UI thread.
enum Prepared {
    /// The decoder, and the file and type it reads, kept on the player to play it again after its end.
    Audio(
        Result<media::AudioDecoder, MediaError>,
        Arc<Zeroizing<Vec<u8>>>,
        String,
    ),
    Video(Box<video::OpenedVideo>),
}

/// Play or pause a ready player; at its end, play starts it again from the beginning.
pub fn toggle(key: CardKey, cx: &mut App) {
    if let Some(Player::Video(v)) = ui(cx).players.get_mut(&key) {
        if v.playback.is_paused() || v.playback.ended() {
            v.playback.play();
        } else {
            v.playback.pause();
        }
    }
    let mut failed = false;
    if let Some(Player::Ready(p)) = ui(cx).players.get(&key) {
        if p.ended() || p.is_paused() {
            // A played-out source is gone from rodio's queue: a fresh one starts the file again.
            if p.ended() && p.replay().is_err() {
                failed = true;
            } else {
                p.play();
            }
        } else {
            p.pause();
        }
    }
    if failed {
        // The card's error state; the plaintext drops with the player.
        ui(cx).players.insert(key, Player::Error);
    }
    cx.refresh_windows();
}

/// Runs `f` on the card's inline video, if it has one, and redraws.
fn with_video(key: CardKey, cx: &mut App, f: impl FnOnce(&mut VideoState)) {
    if let Some(Player::Video(v)) = ui(cx).players.get_mut(&key) {
        f(v);
        cx.refresh_windows();
    }
}

/// The timeline was pressed or dragged at `fraction` of its width: the video moves there.
pub fn seek_video(key: CardKey, fraction: f32, cx: &mut App) {
    with_video(key, cx, |v| {
        if let Some(d) = v.playback.duration() {
            v.playback.seek(d.mul_f32(fraction.clamp(0.0, 1.0)));
        }
        v.motion = Some(Instant::now());
    });
}

/// The volume slider was set at `fraction`.
pub fn set_video_volume(key: CardKey, fraction: f32, cx: &mut App) {
    with_video(key, cx, |v| {
        v.playback.set_volume(fraction);
        v.motion = Some(Instant::now());
    });
}

pub fn toggle_video_mute(key: CardKey, cx: &mut App) {
    with_video(key, cx, |v| v.playback.toggle_mute());
}

/// The pointer moved over the picture: the controls show (and stay a moment).
pub fn video_motion(key: CardKey, cx: &mut App) {
    let Some(Player::Video(v)) = ui(cx).players.get_mut(&key) else {
        return;
    };
    let was = v.controls();
    v.motion = Some(Instant::now());
    if !was {
        cx.refresh_windows();
    }
}

/// The ⋮ button or the menu's own close: opens it at `at` on its main page, or closes it (unless a pick only turned
/// its page).
pub fn open_video_menu(key: CardKey, open: bool, at: gpui::Point<gpui::Pixels>, cx: &mut App) {
    with_video(key, cx, |v| {
        if !open && v.menu.turning {
            v.menu.turning = false;
            return;
        }
        v.menu = VideoMenu {
            open,
            at,
            ..VideoMenu::default()
        };
        v.motion = Some(Instant::now());
    });
}

/// An item of the ⋮ menu: Download saves as the card's save does; Playback speed turns to the speed page and a speed
/// sets it; Picture in picture moves the video to its own window.
pub fn pick_video_menu(key: CardKey, id: &str, cx: &mut App) {
    let mut save = None;
    let mut pip = false;
    with_video(key, cx, |v| match id {
        "download" => save = v.save.clone(),
        "speed" | "speed-back" => {
            v.menu.speed_page = id == "speed";
            v.menu.turning = true;
        }
        "pip" => pip = true,
        _ => {
            if let Some(r) = dilla_desktop_ui::components::attachments::video::picked_speed(id) {
                v.playback.set_speed(r);
            }
        }
    });
    if let Some(f) = save {
        f(cx);
    }
    if pip {
        open_pip(key, cx);
    }
}

/// The picture-in-picture window's size: Chromium's default, a 16:9 third of a 1280px screen's width.
const PIP_W: f32 = 400.0;
const PIP_H: f32 = 225.0;
const PIP_MARGIN: f32 = 16.0;
/// The smallest the picture-in-picture window may be made: 16:9 at 160px wide.
const PIP_MIN_W: f32 = 160.0;
const PIP_MIN_H: f32 = 90.0;
/// The screen assumed when the platform names no display (a headless run).
const FALLBACK_SCREEN_W: f32 = 1280.0;
const FALLBACK_SCREEN_H: f32 = 800.0;

/// Moves the video into a small window above the others (Chromium's picture in picture): an X11 pop-up kept on top, a
/// macOS floating panel or a Windows topmost window (`WindowKind::PopUp`); a Wayland compositor decides the stacking
/// itself, as for Chromium. Another video already there goes back to its card first.
pub fn open_pip(key: CardKey, cx: &mut App) {
    close_pip(cx);
    let display = cx.primary_display();
    let area = display
        .as_ref()
        .map(|d| d.visible_bounds())
        .unwrap_or_else(|| {
            gpui::Bounds::new(
                gpui::Point::default(),
                gpui::size(gpui::px(FALLBACK_SCREEN_W), gpui::px(FALLBACK_SCREEN_H)),
            )
        });
    let size = gpui::size(gpui::px(PIP_W), gpui::px(PIP_H));
    let origin = gpui::point(
        area.origin.x + area.size.width - size.width - gpui::px(PIP_MARGIN),
        area.origin.y + area.size.height - size.height - gpui::px(PIP_MARGIN),
    );
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
            origin, size,
        ))),
        titlebar: None,
        app_id: Some(crate::window_app_id().to_owned()),
        focus: false,
        show: true,
        kind: gpui::WindowKind::PopUp,
        is_movable: true,
        is_resizable: true,
        display_id: display.map(|d| d.id()),
        window_min_size: Some(gpui::size(gpui::px(PIP_MIN_W), gpui::px(PIP_MIN_H))),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        window.on_window_should_close(cx, move |_, cx| {
            // Closed by the system (or its own close): the video goes back to its card.
            if ui(cx).pip.as_ref().is_some_and(|p| p.key == key) {
                ui(cx).pip = None;
                cx.refresh_windows();
            }
            true
        });
        gpui::AppContext::new(cx, |cx| {
            // The voice overlay hides while the video's window has the focus too.
            crate::screens::overlay::controller::follow_activation(window, cx);
            super::PipView { key }
        })
    });
    if let Ok(handle) = opened {
        ui(cx).pip = Some(Pip {
            key,
            window: handle.into(),
        });
    }
    with_video(key, cx, |v| v.menu = VideoMenu::default());
}

/// Back to the card (the window's back button, its close, or another video taking the window).
pub fn close_pip(cx: &mut App) {
    let Some(p) = ui(cx).pip.take() else {
        return;
    };
    let _ = p.window.update(cx, |_, window, _| window.remove_window());
    cx.refresh_windows();
}

/// The full screen button: the video fills `window` (made full screen, as Chromium's does), or goes back to its card.
pub fn toggle_video_fullscreen(key: CardKey, window: &mut Window, cx: &mut App) {
    if ui(cx).fullscreen.as_ref().is_some_and(|f| f.key == key) {
        exit_video_fullscreen(window, cx);
        return;
    }
    if !matches!(ui(cx).players.get(&key), Some(Player::Video(_))) {
        return;
    }
    let made = crate::fullscreen::enter(window);
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    ui(cx).fullscreen = Some(Fullscreen {
        key,
        owner: window_id(window),
        focus,
        made_window_fullscreen: made,
    });
    crate::screens::effects::wake(window_id(window), cx);
    cx.refresh_windows();
}

/// Escape, or the button again: the video goes back to its card, and the window out of full screen if it went in for
/// the video.
pub fn exit_video_fullscreen(_window: &mut Window, cx: &mut App) {
    end_video_fullscreen(cx);
}

/// The full-screen video goes back to its card however it ends (Escape, its button, its player released with its
/// client): the window leaves full screen if it went in for the video.
pub fn end_video_fullscreen(cx: &mut App) {
    let Some(f) = ui(cx).fullscreen.take() else {
        return;
    };
    crate::fullscreen::leave(f.owner, f.made_window_fullscreen, cx);
    crate::screens::effects::wake(f.owner, cx);
    cx.refresh_windows();
}

/// Opens the lightbox on image `index` of a message's images, focus on close.
pub fn open_lightbox(
    client: Option<Rc<Client>>,
    channel: ChannelId,
    seq: u64,
    images: Vec<(u32, String, u64)>,
    index: u32,
    window: &mut Window,
    cx: &mut App,
) {
    let owner = window_id(window);
    // This one replaces another window's lightbox: the snow there comes back.
    let replaced = ui(cx)
        .lightbox
        .as_ref()
        .map(|l| l.owner)
        .filter(|w| *w != owner);
    let at = images.iter().position(|(i, _, _)| *i == index).unwrap_or(0);
    let (close_focus, more_focus) = (cx.focus_handle(), cx.focus_handle());
    let back = window.focused(cx);
    window.focus(&close_focus, cx);
    ui(cx).lightbox = Some(LightboxState {
        channel,
        seq,
        images,
        at,
        close_focus,
        more_focus,
        back,
        gone: false,
        client,
        owner,
    });
    if let Some(was) = replaced {
        crate::screens::effects::wake(was, cx);
    }
    crate::screens::effects::wake(owner, cx);
    cx.refresh_windows();
}

/// Moves the lightbox by `delta` images, when there is one there.
pub fn step_lightbox(delta: isize, cx: &mut App) {
    if let Some(l) = ui(cx).lightbox.as_mut() {
        let to = l.at as isize + delta;
        if to >= 0 && (to as usize) < l.images.len() {
            l.at = to as usize;
            l.gone = false;
        }
    }
    cx.refresh_windows();
}

/// The lightbox draws `keys[at]` (polish 3 Task 5): it holds that picture (as [`Holder::Lightbox`]) and records it as
/// [`AttachmentsUi::lightbox_current`], and lets go of every lightbox hold outside `keys[at-1..=at+1]`. It opens the
/// picture shown first, then its neighbours, so a step lands on a picture already there; a neighbour opens only while
/// the pictures held for display come to less than [`DISPLAY_BYTES_HELD`] (ruling R4: its size is unknown until it
/// lands, and [`fit_display_budget`] lets go of it first if it does not fit). A drawn fixture (no client) only holds the
/// picture shown: its whole pictures are in `images` already, nothing opens them again, and they go at close.
pub fn lightbox_showing(keys: &[ImageKey], at: usize, cx: &mut App) {
    let Some(&current) = keys.get(at) else {
        return;
    };
    match ui(cx).lightbox.as_ref().and_then(|l| l.client.clone()) {
        Some(client) => lightbox_showing_with(keys, at, |k, cx| ensure_image(&client, k, cx), cx),
        None => {
            ui(cx).lightbox_current = Some(current);
            hold_whole(current, Holder::Lightbox, cx);
        }
    }
}

/// [`lightbox_showing`] with its client's open (`open`, called only for a picture not in `images`); the tests record
/// the opens.
fn lightbox_showing_with(
    keys: &[ImageKey],
    at: usize,
    mut open: impl FnMut(ImageKey, &mut App),
    cx: &mut App,
) {
    let Some(&current) = keys.get(at) else {
        return;
    };
    let neighbours: Vec<ImageKey> = [at.checked_sub(1), at.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|i| keys.get(i).copied())
        .collect();
    let u = ui(cx);
    u.lightbox_current = Some(current);
    u.lightbox_unfit.retain(|k, _| neighbours.contains(k));
    let far: Vec<ImageKey> = u
        .holders
        .iter()
        .filter(|(k, h)| h.lightbox && **k != current && !neighbours.contains(k))
        .map(|(k, _)| *k)
        .collect();
    for key in far {
        let_go_whole(key, Holder::Lightbox, cx);
    }
    hold_whole(current, Holder::Lightbox, cx);
    if !ui(cx).images.contains_key(&current) {
        open(current, cx);
    }
    for key in neighbours {
        let u = ui(cx);
        if u.holders.get(&key).is_some_and(|h| h.lightbox) {
            continue;
        }
        // One the budget let go of opens again once its size fits beside what is held; a decode a card shares costs
        // nothing more, and one whose size was unknown waits, like a fresh neighbour, for room under the budget.
        if let Some(&size) = u.lightbox_unfit.get(&key) {
            let cost = if u.holders.contains_key(&key) {
                0
            } else {
                size
            };
            let held = u.display_bytes_held();
            let fits = if size == 0 {
                held < DISPLAY_BYTES_HELD
            } else {
                held + cost <= DISPLAY_BYTES_HELD
            };
            if !fits {
                continue;
            }
            u.lightbox_unfit.remove(&key);
        }
        // One a card already decodes is held at no cost: the two share it.
        if u.images.contains_key(&key) {
            hold_whole(key, Holder::Lightbox, cx);
            continue;
        }
        if u.display_bytes_held() >= DISPLAY_BYTES_HELD {
            continue;
        }
        hold_whole(key, Holder::Lightbox, cx);
        open(key, cx);
    }
}

/// [`close_lightbox`], and the focus goes back to where the picture was opened.
pub fn leave_lightbox(window: &mut Window, cx: &mut App) {
    let here = window_id(window);
    let shown = ui(cx).lightbox.as_ref().filter(|l| l.owner == here);
    let back = shown.and_then(|l| l.back.clone());
    close_lightbox(cx);
    if let Some(back) = back {
        window.focus(&back, cx);
    }
}

/// Whether the menu of the picture in the large view is open.
pub(super) fn lightbox_menu_open(window: &Window, cx: &App) -> bool {
    let messages = crate::screens::messages::ui::handle(window, cx);
    messages.is_some_and(|m| (m.read(cx).file_menu.as_ref()).is_some_and(|m| m.large))
}

/// That menu goes, when the picture has none any more or the view closes: the keys are the view's again.
pub(super) fn end_lightbox_menu(window: &Window, cx: &mut App) {
    if !lightbox_menu_open(window, cx) {
        return;
    }
    if let Some(messages) = crate::screens::messages::ui::handle(window, cx) {
        messages.update(cx, |u, _| u.file_menu = None);
    }
}

/// The window `owner` turns to another page: a picture that is large there closes, whatever that page draws.
pub fn page_left(owner: WindowId, cx: &mut App) {
    if ui(cx).lightbox.as_ref().is_none_or(|l| l.owner != owner) {
        return;
    }
    let of = |w: &gpui::AnyWindowHandle| w.window_id() == owner;
    if let Some(window) = cx.windows().into_iter().find(of) {
        // The page is turned while its window is being updated.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| lightbox_left_behind(window, cx));
        });
    }
}

/// Another conversation is open than that of the picture: the large view closes, and the log takes the focus it had.
pub(super) fn lightbox_left_behind(window: &mut Window, cx: &mut App) {
    let l = ui(cx).lightbox.as_ref();
    let had = l.is_some_and(|l| {
        [&l.close_focus, &l.more_focus]
            .iter()
            .any(|h| h.is_focused(window))
    });
    let in_menu = lightbox_menu_open(window, cx);
    end_lightbox_menu(window, cx);
    close_lightbox(cx);
    if had || in_menu {
        let messages = crate::screens::messages::ui::handle(window, cx);
        window.defer(cx, move |window, cx| {
            if let Some(log) = messages.and_then(|m| m.read(cx).log_focus.clone()) {
                window.focus(&log, cx);
            }
        });
    }
}

/// The focus of the large view's menu button.
pub fn lightbox_more(cx: &mut App) -> Option<FocusHandle> {
    ui(cx).lightbox.as_ref().map(|l| l.more_focus.clone())
}

/// The picture that the lightbox shows is gone from `item`: Close, the one thing left in it, takes the focus, and closing
/// goes to the message's row.
pub fn lightbox_gone(item: &TimelineItem, window: &mut Window, cx: &mut App) {
    let messages = crate::screens::messages::ui::handle(window, cx);
    let row = messages.and_then(|m| m.read(cx).row_focus.get(&item.key).cloned());
    let Some(l) = ui(cx).lightbox.as_mut().filter(|l| !l.gone) else {
        return;
    };
    l.gone = true;
    l.back = row;
    let close = l.close_focus.clone();
    window.defer(cx, move |window, cx| window.focus(&close, cx));
}

/// The file of the card `key` was removed: what plays it stops, wherever it does, and its pictures go.
pub fn forget_file(key: CardKey, cx: &mut App) {
    if !cx.has_global::<AttachmentsUi>() {
        return;
    }
    let whole = whole_of(key);
    let thumb = ImageKey {
        thumb: true,
        ..whole
    };
    let u = ui(cx);
    let known = u.players.contains_key(&key)
        || u.cards.contains_key(&key)
        || u.media_owners.contains_key(&MediaKey::Player(key))
        || [whole, thumb]
            .iter()
            .any(|k| u.images.contains_key(k) || u.media_owners.contains_key(&MediaKey::Image(*k)));
    if !known {
        return;
    }
    if u.pip.as_ref().is_some_and(|p| p.key == key) {
        close_pip(cx);
    }
    if ui(cx).fullscreen.as_ref().is_some_and(|f| f.key == key) {
        end_video_fullscreen(cx);
    }
    let u = ui(cx);
    u.players.remove(&key);
    u.media_owners.remove(&MediaKey::Player(key));
    u.cards.remove(&key);
    u.gif_plays.remove(&key);
    u.gif_visible_in.remove(&key);
    u.gif_cards.remove(&whole);
    u.holders.remove(&whole);
    u.lightbox_current = u.lightbox_current.filter(|k| *k != whole);
    u.lightbox_unfit.remove(&whole);
    u.sharp_queue.retain(|o| o.thumb != thumb);
    u.thumb_lru.retain(|k| *k != thumb);
    let mut pictures = u.drop_slot(whole);
    pictures.extend(u.drop_slot(thumb));
    release_unshared(pictures, cx);
    cx.refresh_windows();
}

/// Stops what plays a file that is gone from its message, as far as the app's conversations say.
pub(super) fn stop_removed(ctx: &crate::slots::SlotCx, cx: &mut App) {
    if !cx.has_global::<AttachmentsUi>() {
        return;
    }
    let owner = ctx.client.as_deref().map_or(0, owner_of);
    let gone = |k: &CardKey| {
        let item = shown_message(&ctx.state, k.channel, |i| i.seq == Some(k.seq));
        super::file_menu::picture_now(item, k.index) != super::Picture::Here
    };
    let playing = ui(cx).players.keys().filter(|k| k.client == owner);
    let gone: Vec<CardKey> = playing.filter(|k| gone(k)).copied().collect();
    for key in gone {
        forget_file(key, cx);
    }
}

/// Closes the lightbox; the whole pictures it opened are let go (a GIF its card still plays stays for the card).
pub fn close_lightbox(cx: &mut App) {
    let owner = ui(cx).lightbox.as_ref().map(|l| l.owner);
    ui(cx).lightbox = None;
    if let Some(owner) = owner {
        // The snow was blanked under the viewer: it is drawn again at once, with what had settled.
        crate::screens::effects::wake(owner, cx);
    }
    let_go_lightbox(cx);
    cx.refresh_windows();
}

/// The lightbox went (closed, its window closed): it lets go of every whole picture it held, and a drawn fixture's
/// unheld whole pictures go too.
fn let_go_lightbox(cx: &mut App) {
    let u = ui(cx);
    u.lightbox_current = None;
    u.lightbox_unfit.clear();
    let held: Vec<ImageKey> = u
        .holders
        .iter()
        .filter(|(_, h)| h.lightbox)
        .map(|(k, _)| *k)
        .collect();
    for key in held {
        let_go_whole(key, Holder::Lightbox, cx);
    }
    sweep_unheld(cx);
}

/// Asks once per server whether its GIFs are on (`gifStatus`): the composer's GIF button shows only then.
pub fn gif_on(client: &Client, community: CommunityId, cx: &mut App) -> bool {
    if let Some(known) = ui(cx).gif_on.get(&community) {
        return known.unwrap_or(false);
    }
    ui(cx).gif_on.insert(community, None);
    let rx = client.gifs().status(community);
    cx.spawn(async move |cx| {
        let on = matches!(rx.await, Ok(Ok(s)) if s.on);
        cx.update(|cx| {
            ui(cx).gif_on.insert(community, Some(on));
            cx.refresh_windows();
        });
    })
    .detach();
    false
}

/// Opens or closes the GIF picker of `channel` in `community`, searching trending at once.
pub fn toggle_gifs(
    client: Rc<Client>,
    owner: WindowId,
    channel: ChannelId,
    community: CommunityId,
    cx: &mut App,
) {
    if close_gifs(cx) {
        cx.refresh_windows();
        return;
    }
    open_gifs(client, owner, channel, community, String::new(), cx);
}

/// Closes the GIF picker, if one is open, and lets go of its decoded previews ([`release_pictures`]). Answers whether
/// one was open.
pub fn close_gifs(cx: &mut App) -> bool {
    let Some(g) = ui(cx).gif.take() else {
        return false;
    };
    release_pictures(g.previews.into_values().collect(), cx);
    true
}

/// Lets go of decoded pictures (the GIF picker's previews): every frame leaves the GPU atlas of every window, and the
/// decode leaves GPUI's asset cache, where it would otherwise stay for the app's life (a page of GIF previews decodes to
/// tens of MB). Deferred, so no window is being updated when the frames are dropped.
pub fn release_pictures(images: Vec<Arc<Image>>, cx: &mut App) {
    if images.is_empty() {
        return;
    }
    #[cfg(any(test, feature = "test-hooks"))]
    RELEASED.with(|n| n.set(n.get() + images.len()));
    cx.defer(move |cx| {
        // The decode is app-wide; any window answers it, and `drop_image` clears it from all of them.
        if let Some(window) = cx.windows().into_iter().next() {
            let _ = window.update(cx, |_, window, cx| {
                // A preview never decoded starts no lasting work: its load goes with `remove_asset` below.
                for image in &images {
                    if let Some(r) = image.clone().get_render_image(window, cx) {
                        cx.drop_image(r, Some(window));
                    }
                }
            });
        }
        for image in images {
            image.remove_asset(cx);
        }
    });
}

/// Opens the GIF picker of `channel` in `community` with `query` in its search field and searches it (`/giphy`,
/// CommandHost.tsx `openGif(query)`). Unlike [`toggle_gifs`] it never closes: one that is open is replaced, so the
/// command always shows its search.
pub fn open_gifs(
    client: Rc<Client>,
    owner: WindowId,
    channel: ChannelId,
    community: CommunityId,
    query: String,
    cx: &mut App,
) {
    // A picker open before (`/giphy` again) lets go of its previews.
    close_gifs(cx);
    ui(cx).gif = Some(GifState {
        channel: Some(channel),
        community: Some(community),
        client: Some(client),
        owner: Some(owner),
        ..GifState::default()
    });
    // The field is made as the picker first draws, with this query in it (`gif_overlay`).
    search_gifs(query, false, cx);
}

/// The DM GIF notice (DmGifPrivacy.test.tsx): it names the server a 1:1 DM's GIFs would go through; nothing is
/// searched until the person chooses "Use GIFs".
#[derive(Clone)]
pub struct DmNotice {
    pub channel: ChannelId,
    pub community: CommunityId,
    pub server: String,
    /// The client that asked, and the window the notice is drawn in.
    pub client: Rc<Client>,
    pub owner: WindowId,
}

/// One window's DM GIF notice, while it asks (final review I5: per window, never another window's).
#[derive(Default)]
struct Notice(Option<DmNotice>);

/// `window`'s DM GIF notice, while it asks.
pub fn dm_notice(window: WindowId, cx: &App) -> Option<DmNotice> {
    crate::per_window::get::<Notice>(window, cx).and_then(|n| n.0.clone())
}

/// Shows `notice` in its window (`notice.owner`), unless its client was released meanwhile or its window closed (its
/// read answered late): `per_window::set` keeps nothing for a closed window (re-review N2: `get_mut` would park the
/// client in the closed window's spare slot, where no release finds it).
pub fn show_dm_notice(notice: DmNotice, cx: &mut App) {
    if ui(cx).released.contains(&owner_of(&notice.client)) {
        return;
    }
    let owner = notice.owner;
    crate::per_window::set(owner, Some(Notice(Some(notice))), cx);
}

/// The GIF button of a 1:1 DM with `peer` (use-gif-community.ts `findCommunity`, only on the press): the shared
/// servers are asked with `gifStatus` only; none with GIFs on says so; a server this device consented to for DMs
/// opens the picker; any other opens the notice naming it.
pub fn open_dm_gifs(
    client: Rc<Client>,
    owner: WindowId,
    channel: ChannelId,
    peer: dilla_client::state::UserId,
    cx: &mut App,
) {
    // A second press closes this window's picker or notice (never another window's).
    let picker_here = ui(cx).gif.as_ref().is_some_and(|g| g.owner == Some(owner));
    if picker_here {
        close_gifs(cx);
    }
    let notice_here = crate::per_window::get_mut::<Notice>(owner, cx)
        .0
        .take()
        .is_some();
    if picker_here || notice_here {
        cx.refresh_windows();
        return;
    }
    let rx = client.gifs().find_dm_community(peer);
    cx.spawn(async move |cx| {
        let found = rx.await.ok().and_then(Result::ok).flatten();
        cx.update(|cx| {
            // The client was released while the instance answered: nothing opens for it.
            if ui(cx).released.contains(&owner_of(&client)) {
                return;
            }
            match found {
                None => dilla_desktop_ui::components::toast::show_error_toast_in(
                    Some(owner),
                    t("gif.unavailable"),
                    cx,
                ),
                Some(community) if client.gifs().dm_consent_for(community) => {
                    toggle_gifs(client.clone(), owner, channel, community, cx);
                }
                Some(community) => {
                    let server = client
                        .state()
                        .borrow()
                        .communities
                        .iter()
                        .find(|c| c.id == community)
                        .map(|c| c.name.clone())
                        .unwrap_or_default();
                    show_dm_notice(
                        DmNotice {
                            channel,
                            community,
                            server,
                            client: client.clone(),
                            owner,
                        },
                        cx,
                    );
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The notice's "Use GIFs" in `window`: consent for the named server is saved first; only then does the picker open.
pub fn accept_dm_notice(window: WindowId, cx: &mut App) {
    let Some(n) = crate::per_window::get_mut::<Notice>(window, cx).0.take() else {
        return;
    };
    if n.client
        .gifs()
        .set_dm_consent(Some(&n.community.hex()))
        .is_err()
    {
        dilla_desktop_ui::components::toast::show_error_toast_in(
            Some(n.owner),
            t("workspace.preference.error"),
            cx,
        );
        cx.refresh_windows();
        return;
    }
    toggle_gifs(n.client, n.owner, n.channel, n.community, cx);
}

/// The notice's "Not now" in `window`: nothing is saved or searched.
pub fn dismiss_dm_notice(window: WindowId, cx: &mut App) {
    crate::per_window::set::<Notice>(window, None, cx);
    cx.refresh_windows();
}

/// Searches (or, with `more`, reads the next page of) the picker's query.
pub fn search_gifs(query: String, more: bool, cx: &mut App) {
    let Some(g) = ui(cx).gif.as_mut() else { return };
    let (Some(community), Some(client)) = (g.community, g.client.clone()) else {
        return;
    };
    let offset = if more { g.next.unwrap_or(0) } else { 0 };
    let mut dropped = Vec::new();
    if !more {
        g.items.clear();
        g.active = None;
        // A new search's results replace the old: their previews are let go.
        dropped.extend(g.previews.drain().map(|(_, p)| p));
    }
    g.query = query.clone();
    g.loading = true;
    g.error = false;
    g.turn += 1;
    let turn = g.turn;
    release_pictures(dropped, cx);
    cx.refresh_windows();
    let rx = client.gifs().search(community, query, offset);
    cx.spawn(async move |cx| {
        let page = rx.await;
        let ids = cx.update(|cx| {
            let g = ui(cx).gif.as_mut().filter(|g| g.turn == turn)?;
            g.loading = false;
            match page {
                Ok(Ok(p)) => {
                    let ids: Vec<String> = p.items.iter().map(|i| i.id.clone()).collect();
                    g.items.extend(p.items);
                    g.next = p.next;
                    cx.refresh_windows();
                    Some(ids)
                }
                _ => {
                    g.error = true;
                    cx.refresh_windows();
                    None
                }
            }
        });
        for id in ids.unwrap_or_default() {
            let rx = client
                .gifs()
                .media(community, id.clone(), GifVariant::Preview);
            if let Ok(Ok(bytes)) = rx.await {
                cx.update(|cx| {
                    if let (Some(g), Some(p)) = (ui(cx).gif.as_mut(), picture(&bytes)) {
                        g.previews.insert(id, p);
                        cx.refresh_windows();
                    }
                });
            }
        }
    })
    .detach();
}

/// Picks a GIF (a click or Enter on a result): its full file is fetched through the instance and sent at once, alone,
/// as its own message (Jonas, 2026-11-26: "Click sends at once"; the old app put it in the tray and waited for Enter).
/// The picker closes, the focus goes back to the message box and "gif sent." is read out; the draft and the tray's
/// files stay as they are ([`send_gif`]). A second pick while one is fetched is ignored.
pub fn pick_gif(index: usize, cx: &mut App) {
    pick_gif_with(
        index,
        |client, community, id| client.gifs().media(community, id, GifVariant::Full),
        cx,
    );
}

/// What a GIF's fetch answers: its bytes, or why not.
pub type GifFetch = tokio::sync::oneshot::Receiver<Result<Vec<u8>, dilla_client::ClientError>>;

/// [`pick_gif`] with its fetch given (tests fetch no GIF from Giphy).
pub fn pick_gif_with(
    index: usize,
    fetch: impl FnOnce(&Client, CommunityId, String) -> GifFetch,
    cx: &mut App,
) {
    let Some(g) = ui(cx).gif.as_mut() else { return };
    if g.picking.is_some() {
        return;
    }
    // The pick goes to the picker's own client and channel, whatever window drew last.
    let Some(client) = g.client.clone() else {
        return;
    };
    let (channel, shown_in) = (g.channel, g.owner);
    let (Some(item), Some(community)) = (g.items.get(index).cloned(), g.community) else {
        return;
    };
    g.picking = Some(item.id.clone());
    cx.refresh_windows();
    let rx = fetch(&client, community, item.id.clone());
    // Held weakly while the fetch runs: a released client is not kept alive by it.
    let client = Rc::downgrade(&client);
    cx.spawn(async move |cx| {
        let got = rx.await;
        cx.update(|cx| {
            let Some(client) = client
                .upgrade()
                .filter(|c| !ui(cx).released.contains(&owner_of(c)))
            else {
                return;
            };
            match got {
                Ok(Ok(bytes)) => {
                    let title = if item.title.is_empty() {
                        t("gif.untitled").to_owned()
                    } else {
                        item.title.clone()
                    };
                    let name = format!("{}.gif", safe_name(&title, "gif"));
                    let back = ui(cx).gif.as_mut().and_then(|g| g.return_focus.take());
                    close_gifs(cx);
                    if let (Some(back), Some(owner)) = (back, shown_in) {
                        in_window(owner, cx, move |window, cx| window.focus(&back, cx));
                    }
                    let to = Target {
                        client: Some(client),
                        channel,
                        window: shown_in,
                    };
                    send_gif(to, name, bytes, cx);
                }
                _ => {
                    if let Some(g) = ui(cx).gif.as_mut() {
                        g.picking = None;
                    }
                    dilla_desktop_ui::components::toast::show_error_toast_in(
                        shown_in,
                        t("gif.pickFailed"),
                        cx,
                    );
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Runs `f` in the window `owner`, if it is still open (deferred: never inside another update of it).
fn in_window(owner: WindowId, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(handle) = cx.windows().into_iter().find(|w| w.window_id() == owner) {
            let _ = handle.update(cx, |_, window, cx| f(window, cx));
        }
    });
}

/// Sends the GIF `name` (`bytes`) to `to`'s channel at once, as its own message with no text
/// (`Attachments::send_alone`): it is sealed and uploaded in a tray of its own, so the composer's tray never holds it,
/// and the person's own send meanwhile neither waits for it ("not ready") nor carries it. Until it is sent or failed the
/// composer says "Sending GIF…" ([`gif_sending`]), read out politely once; typing and sending go on. Sent, "gif sent."
/// is read out. Not sent, it goes into the composer's tray ([`attach`], with that tray's own refusals), so nothing is
/// lost: Enter sends it with the rest, and the toast says it is there; a tray that refuses it (full) shows its own
/// refusal instead, never "it's in your attachments". A client released meanwhile gets nothing, and its GIF
/// is not posted (the release cancels it).
pub fn send_gif(to: Target, name: String, bytes: Vec<u8>, cx: &mut App) {
    let (Some(client), Some(channel)) = (to.client.as_ref(), to.channel) else {
        return;
    };
    let shown_in = to.window;
    let kept = bytes.clone();
    let cancel = SendCancel::default();
    ui(cx).gif_sends.push(GifSend {
        owner: owner_of(client),
        channel,
        cancel: cancel.clone(),
    });
    if let Some(owner) = shown_in {
        in_window(owner, cx, |window, cx| {
            dilla_desktop_ui::a11y::announce(t("gif.sending"), window, cx)
        });
    }
    let rx = client.attachments().send_alone(
        channel,
        NewFile::from_bytes(&name, "image/gif", bytes),
        cancel.clone(),
    );
    // Held weakly while the upload runs: a released client is not kept alive by it.
    let client = Rc::downgrade(client);
    drop(to);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let sent = rx.await;
        cx.update(|cx| {
            ui(cx).gif_sends.retain(|g| !g.cancel.same(&cancel));
            cx.refresh_windows();
            let Some(client) = client
                .upgrade()
                .filter(|c| !ui(cx).released.contains(&owner_of(c)))
            else {
                return;
            };
            match sent {
                Ok(Ok(_)) => {
                    if let Some(owner) = shown_in {
                        in_window(owner, cx, |window, cx| {
                            dilla_desktop_ui::a11y::announce(t("gif.sent"), window, cx)
                        });
                    }
                }
                _ => {
                    let landed = attach(
                        Target {
                            client: Some(client),
                            channel: Some(channel),
                            window: shown_in,
                        },
                        vec![NewFile::from_bytes(&name, "image/gif", kept)],
                        vec![Some(TrayPreview::Gif)],
                        cx,
                    );
                    // "it's in your attachments" only when it is: a refusal keeps the tray's own toast.
                    if landed {
                        dilla_desktop_ui::components::toast::show_error_toast_in(
                            shown_in,
                            t("gif.notSent"),
                            cx,
                        );
                    }
                }
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Re-review N3: a release drops the decrypted images and the cards the released client opened, by owner: a DM's
    /// image (in no channel list) goes too, and another client's stay. A card's state is dropped by its own key, which
    /// names its client (review L m8: no owner entry for cards).
    #[gpui::test]
    fn a_release_drops_the_media_the_client_opened(cx: &mut gpui::TestAppContext) {
        let (mine, theirs) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let key = |client, channel| ImageKey {
            client,
            channel,
            seq: 1,
            index: 0,
            thumb: true,
        };
        let card = |client, channel| CardKey {
            client,
            channel,
            seq: 1,
            index: 0,
        };
        cx.update(|cx| {
            let u = ui(cx);
            // `mine` is a DM of client 1: no channel list names it.
            u.images.insert(key(1, mine), Slot::Failed);
            u.images.insert(key(2, theirs), Slot::Failed);
            u.media_owners.insert(MediaKey::Image(key(1, mine)), 10);
            u.media_owners.insert(MediaKey::Image(key(2, theirs)), 11);
            u.cards.insert(card(1, mine), CardStatus::Loading);
            u.cards.insert(card(2, theirs), CardStatus::Loading);
            let (w1, w2) = (WindowId::from(1), WindowId::from(2));
            for told in [(w1, 1, mine), (w1, 2, theirs), (w2, 2, theirs)] {
                u.not_cleaned.insert(told, HashSet::new());
            }
            forget_owner(1, cx);
            assert_eq!(ui(cx).not_cleaned.len(), 2, "a signed-out client's");
            window_closed(w1, cx);
            let left: Vec<_> = ui(cx).not_cleaned.keys().copied().collect();
            assert_eq!(left, [(w2, 2, theirs)], "a closed window's");
            let u = ui(cx);
            assert!(
                !u.images.contains_key(&key(1, mine)) && u.images.contains_key(&key(2, theirs))
            );
            assert_eq!(u.cards.len(), 1);
        });
    }

    fn thumb(seq: u64, thumb: bool) -> ImageKey {
        ImageKey {
            client: 5,
            channel: ChannelId([4; 16]),
            seq,
            index: 0,
            thumb,
        }
    }

    /// An open of `key` landing, as `ensure_image_from` does it.
    fn land(key: ImageKey, cx: &mut App) {
        let open = owns(MediaKey::Image(key), cx);
        ui(cx).images.insert(key, Slot::Loading);
        assert!(land_image(open, key, Slot::Failed, 0, cx));
    }

    const MB: u64 = 1024 * 1024;

    /// A picture of its own for `key` (its own bytes, so its own GPUI asset): never decoded here.
    fn own_picture(key: ImageKey) -> Arc<Image> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&key.seq.to_le_bytes());
        bytes.push(key.thumb as u8);
        Arc::new(Image::from_bytes(ImageFormat::Gif, bytes))
    }

    /// An open of `key` landing ready, `bytes` decoded, as `ensure_image_from` does it.
    fn land_ready(key: ImageKey, bytes: u64, cx: &mut App) {
        let open = owns(MediaKey::Image(key), cx);
        ui(cx).images.insert(key, Slot::Loading);
        assert!(land_image(
            open,
            key,
            Slot::Ready(own_picture(key)),
            bytes,
            cx
        ));
    }

    fn card_of(key: ImageKey) -> CardKey {
        CardKey {
            client: key.client,
            channel: key.channel,
            seq: key.seq,
            index: key.index,
        }
    }

    fn ready(key: ImageKey, cx: &mut App) -> bool {
        matches!(ui(cx).images.get(&key), Some(Slot::Ready(_)))
    }

    const WINDOW: u64 = 1;

    /// Task 4: a playing GIF that scrolls off lets go of its decoded frames (the slot, its bytes, its owner entry and
    /// GPUI's decode); its play record stays, so the five minutes keep counting.
    #[gpui::test]
    fn a_gif_scrolled_off_lets_go_of_its_frames(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let k = thumb(1, false);
            let t0 = Instant::now();
            // Frame 1: the card plays, at least half visible.
            gif_seen(k, w, cx);
            land_ready(k, 4 * MB, cx);
            set_gif_visible(card_of(k), w, true, cx);
            gif_played(card_of(k), t0, cx);
            gifs_frame_done(w, cx);
            assert!(ready(k, cx), "a visible GIF keeps its frames");
            let before = released_count();
            // Frame 2: it is not seen.
            gifs_frame_done(w, cx);
            let u = ui(cx);
            assert!(!u.images.contains_key(&k), "its frames go");
            assert!(!u.image_bytes.contains_key(&k));
            assert!(!u.media_owners.contains_key(&MediaKey::Image(k)));
            assert!(!u.holders.contains_key(&k));
            assert_eq!(
                u.gif_plays[&card_of(k)].since,
                Some(t0),
                "its play record stays"
            );
            assert_eq!(released_count(), before + 1, "its decode is released");
        });
    }

    /// Task 4: scrolled back, the card shows its still (no whole picture to animate) while its whole picture opens again,
    /// and that open does not restart its five minutes.
    #[gpui::test]
    fn scrolling_back_shows_the_still_until_the_decode_lands(cx: &mut gpui::TestAppContext) {
        let w = WindowId::from(WINDOW);
        let k = image_key();
        let card = card_key();
        let t0 = Instant::now();
        cx.update(|cx| {
            gif_seen(k, w, cx);
            land_ready(k, MB, cx);
            set_gif_visible(card, w, true, cx);
            let (plays, moving) = gif_frames(card, w, t0, |_, _| panic!("it is there"), cx);
            assert!(plays && moving.is_some(), "it plays");
            gifs_frame_done(w, cx);
            gifs_frame_done(w, cx);
            assert!(!ui(cx).images.contains_key(&k), "scrolled off");
        });
        let (tx, rx) = answer();
        let back = t0 + Duration::from_secs(60);
        cx.update(|cx| {
            set_gif_visible(card, w, true, cx);
            let (plays, moving) =
                gif_frames(card, w, back, |k, cx| ensure_image_from(k, rx, cx), cx);
            assert!(plays, "it may play");
            assert!(
                moving.is_none(),
                "its still shows while the decode is under way"
            );
            assert!(matches!(ui(cx).images.get(&k), Some(Slot::Loading)));
            gif_seen(k, w, cx);
            gifs_frame_done(w, cx);
        });
        tx.send(Ok(opened(TWO_FRAMES.to_vec(), "a.gif", "image/gif")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            let (_, moving) = gif_frames(card, w, back, |_, _| panic!("it landed"), cx);
            assert!(moving.is_some(), "it plays once the decode lands");
            assert_eq!(
                ui(cx).gif_plays[&card].since,
                Some(t0),
                "its five minutes did not restart"
            );
            assert!(
                ui(cx).image_bytes.get(&k).is_some_and(|n| *n > 0),
                "its decoded size is counted"
            );
        });
    }

    /// Task 4: a GIF that first played at t0, scrolled off at one minute and came back at four still stops at five.
    #[gpui::test]
    fn the_play_limit_survives_scroll_off(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let (k, card) = (image_key(), card_key());
            let t0 = Instant::now();
            let min = |n: u64| t0 + Duration::from_secs(60 * n);
            gif_seen(k, w, cx);
            land_ready(k, MB, cx);
            set_gif_visible(card, w, true, cx);
            assert!(gif_frames(card, w, t0, |_, _| {}, cx).1.is_some());
            gifs_frame_done(w, cx);
            // One minute on, it scrolls off.
            gifs_frame_done(w, cx);
            assert!(!ui(cx).images.contains_key(&k), "its frames went");
            assert!(!ui(cx).gif_plays[&card].visible);
            // Four minutes on, it is back.
            set_gif_visible(card, w, true, cx);
            let (_, rx) = answer();
            let (plays, _) = gif_frames(card, w, min(4), |k, cx| ensure_image_from(k, rx, cx), cx);
            assert!(plays);
            assert!(
                !ui(cx).gif_plays[&card].may_play(min(5)),
                "five minutes from its first play"
            );
            assert!(!gif_frames(card, w, min(5), |_, _| {}, cx).0);
        });
    }

    /// Task 4, review focus 3: the lightbox and the inline card share one whole picture. Neither lets go of what the other
    /// still draws: the card scrolls off while the lightbox shows it, or the lightbox closes while the card plays it.
    #[gpui::test]
    fn the_lightbox_keeps_a_gif_its_card_let_go(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let k = thumb(1, false);
            // The card scrolls off first.
            hold_whole(k, Holder::Lightbox, cx);
            gif_seen(k, w, cx);
            land_ready(k, MB, cx);
            gifs_frame_done(w, cx);
            let before = released_count();
            gifs_frame_done(w, cx);
            assert!(ready(k, cx), "the lightbox still draws it");
            assert_eq!(released_count(), before, "nothing released");
            close_lightbox(cx);
            assert!(!ui(cx).images.contains_key(&k));
            assert_eq!(
                released_count(),
                before + 1,
                "released once, with its last holder"
            );

            // The lightbox closes first.
            let k = thumb(2, false);
            hold_whole(k, Holder::Lightbox, cx);
            gif_seen(k, w, cx);
            land_ready(k, MB, cx);
            let before = released_count();
            close_lightbox(cx);
            assert!(ready(k, cx), "the card still plays it");
            assert_eq!(released_count(), before);
            gifs_frame_done(w, cx);
            assert!(ready(k, cx), "seen this frame");
            gifs_frame_done(w, cx);
            assert!(!ui(cx).images.contains_key(&k));
            assert_eq!(released_count(), before + 1);
        });
    }

    /// Task 4: past 256 MB of decoded playing GIFs, the least recently visible one lets go and shows its still; it is not
    /// opened again while it stays on screen (no decode loop).
    #[gpui::test]
    fn the_playing_budget_evicts_the_least_recently_visible(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let (a, b, c) = (thumb(1, false), thumb(2, false), thumb(3, false));
            for k in [a, b, c] {
                gif_seen(k, w, cx);
                set_gif_visible(card_of(k), w, true, cx);
            }
            let before = released_count();
            for k in [a, b, c] {
                land_ready(k, 100 * MB, cx);
            }
            assert!(
                !ui(cx).images.contains_key(&a),
                "A was the least recently visible"
            );
            assert!(ready(b, cx) && ready(c, cx));
            assert_eq!(released_count(), before + 1);
            // A is still on screen: it keeps its still, and opens nothing.
            let now = Instant::now();
            let (plays, moving) =
                gif_frames(card_of(a), w, now, |_, _| panic!("no decode loop"), cx);
            assert!(plays && moving.is_none());
            gif_seen(a, w, cx);
            gifs_frame_done(w, cx);
            assert!(!ui(cx).images.contains_key(&a));
            // Scrolled off and back, it opens again.
            for k in [b, c] {
                gif_seen(k, w, cx);
            }
            gifs_frame_done(w, cx);
            set_gif_visible(card_of(a), w, true, cx);
            let opened = std::cell::Cell::new(false);
            gif_frames(card_of(a), w, now, |_, _| opened.set(true), cx);
            assert!(opened.get(), "back on screen, it opens again");
        });
    }

    /// One frame of `window` as `gif_visibility` and `gifs_frame_end` paint it: the card is drawn (`gif_frames`), its
    /// visibility measured, and, at least half visible, seen.
    fn paint(card: CardKey, window: WindowId, sees: bool, now: Instant, cx: &mut App) {
        gif_frames(card, window, now, |_, _| {}, cx);
        set_gif_visible(card, window, sees, cx);
        if sees {
            gif_seen(whole_of(card), window, cx);
        }
    }

    /// Polish 3 Task 4: sightings are per (card, window). Two windows draw A; in frame 2 only window 2 sees it (window 1
    /// draws it under half), and window 1's frame end keeps it. In frame 3 neither sees it: window 1's frame end keeps
    /// it, and window 2's, the last window that drew it, lets it go once.
    #[gpui::test]
    fn a_gif_two_windows_show_stays_while_either_sees_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (w1, w2) = (WindowId::from(1), WindowId::from(2));
            let a = thumb(1, false);
            let card = card_of(a);
            let now = Instant::now();
            // Frame 1: both windows see A; it lands at 4 MB.
            set_gif_visible(card, w1, true, cx);
            paint(card, w1, true, now, cx);
            land_ready(a, 4 * MB, cx);
            gifs_frame_done(w1, cx);
            paint(card, w2, true, now, cx);
            gifs_frame_done(w2, cx);
            assert!(ready(a, cx));
            let before = released_count();
            // Frame 2: only window 2 sees it.
            paint(card, w1, false, now, cx);
            gifs_frame_done(w1, cx);
            assert!(ready(a, cx), "window 2 still shows it");
            assert_eq!(released_count(), before, "nothing released");
            paint(card, w2, true, now, cx);
            gifs_frame_done(w2, cx);
            assert!(ready(a, cx));
            // Frame 3: neither sees it.
            paint(card, w1, false, now, cx);
            gifs_frame_done(w1, cx);
            assert!(ready(a, cx), "window 2 has not ended its frame");
            assert_eq!(released_count(), before);
            paint(card, w2, false, now, cx);
            gifs_frame_done(w2, cx);
            assert!(!ui(cx).images.contains_key(&a), "no window saw it");
            assert_eq!(released_count(), before + 1, "released once");
        });
    }

    /// Polish 3 Task 4: a card is visible while any window shows it at least half; one window showing it and another
    /// not does not flip it.
    #[gpui::test]
    fn a_gif_two_windows_show_does_not_flip_visible(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (w1, w2) = (WindowId::from(1), WindowId::from(2));
            let card = card_of(thumb(1, false));
            let now = Instant::now();
            assert!(set_gif_visible(card, w1, true, cx));
            assert!(
                !set_gif_visible(card, w2, false, cx),
                "window 1 still shows it: no change"
            );
            assert!(ui(cx).gif_plays[&card].may_play(now));
            assert!(!set_gif_visible(card, w1, true, cx), "no change");
            assert!(
                set_gif_visible(card, w1, false, cx),
                "no window shows it now"
            );
            assert!(!ui(cx).gif_plays[&card].may_play(now));
        });
    }

    /// Polish 3 Task 4: closing one window lets go of its sightings only: the GIF the other window shows stays, and it
    /// still may play.
    #[gpui::test]
    fn closing_one_window_keeps_the_gif_the_other_shows(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (w1, w2) = (WindowId::from(1), WindowId::from(2));
            let a = thumb(1, false);
            let card = card_of(a);
            let now = Instant::now();
            paint(card, w2, true, now, cx);
            land_ready(a, 4 * MB, cx);
            gifs_frame_done(w2, cx);
            paint(card, w1, true, now, cx);
            gifs_frame_done(w1, cx);
            let before = released_count();
            window_closed(w1, cx);
            assert!(ready(a, cx), "window 2 still shows it");
            assert_eq!(released_count(), before);
            assert!(ui(cx).gif_plays[&card].may_play(now));
        });
    }

    /// Polish 3 Task 4: C was opened in frame 1 and not seen again before it lands, so its last sighting is older than
    /// A's and B's. It counts as seen at landing and its own fit never picks it: the oldest other card (A) goes.
    #[gpui::test]
    fn a_gif_that_lands_into_a_full_budget_plays_and_the_oldest_other_goes(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let (a, b, c) = (thumb(1, false), thumb(2, false), thumb(3, false));
            let now = Instant::now();
            for k in [a, b, c] {
                set_gif_visible(card_of(k), w, true, cx);
            }
            // Frame 1: C is drawn (its open starts); A and B are seen and land.
            gif_frames(card_of(c), w, now, |_, _| {}, cx);
            gif_seen(a, w, cx);
            gif_seen(b, w, cx);
            land_ready(a, 120 * MB, cx);
            land_ready(b, 120 * MB, cx);
            // Frames 2 and 3: A and B are seen; C is not (it lands before its window's frame ends).
            for _ in 0..2 {
                gif_seen(a, w, cx);
                gif_seen(b, w, cx);
            }
            let before = released_count();
            land_ready(c, 100 * MB, cx);
            assert!(ready(c, cx), "C just landed: it plays");
            assert!(!ui(cx).images.contains_key(&a), "A, the oldest other, goes");
            assert!(ready(b, cx));
            assert_eq!(released_count(), before + 1);
        });
    }

    /// Polish 3 Task 4 (ruling R9): a GIF that alone is over the budget still plays after its own landing; the next fit
    /// may evict it as the oldest.
    #[gpui::test]
    fn a_single_gif_over_the_budget_is_not_evicted_by_its_own_landing(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let c = thumb(3, false);
            set_gif_visible(card_of(c), w, true, cx);
            gif_frames(card_of(c), w, Instant::now(), |_, _| {}, cx);
            land_ready(c, 300 * MB, cx);
            assert!(ready(c, cx), "it plays");
        });
    }

    /// Polish 3 Task 4 (ruling R4): two playing cards with the same `last_seen` break the tie by the older window
    /// sighting tick, then by the stable key order (client, channel, seq, index), never by `HashMap` order. (Ticks are
    /// unique, so a tie is forced here.)
    #[gpui::test]
    fn a_tie_on_last_seen_breaks_by_the_older_sighting_then_the_key(cx: &mut gpui::TestAppContext) {
        let w = WindowId::from(WINDOW);
        cx.update(|cx| {
            let (a, b) = (thumb(1, false), thumb(2, false));
            // B is sighted before A: B's sighting tick is the older, though A's key is the lower.
            for k in [b, a] {
                gif_seen(k, w, cx);
                land_ready(k, 10 * MB, cx);
            }
            let tie = ui(cx).gif_ticks + 1;
            for k in [a, b] {
                ui(cx).gif_cards.get_mut(&k).expect("playing").last_seen = tie;
            }
            ui(cx).image_bytes.insert(a, 250 * MB);
            fit_display_budget(None, cx);
            assert!(ready(a, cx), "A was sighted later");
            assert!(
                !ui(cx).images.contains_key(&b),
                "B, the older sighting, goes"
            );
            forget_owner(5, cx);
        });
        cx.update(|cx| {
            // The same last_seen and the same sighting tick: the lower key goes.
            let (c, d) = (thumb(4, false), thumb(3, false));
            for k in [c, d] {
                gif_seen(k, w, cx);
                land_ready(k, 10 * MB, cx);
            }
            let tie = ui(cx).gif_ticks + 1;
            for k in [c, d] {
                let card = ui(cx).gif_cards.get_mut(&k).expect("playing");
                card.last_seen = tie;
                for s in card.windows.iter_mut() {
                    s.tick = tie;
                }
            }
            ui(cx).image_bytes.insert(c, 250 * MB);
            fit_display_budget(None, cx);
            assert!(!ui(cx).images.contains_key(&d), "D, the lower key, goes");
            assert!(ready(c, cx));
        });
    }

    /// Polish 3 Task 4 (ruling R4), deterministically: the eviction rank, not `HashMap` order, decides. With the same
    /// `last_seen`, the older sighting tick (the card's newest sighting in any window) ranks first; with that the same
    /// too, the key alone decides, in the order client, channel, seq, index. Each comparison is strict, so a rank without
    /// the tie-breaks fails here every time.
    #[test]
    fn the_eviction_rank_breaks_a_tie_by_the_sighting_then_the_key() {
        let card = |ticks: &[u64]| GifCard {
            windows: ticks
                .iter()
                .enumerate()
                .map(|(i, tick)| GifSighting {
                    window: WindowId::from(i as u64 + 1),
                    seen: false,
                    tick: *tick,
                })
                .collect(),
            last_seen: 50,
            evicted: false,
        };
        let key = |client, channel: u8, seq, index| ImageKey {
            client,
            channel: ChannelId([channel; 16]),
            seq,
            index,
            thumb: false,
        };
        let k = key(5, 4, 3, 0);
        // The older sighting: the newest tick over its windows (10 against 20), not its oldest (1 against 15).
        assert!(eviction_rank(&k, &card(&[1, 10])) < eviction_rank(&k, &card(&[15, 20])));
        // The same last_seen and sighting: client, then channel, then seq, then index.
        let same = card(&[10]);
        let ordered = [
            key(1, 9, 9, 9),
            key(2, 1, 9, 9),
            key(2, 2, 1, 9),
            key(2, 2, 2, 1),
            key(2, 2, 2, 2),
        ];
        for pair in ordered.windows(2) {
            assert!(
                eviction_rank(&pair[0], &same) < eviction_rank(&pair[1], &same),
                "{:?} goes before {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    /// Polish 3 Task 4: a landing marks its card seen. C was drawn first (its draw tick is the oldest) and landed after
    /// A was seen; when D lands over the budget, A, the oldest other, goes, and C stays. Without the landing tick C would
    /// still date from its draw and go.
    #[gpui::test]
    fn a_landing_counts_as_a_sighting_for_later_fits(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let (a, c, d) = (thumb(1, false), thumb(3, false), thumb(4, false));
            let now = Instant::now();
            for k in [a, c, d] {
                set_gif_visible(card_of(k), w, true, cx);
            }
            gif_frames(card_of(c), w, now, |_, _| {}, cx);
            gif_seen(a, w, cx);
            land_ready(a, 100 * MB, cx);
            land_ready(c, 100 * MB, cx);
            gif_frames(card_of(d), w, now, |_, _| {}, cx);
            let before = released_count();
            land_ready(d, 100 * MB, cx);
            assert!(ready(c, cx), "C was seen at its landing, after A");
            assert!(!ui(cx).images.contains_key(&a), "A, the oldest other, goes");
            assert!(ready(d, cx));
            assert_eq!(released_count(), before + 1);
        });
    }

    /// The five whole pictures of one message, from seq `first`, for the lightbox.
    fn lightbox_keys(first: u64) -> Vec<ImageKey> {
        (0..5).map(|i| thumb(first + i, false)).collect()
    }

    /// The lightbox draws `keys[at]`, as `lightbox_overlay` does with a client: answers the keys it opened, in order.
    fn show(keys: &[ImageKey], at: usize, cx: &mut App) -> Vec<ImageKey> {
        let mut opened = Vec::new();
        lightbox_showing_with(
            keys,
            at,
            |k, cx| {
                opened.push(k);
                ui(cx).images.insert(k, Slot::Loading);
            },
            cx,
        );
        opened
    }

    /// A playing GIF card of `key`, seen in `WINDOW` and landed at `bytes`.
    fn playing(key: ImageKey, bytes: u64, cx: &mut App) {
        let w = WindowId::from(WINDOW);
        set_gif_visible(card_of(key), w, true, cx);
        gif_seen(key, w, cx);
        land_ready(key, bytes, cx);
    }

    /// Polish 3 Task 5: stepping through five pictures keeps only the one shown and its neighbours; the ones left
    /// behind are released.
    #[gpui::test]
    fn the_lightbox_keeps_only_the_current_picture_and_its_neighbours(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            let before = released_count();
            for at in 0..4 {
                for k in show(&keys, at, cx) {
                    land_ready(k, 10 * MB, cx);
                }
            }
            for k in &keys[..2] {
                assert!(!ui(cx).images.contains_key(k), "{k:?} is released");
                assert!(!ui(cx).holders.contains_key(k));
            }
            for k in &keys[2..] {
                assert!(ready(*k, cx), "{k:?} stays");
            }
            assert_eq!(released_count(), before + 2);
            assert_eq!(ui(cx).lightbox_current, Some(keys[3]));
        });
    }

    /// Polish 3 Task 5 (ruling: prefetch neighbours): the picture shown opens first, then the one before and the one
    /// after, and nothing else.
    #[gpui::test]
    fn showing_a_picture_opens_its_neighbours(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            assert_eq!(show(&keys, 2, cx), vec![keys[2], keys[1], keys[3]]);
            close_lightbox(cx);
            let keys = lightbox_keys(20);
            assert_eq!(show(&keys, 0, cx), vec![keys[0], keys[1]]);
        });
    }

    /// Polish 3 Task 5: a step lands on a neighbour already there: it is not opened again; the next one opens, and the
    /// one now two away goes.
    #[gpui::test]
    fn stepping_to_a_ready_neighbour_opens_nothing_new_for_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            for k in show(&keys, 2, cx) {
                land_ready(k, 10 * MB, cx);
            }
            let before = released_count();
            assert_eq!(show(&keys, 3, cx), vec![keys[4]], "only the new neighbour");
            assert!(ready(keys[3], cx), "the shown picture was ready");
            assert!(!ui(cx).images.contains_key(&keys[1]), "two away goes");
            assert_eq!(released_count(), before + 1);
        });
    }

    /// Polish 3 Task 5 (ruling R4): with 260 MB held, a neighbour does not fit and is not opened.
    #[gpui::test]
    fn a_neighbour_the_budget_cannot_fit_is_not_opened(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            playing(thumb(1, false), 125 * MB, cx);
            playing(thumb(2, false), 125 * MB, cx);
            let keys = lightbox_keys(10);
            // The picture shown is already decoded (10 MB).
            land_ready(keys[2], 10 * MB, cx);
            assert_eq!(show(&keys, 2, cx), Vec::<ImageKey>::new());
            for k in [keys[1], keys[3]] {
                assert!(!ui(cx).images.contains_key(&k) && !ui(cx).holders.contains_key(&k));
            }
            assert!(ready(keys[2], cx));
            // The cards scroll off: the neighbours fit now and open on the next draw.
            let w = WindowId::from(WINDOW);
            gifs_frame_done(w, cx);
            gifs_frame_done(w, cx);
            assert_eq!(show(&keys, 2, cx), vec![keys[1], keys[3]]);
        });
    }

    /// Polish 3 Task 5: a neighbour opened while it fitted (ruling R4) and let go by the budget when it landed is not
    /// opened again on the next draw (no decode loop); it opens once it is the picture shown.
    #[gpui::test]
    fn a_neighbour_the_budget_let_go_is_not_opened_again(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (a, b) = (thumb(1, false), thumb(2, false));
            playing(a, 125 * MB, cx);
            playing(b, 125 * MB, cx);
            let keys = lightbox_keys(10);
            assert_eq!(show(&keys, 2, cx), vec![keys[2], keys[1], keys[3]]);
            land_ready(keys[1], 10 * MB, cx);
            assert!(
                !ui(cx).images.contains_key(&keys[1]),
                "the neighbour that does not fit goes first"
            );
            assert!(ready(a, cx) && ready(b, cx));
            assert_eq!(show(&keys, 2, cx), Vec::<ImageKey>::new(), "no decode loop");
            assert_eq!(
                show(&keys, 1, cx),
                vec![keys[1], keys[0]],
                "shown, it opens"
            );
        });
    }

    /// Polish 3 Task 5 (fix wave): a neighbour the budget let go opens again, while it stays a neighbour, once its
    /// size fits beside what is held (the cards scrolled off), so a step to it stays instant.
    #[gpui::test]
    fn a_neighbour_the_budget_let_go_opens_again_once_it_fits(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (a, b) = (thumb(1, false), thumb(2, false));
            playing(a, 125 * MB, cx);
            playing(b, 125 * MB, cx);
            let keys = lightbox_keys(10);
            assert_eq!(show(&keys, 2, cx), vec![keys[2], keys[1], keys[3]]);
            land_ready(keys[1], 10 * MB, cx);
            assert!(!ui(cx).images.contains_key(&keys[1]));
            assert_eq!(show(&keys, 2, cx), Vec::<ImageKey>::new(), "no decode loop");
            let w = WindowId::from(WINDOW);
            gifs_frame_done(w, cx);
            gifs_frame_done(w, cx);
            assert_eq!(show(&keys, 2, cx), vec![keys[1]], "it fits now");
            assert!(ui(cx).lightbox_unfit.is_empty());
        });
    }

    /// Polish 3 Task 5: the viewer's pictures share the budget with the playing cards. The neighbour goes first, then
    /// the least recently visible card; the other card and the picture shown stay.
    #[gpui::test]
    fn viewer_pictures_count_toward_the_budget(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (a, b) = (thumb(1, false), thumb(2, false));
            playing(a, 100 * MB, cx);
            playing(b, 100 * MB, cx);
            let keys = lightbox_keys(10);
            let (l, n) = (keys[0], keys[1]);
            assert_eq!(show(&keys, 0, cx), vec![l, n]);
            land_ready(n, 50 * MB, cx);
            assert!(ready(n, cx), "250 MB fits");
            let before = released_count();
            land_ready(l, 100 * MB, cx);
            assert!(!ui(cx).images.contains_key(&n), "the neighbour goes first");
            assert!(!ui(cx).images.contains_key(&a), "then the oldest card");
            assert!(ready(b, cx) && ready(l, cx));
            assert_eq!(released_count(), before + 2);
        });
    }

    /// Polish 3 Task 5: the picture shown alone over the budget still shows, and nothing else is held.
    #[gpui::test]
    fn the_current_picture_always_shows_even_over_the_budget(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let c = thumb(1, false);
            playing(c, 50 * MB, cx);
            let keys = lightbox_keys(10);
            let (l, n) = (keys[0], keys[1]);
            assert_eq!(show(&keys, 0, cx), vec![l, n]);
            land_ready(n, 10 * MB, cx);
            land_ready(l, 300 * MB, cx);
            assert!(ready(l, cx), "it shows");
            assert!(!ui(cx).images.contains_key(&n) && !ui(cx).images.contains_key(&c));
            assert_eq!(ui(cx).holders.keys().copied().collect::<Vec<_>>(), vec![l]);
        });
    }

    /// Polish 3 Task 5: with the picture shown over the budget, a card that lands after it is let go too (its own
    /// landing does not keep it, as it does with no picture shown, ruling R9): nothing else is held.
    #[gpui::test]
    fn a_card_landing_beside_an_oversized_picture_shown_is_let_go(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            show(&keys, 0, cx);
            land_ready(keys[0], 300 * MB, cx);
            let c = thumb(1, false);
            playing(c, 10 * MB, cx);
            assert!(ready(keys[0], cx));
            assert!(!ui(cx).images.contains_key(&c), "the card shows its still");
            assert!(ui(cx).gif_cards[&c].evicted);
        });
    }

    /// Polish 3 Task 5 (review focus 3): a neighbour the channel still plays shares its decode with the viewer. When
    /// the viewer steps two away, it lets go of its hold only: the picture stays ready and nothing is released.
    #[gpui::test]
    fn a_neighbour_the_channel_still_plays_keeps_its_decode(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            let n = keys[1];
            playing(n, 10 * MB, cx);
            for k in show(&keys, 2, cx) {
                land_ready(k, 10 * MB, cx);
            }
            assert_eq!(
                ui(cx).holders[&n],
                Holders {
                    card: true,
                    lightbox: true
                }
            );
            let before = released_count();
            for k in show(&keys, 3, cx) {
                land_ready(k, 10 * MB, cx);
            }
            assert!(ready(n, cx), "the card still plays it");
            assert_eq!(
                ui(cx).holders[&n],
                Holders {
                    card: true,
                    lightbox: false
                }
            );
            assert_eq!(released_count(), before);
        });
    }

    /// Polish 3 Task 5: closing the viewer forgets the picture it showed.
    #[gpui::test]
    fn closing_the_lightbox_forgets_the_picture_shown(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let keys = lightbox_keys(10);
            show(&keys, 1, cx);
            assert_eq!(ui(cx).lightbox_current, Some(keys[1]));
            close_lightbox(cx);
            assert_eq!(ui(cx).lightbox_current, None);
            assert!(ui(cx).holders.is_empty() && ui(cx).images.is_empty());
        });
    }

    /// Task 4: a thumbnail evicted by the LRU also lets go of GPUI's decode.
    #[gpui::test]
    fn thumbnail_eviction_releases_the_decode(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let before = released_count();
            for seq in 0..=THUMBS_KEPT as u64 {
                land_ready(thumb(seq, true), 1024, cx);
            }
            let u = ui(cx);
            assert_eq!(u.thumb_lru.len(), THUMBS_KEPT);
            assert!(!u.images.contains_key(&thumb(0, true)));
            assert!(!u.image_bytes.contains_key(&thumb(0, true)));
            assert_eq!(released_count(), before + 1);
        });
    }

    /// Task 4: the thumbnails kept are bounded by their decoded bytes too.
    #[gpui::test]
    fn thumbnails_are_bounded_by_bytes(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let before = released_count();
            for seq in 0..3 {
                land_ready(thumb(seq, true), 50 * MB, cx);
            }
            assert!(!ui(cx).images.contains_key(&thumb(0, true)));
            assert!(ready(thumb(1, true), cx) && ready(thumb(2, true), cx));
            assert_eq!(released_count(), before + 1);
        });
    }

    /// Task 4: a release drops the holds, the decoded sizes and the playing GIFs of its client too.
    #[gpui::test]
    fn forget_owner_drops_the_holds_and_sizes(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let w = WindowId::from(WINDOW);
            let k = thumb(1, false);
            hold_whole(k, Holder::Lightbox, cx);
            gif_seen(k, w, cx);
            land_ready(k, MB, cx);
            land_ready(thumb(2, true), MB, cx);
            let before = released_count();
            forget_owner(5, cx);
            let u = ui(cx);
            assert!(u.holders.is_empty() && u.image_bytes.is_empty() && u.gif_cards.is_empty());
            assert_eq!(released_count(), before + 2, "its decodes are released");
        });
    }

    #[gpui::test]
    fn thumbnails_are_bounded(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let full = thumb(9999, false);
            land(full, cx);
            // The oldest thumbnail is used again after the others: it must outlive the next ones.
            for seq in 0..600 {
                land(thumb(seq, true), cx);
                if seq == 100 {
                    ui(cx).touch_thumb(thumb(0, true));
                }
            }
            let u = ui(cx);
            let thumbs = u.images.keys().filter(|k| k.thumb).count();
            assert_eq!(thumbs, THUMBS_KEPT);
            assert_eq!(u.thumb_lru.len(), THUMBS_KEPT);
            assert!(u.images.contains_key(&full), "an open full picture stays");
            assert!(u.images.contains_key(&thumb(599, true)));
            assert!(!u.images.contains_key(&thumb(1, true)));
            assert!(
                u.images.contains_key(&thumb(0, true)),
                "a thumbnail used again outlives older ones"
            );
            assert!(!u.images.contains_key(&thumb(88, true)));
            assert!(
                !u.media_owners
                    .contains_key(&MediaKey::Image(thumb(1, true)))
            );
        });
    }

    #[gpui::test]
    fn forget_owner_still_clears_all(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            for seq in 0..10 {
                land(thumb(seq, true), cx);
            }
            land(thumb(77, false), cx);
            forget_owner(5, cx);
            let u = ui(cx);
            assert!(u.images.is_empty() && u.thumb_lru.is_empty() && u.media_owners.is_empty());
        });
    }

    const CHANNEL: ChannelId = ChannelId([3; 16]);

    fn image_key() -> ImageKey {
        ImageKey {
            client: 7,
            channel: CHANNEL,
            seq: 1,
            index: 0,
            thumb: false,
        }
    }

    fn card_key() -> CardKey {
        CardKey {
            client: 7,
            channel: CHANNEL,
            seq: 1,
            index: 0,
        }
    }

    type Answer = tokio::sync::oneshot::Sender<
        Result<dilla_client::features::attachments::Opened, dilla_client::ClientError>,
    >;

    fn answer() -> (Answer, OpenAnswer) {
        tokio::sync::oneshot::channel()
    }

    fn opened(
        bytes: Vec<u8>,
        name: &str,
        mime: &str,
    ) -> dilla_client::features::attachments::Opened {
        dilla_client::features::attachments::Opened {
            bytes: zeroize::Zeroizing::new(bytes),
            name: name.to_owned(),
            mime: mime.to_owned(),
        }
    }

    fn png() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([9, 9, 9]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([9, 9, 9]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// The card's picture box at 2x (280 x 210 less the border).
    const CARD_PX: (u32, u32) = (556, 416);

    /// A card's preview landed, ready (its own 4 x 4 picture).
    fn preview(cx: &mut App) -> (ImageKey, Arc<Image>) {
        let k = ImageKey {
            thumb: true,
            ..image_key()
        };
        land_ready(k, 64, cx);
        let Some(Slot::Ready(p)) = ui(cx).images.get(&k).cloned() else {
            panic!("the preview landed");
        };
        (k, p)
    }

    fn shown(k: ImageKey, cx: &mut App) -> Option<Arc<Image>> {
        match ui(cx).images.get(&k) {
            Some(Slot::Ready(i)) => Some(i.clone()),
            _ => None,
        }
    }

    /// Jonas 2026-12-18: an image of at most 10 MB ends with its whole file, scaled to cover the card's device-pixel
    /// box, in its card, in the preview's slot (so the card's box does not change).
    #[gpui::test]
    fn an_image_up_to_10_mb_ends_sharp_in_its_card(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = answer();
        let (k, thumb_picture) = cx.update(|cx| {
            let (k, thumb_picture) = preview(cx);
            card_drawn(k, ("image/png", SHARP_MAX), CARD_PX, || rx, cx);
            let u = ui(cx);
            assert_eq!(
                u.sharp.get(&k),
                Some(&Sharp::Loading {
                    generation: u.opens,
                    target: CARD_PX
                })
            );
            (k, thumb_picture)
        });
        tx.send(Ok(opened(png_of(1200, 900), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            // Copilot on #286: made, the sharp picture waits for GPUI's decode; the preview shows meanwhile, never a
            // blank frame.
            assert_eq!(
                ui(cx).sharp.get(&k),
                Some(&Sharp::Decoded { target: CARD_PX })
            );
            assert_eq!(shown(k, cx).map(|i| i.id()), Some(thumb_picture.id()));
            assert!(sharp_waiting(k, cx).is_some());
            assert!(promote_sharp(k, cx), "decoded: it takes the slot");
            assert!(sharp_waiting(k, cx).is_none());
            let image = shown(k, cx).expect("the card shows a picture");
            // 1200 x 900, its middle 1200 x 898 (the box's aspect) scaled by 556 / 1200: 556 x 416.
            assert_eq!(dimensions(&image), Some((556, 416)));
            assert_eq!(ui(cx).image_bytes[&k], 556 * 416 * 4);
            assert_eq!(
                ui(cx).sharp.get(&k),
                Some(&Sharp::Ready { target: CARD_PX })
            );
            assert_eq!(ui(cx).thumb_lru.back(), Some(&k), "kept as a preview is");
        });
    }

    /// Jonas 2026-12-18: an image over 10 MB never opens its whole file from its card (the lightbox opens it, as
    /// before), and a GIF keeps its own rules; at exactly 10 MB it opens.
    #[gpui::test]
    fn an_image_over_10_mb_never_opens_its_whole_file_from_its_card(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (k, before) = preview(cx);
            let opens = Rc::new(std::cell::Cell::new(0));
            let open = || {
                let opens = opens.clone();
                move || {
                    opens.set(opens.get() + 1);
                    answer().1
                }
            };
            card_drawn(k, ("image/jpeg", SHARP_MAX + 1), CARD_PX, open(), cx);
            card_drawn(k, ("image/gif", 1024), CARD_PX, open(), cx);
            assert_eq!(opens.get(), 0);
            assert!(!ui(cx).sharp.contains_key(&k));
            assert_eq!(shown(k, cx).map(|i| i.id()), Some(before.id()));
            assert!(sharpens("image/jpeg", SHARP_MAX));
            assert!(!sharpens("image/jpeg", SHARP_MAX + 1));
            assert!(!sharpens("image/gif", 1));
        });
    }

    /// A failed open (or bytes that do not decode) keeps the preview, and the card opens nothing again.
    #[gpui::test]
    fn a_failed_open_keeps_the_preview(cx: &mut gpui::TestAppContext) {
        for good_answer in [false, true] {
            let (tx, rx) = answer();
            let (k, before) = cx.update(|cx| {
                forget_owner(image_key().client, cx);
                let (k, before) = preview(cx);
                card_drawn(k, ("image/png", 1024), CARD_PX, || rx, cx);
                (k, before)
            });
            if good_answer {
                tx.send(Ok(opened(b"not a picture".to_vec(), "a.png", "image/png")))
                    .ok();
            } else {
                drop(tx);
            }
            cx.run_until_parked();
            cx.update(|cx| {
                assert_eq!(shown(k, cx).map(|i| i.id()), Some(before.id()));
                assert_eq!(ui(cx).sharp.get(&k), Some(&Sharp::Failed));
                card_drawn(k, ("image/png", 1024), CARD_PX, || panic!("no retry"), cx);
            });
        }
    }

    /// Two cards of one attachment (one message drawn twice, or in two windows) open its whole file once.
    #[gpui::test]
    fn two_cards_of_one_attachment_open_it_once(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = answer();
        let k = cx.update(|cx| {
            let (k, _) = preview(cx);
            card_drawn(k, ("image/png", 1024), CARD_PX, || rx, cx);
            card_drawn(
                k,
                ("image/png", 1024),
                CARD_PX,
                || panic!("opened twice"),
                cx,
            );
            k
        });
        tx.send(Ok(opened(png_of(40, 30), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            promote_sharp(k, cx);
            card_drawn(
                k,
                ("image/png", 1024),
                CARD_PX,
                || panic!("opened again"),
                cx,
            );
            // Smaller than the card: never scaled up.
            assert_eq!(shown(k, cx).and_then(|i| dimensions(&i)), Some((40, 30)));
        });
    }

    /// A card's preview landed, ready, for the message `seq`.
    fn preview_at(seq: u64, cx: &mut App) -> (ImageKey, Arc<Image>) {
        let k = ImageKey {
            seq,
            thumb: true,
            ..image_key()
        };
        land_ready(k, 64, cx);
        (k, shown(k, cx).expect("the preview landed"))
    }

    fn decoded(k: ImageKey) -> bool {
        SHARP_DECODES.with(|d| d.borrow().contains(&k))
    }

    /// A PNG whose header names `w` x `h` and holds no pixels (its chunks' CRCs are right, so its header reads).
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        fn crc(bytes: &[u8]) -> u32 {
            let mut c = !0u32;
            for b in bytes {
                c ^= u32::from(*b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        (c >> 1) ^ 0xEDB8_8320
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        }
        let chunk = |kind: &[u8], data: &[u8]| {
            let mut out = (data.len() as u32).to_be_bytes().to_vec();
            let mut body = kind.to_vec();
            body.extend_from_slice(data);
            out.extend_from_slice(&body);
            out.extend_from_slice(&crc(&body).to_be_bytes());
            out
        };
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend(chunk(b"IHDR", &ihdr));
        out.extend(chunk(b"IDAT", &[0; 4]));
        out.extend(chunk(b"IEND", &[]));
        out
    }

    /// Final review of #286: a picture whose header names more than 24 MP is never decoded for its card (a PNG under
    /// 10 MB can name 8192 x 8192); it keeps its preview.
    #[gpui::test]
    fn an_image_over_the_pixel_cap_never_decodes_and_keeps_its_preview(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = answer();
        let (k, before) = cx.update(|cx| {
            let (k, before) = preview_at(40, cx);
            card_drawn(k, ("image/png", 1024), CARD_PX, || rx, cx);
            (k, before)
        });
        tx.send(Ok(opened(png_header(6000, 5000), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(ui(cx).sharp.get(&k), Some(&Sharp::TooLarge));
            assert_eq!(shown(k, cx).map(|i| i.id()), Some(before.id()));
        });
    }

    /// Final review of #286: with many cards drawn at once, at most two sharp opens run (fetch and decode); the next
    /// starts as one lands.
    #[gpui::test]
    fn at_most_two_sharp_opens_run_at_once(cx: &mut gpui::TestAppContext) {
        let opened_count = Rc::new(std::cell::Cell::new(0));
        let mut senders = Vec::new();
        let keys = cx.update(|cx| {
            (50..55)
                .map(|seq| {
                    let (k, _) = preview_at(seq, cx);
                    let (tx, rx) = answer();
                    senders.push(tx);
                    let n = opened_count.clone();
                    card_drawn(
                        k,
                        ("image/png", 1024),
                        CARD_PX,
                        move || {
                            n.set(n.get() + 1);
                            rx
                        },
                        cx,
                    );
                    k
                })
                .collect::<Vec<_>>()
        });
        let running = |cx: &mut App| {
            keys.iter()
                .filter(|k| matches!(ui(cx).sharp.get(k), Some(Sharp::Loading { .. })))
                .count()
        };
        cx.update(|cx| {
            assert_eq!(SHARP_IN_FLIGHT, 2);
            assert_eq!((running(cx), opened_count.get()), (2, 2));
        });
        senders
            .remove(0)
            .send(Ok(opened(png_of(40, 30), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                (running(cx), opened_count.get()),
                (2, 3),
                "the next started"
            );
            assert_eq!(
                ui(cx).sharp.get(&keys[0]),
                Some(&Sharp::Decoded { target: CARD_PX })
            );
        });
    }

    /// Final review of #286: a card whose slot goes while its file is fetched never decodes it, and its slot is not
    /// filled again; a waiting card no longer drawn is dropped before it opens anything.
    #[gpui::test]
    fn a_card_gone_mid_fetch_never_decodes_and_a_waiting_one_off_screen_never_opens(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = answer();
        let (_tx2, rx2) = answer();
        let (gone, waiting) = cx.update(|cx| {
            let (gone, _) = preview_at(60, cx);
            let (busy, _) = preview_at(61, cx);
            let (waiting, _) = preview_at(62, cx);
            card_drawn(gone, ("image/png", 1024), CARD_PX, || rx, cx);
            card_drawn(busy, ("image/png", 1024), CARD_PX, || rx2, cx);
            card_drawn(
                waiting,
                ("image/png", 1024),
                CARD_PX,
                || panic!("a card off screen opened"),
                cx,
            );
            assert!(matches!(
                ui(cx).sharp.get(&waiting),
                Some(Sharp::Queued { .. })
            ));
            // Two frames end with neither card drawn; the first card's slot goes (scrolled away, evicted).
            gifs_frame_done(WindowId::from(WINDOW), cx);
            gifs_frame_done(WindowId::from(WINDOW), cx);
            let gone_pictures = ui(cx).drop_slot(gone);
            release_unshared(gone_pictures, cx);
            (gone, waiting)
        });
        tx.send(Ok(opened(png_of(40, 30), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!decoded(gone), "its file never reached the decoder");
            assert!(!ui(cx).images.contains_key(&gone), "its slot stays empty");
            assert!(!ui(cx).sharp.contains_key(&gone));
            assert!(!ui(cx).sharp.contains_key(&waiting), "dropped unstarted");
        });
    }

    /// Final review of #286: a card drawn for another device-pixel box (moved to a denser screen) is made again, once,
    /// at that size.
    #[gpui::test]
    fn a_denser_screen_sharpens_the_card_again_once(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = answer();
        let k = cx.update(|cx| {
            let (k, _) = preview_at(70, cx);
            card_drawn(k, ("image/png", 1024), CARD_PX, || rx, cx);
            k
        });
        tx.send(Ok(opened(png_of(1200, 900), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        let dense = (840, 630);
        let (tx, rx) = answer();
        cx.update(|cx| {
            assert!(promote_sharp(k, cx));
            card_drawn(k, ("image/png", 1024), CARD_PX, || panic!("same box"), cx);
            card_drawn(k, ("image/png", 1024), dense, || rx, cx);
            card_drawn(k, ("image/png", 1024), dense, || panic!("once"), cx);
        });
        tx.send(Ok(opened(png_of(1200, 900), "a.png", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(promote_sharp(k, cx));
            assert_eq!(shown(k, cx).and_then(|i| dimensions(&i)), Some((840, 630)));
            assert_eq!(ui(cx).sharp.get(&k), Some(&Sharp::Ready { target: dense }));
        });
    }

    /// Copilot on #286: a card whose preview is missing or unreadable (a settled `Failed` slot) still opens its whole
    /// file once, and shows it; if that fails too, the card keeps its placeholder and opens nothing again.
    #[gpui::test]
    fn a_card_with_no_preview_still_sharpens_once(cx: &mut gpui::TestAppContext) {
        for works in [true, false] {
            let (tx, rx) = answer();
            let k = cx.update(|cx| {
                let k = ImageKey {
                    seq: if works { 80 } else { 81 },
                    thumb: true,
                    ..image_key()
                };
                land(k, cx);
                assert!(matches!(ui(cx).images.get(&k), Some(Slot::Failed)));
                card_drawn(k, ("image/png", 1024), CARD_PX, || rx, cx);
                k
            });
            let bytes = if works {
                png_of(1200, 900)
            } else {
                b"not a picture".to_vec()
            };
            tx.send(Ok(opened(bytes, "a.png", "image/png"))).ok();
            cx.run_until_parked();
            cx.update(|cx| {
                if works {
                    assert!(promote_sharp(k, cx));
                    assert_eq!(shown(k, cx).and_then(|i| dimensions(&i)), Some((556, 416)));
                } else {
                    assert_eq!(ui(cx).sharp.get(&k), Some(&Sharp::Failed));
                    assert!(
                        matches!(ui(cx).images.get(&k), Some(Slot::Failed)),
                        "the placeholder"
                    );
                    card_drawn(k, ("image/png", 1024), CARD_PX, || panic!("no retry"), cx);
                }
            });
        }
    }

    /// One second of silence, 16-bit mono WAV at 8 kHz.
    fn wav() -> Vec<u8> {
        let (rate, n) = (8000u32, 8000u32);
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + n * 2).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(n * 2).to_le_bytes());
        out.extend(std::iter::repeat_n(0u8, (n * 2) as usize));
        out
    }

    /// Coordinator item 3 (re-review N3, driven through `ensure_image` itself): a picture whose client is released while
    /// it opens is never cached.
    #[gpui::test]
    fn ensure_image_keeps_nothing_after_a_release_mid_open(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = answer();
        cx.update(|cx| ensure_image_from(image_key(), rx, cx));
        cx.update(|cx| forget_owner(7, cx));
        tx.send(Ok(opened(png(), "a.png", "image/png"))).ok();
        cx.run_until_parked();
        cx.update(|cx| {
            let u = ui(cx);
            assert!(u.images.is_empty(), "no picture cached without an owner");
            assert!(u.media_owners.is_empty());
        });
        // Without a release the same open lands.
        let (tx, rx) = answer();
        cx.update(|cx| ensure_image_from(image_key(), rx, cx));
        tx.send(Ok(opened(png(), "a.png", "image/png"))).ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(
                ui(cx).images.get(&image_key()),
                Some(Slot::Ready(_))
            ))
        });
    }

    /// An open that answers whatever the test sends, and says whether it was asked for.
    fn recorded(
        rx: OpenAnswer,
    ) -> (
        Rc<std::cell::Cell<bool>>,
        impl FnOnce() -> OpenAnswer + 'static,
    ) {
        let asked = Rc::new(std::cell::Cell::new(false));
        let a = asked.clone();
        (asked, move || {
            a.set(true);
            rx
        })
    }

    /// Review L m7: the save dialog asks first, and the file is opened (decrypted) only once a path was chosen, so no
    /// plaintext waits on a dialog the person may leave open for as long as they like.
    #[gpui::test]
    fn a_save_decrypts_only_after_its_path_is_chosen(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-l-m7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = answer();
        let (asked, open) = recorded(rx);
        cx.update(|cx| save_from(card_key(), "a.txt", open, dir.clone(), cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path(), "the dialog asks first");
        assert!(!asked.get(), "nothing is opened while the dialog asks");
        cx.simulate_new_path_selection(|_| Some(dir.join("a.txt")));
        cx.run_until_parked();
        assert!(asked.get(), "the chosen path opens the file");
        tx.send(Ok(opened(b"secret".to_vec(), "a.txt", "text/plain")))
            .ok();
        cx.run_until_parked();
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"secret");
        cx.update(|cx| {
            let u = ui(cx);
            assert!(u.cards.is_empty() && u.saves.is_empty());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review HL I3: while the save dialog asks, the save holds no strong handle to its client (a `Weak`, upgraded
    /// only once a path is chosen), so a Forget or a sign-out can close the client's store meanwhile; a client gone by
    /// then opens nothing and writes nothing.
    #[gpui::test]
    fn a_save_holds_no_client_while_its_dialog_asks(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-hl-i3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A stand-in for the client: what the save captures of it is all that is checked.
        let holder = Rc::new(());
        let (_tx, rx) = answer();
        let asked = Rc::new(std::cell::Cell::new(false));
        let a = asked.clone();
        let weak = Rc::downgrade(&holder);
        let home = dir.clone();
        cx.update(move |cx| {
            save_weak(
                weak,
                move |_: &()| {
                    a.set(true);
                    rx
                },
                card_key(),
                "a.txt",
                home,
                cx,
            )
        });
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        assert_eq!(
            Rc::strong_count(&holder),
            1,
            "the open dialog holds no client"
        );
        drop(holder);
        cx.simulate_new_path_selection(|_| Some(dir.join("a.txt")));
        cx.run_until_parked();
        assert!(!asked.get(), "a client gone by then opens nothing");
        assert!(!dir.join("a.txt").exists());
        cx.update(|cx| {
            let u = ui(cx);
            assert!(u.cards.is_empty() && u.saves.is_empty());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Coordinator item 3, driven through `save` itself: a client released while its save dialog asks opens nothing and
    /// writes nothing.
    #[gpui::test]
    fn save_opens_nothing_after_a_release_mid_dialog(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-l-m7r-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (_tx, rx) = answer();
        let (asked, open) = recorded(rx);
        cx.update(|cx| save_from(card_key(), "a.txt", open, dir.clone(), cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        cx.update(|cx| forget_owner(7, cx));
        cx.simulate_new_path_selection(|_| Some(dir.join("a.txt")));
        cx.run_until_parked();
        assert!(!asked.get(), "nothing opened after the release");
        assert!(!dir.join("a.txt").exists());
        cx.update(|cx| {
            let u = ui(cx);
            assert!(u.cards.is_empty() && u.saves.is_empty());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Coordinator item 3, driven through `play` itself: a released client's audio never starts, and its video is never
    /// written for (or opened in) the system player.
    #[gpui::test]
    fn play_starts_nothing_after_a_release_mid_open(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-t28-play-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let audio = card_key();
        let video = CardKey {
            index: 1,
            ..card_key()
        };
        let (tx_a, rx_a) = answer();
        let (tx_v, rx_v) = answer();
        cx.update(|cx| {
            play_from(
                audio,
                false,
                "audio/wav".into(),
                Some(dir.clone()),
                rx_a,
                cx,
            );
            play_from(
                video,
                true,
                "video/webm".into(),
                Some(dir.clone()),
                rx_v,
                cx,
            );
            forget_owner(7, cx);
        });
        tx_a.send(Ok(opened(wav(), "a.wav", "audio/wav"))).ok();
        tx_v.send(Ok(opened(
            vec![0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0],
            "v.webm",
            "video/webm",
        )))
        .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            let u = ui(cx);
            assert!(
                u.players.is_empty(),
                "no player is live: the audio never started"
            );
            assert!(u.media_owners.is_empty());
        });
        let left = media::open_dir(&dir);
        let files = std::fs::read_dir(&left).map_or(0, |d| d.count());
        assert_eq!(files, 0, "no video file is left for the system player");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Coordinator item 1: an older open's completion never lands on a newer open of the same entry (each open has its
    /// own generation, not the client's tag).
    #[gpui::test]
    fn an_older_open_never_lands_on_a_newer_one(cx: &mut gpui::TestAppContext) {
        let (old_tx, old_rx) = answer();
        cx.update(|cx| ensure_image_from(image_key(), old_rx, cx));
        // Released and opened again by the same client number (as a new open would): the new open waits.
        cx.update(|cx| forget_owner(7, cx));
        let (new_tx, new_rx) = answer();
        cx.update(|cx| ensure_image_from(image_key(), new_rx, cx));
        old_tx
            .send(Ok(opened(b"not a picture".to_vec(), "x", "image/png")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(
                matches!(ui(cx).images.get(&image_key()), Some(Slot::Loading)),
                "the old open's failure did not land on the new one"
            );
        });
        new_tx.send(Ok(opened(png(), "a.png", "image/png"))).ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(
                ui(cx).images.get(&image_key()),
                Some(Slot::Ready(_))
            ))
        });
    }

    /// Coordinator item 2: two saves of one card in flight at once each write the path their own dialog chose.
    #[gpui::test]
    fn two_saves_of_one_card_each_write_their_path(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-t28-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx1, rx1) = answer();
        let (tx2, rx2) = answer();
        cx.update(|cx| save_from(card_key(), "a.txt", move || rx1, dir.clone(), cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(dir.join("first.txt")));
        cx.run_until_parked();
        cx.update(|cx| save_from(card_key(), "a.txt", move || rx2, dir.clone(), cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path(), "the second save asks too");
        cx.simulate_new_path_selection(|_| Some(dir.join("second.txt")));
        cx.run_until_parked();
        tx2.send(Ok(opened(b"two".to_vec(), "a.txt", "text/plain")))
            .ok();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(
                matches!(ui(cx).cards.get(&card_key()), Some(CardStatus::Loading)),
                "the first save is still in flight"
            );
        });
        tx1.send(Ok(opened(b"one".to_vec(), "a.txt", "text/plain")))
            .ok();
        cx.run_until_parked();
        assert_eq!(std::fs::read(dir.join("first.txt")).unwrap(), b"one");
        assert_eq!(std::fs::read(dir.join("second.txt")).unwrap(), b"two");
        cx.update(|cx| {
            let u = ui(cx);
            assert!(u.cards.is_empty() && u.saves.is_empty(), "both saves done");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fix round 1: a video left for the system player is wiped when the instance opens and when the app quits, not
    /// on a composer's first draw; drawing the composer never wipes.
    #[gpui::test]
    fn plaintext_videos_go_at_instance_open_and_at_quit(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("dilla-t12-life-{}", std::process::id()));
        let left = media::open_dir(&dir);
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("a.mp4"), b"x").unwrap();
        cx.update(|cx| instance_opened(&dir, cx));
        assert!(!left.exists(), "wiped at open");
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("b.mp4"), b"x").unwrap();
        let w = cx.add_window(|_, _| Blank);
        w.update(cx, |_, w, cx| track(w, None, None, cx)).unwrap();
        assert!(left.exists(), "a composer's draw never wipes");
        cx.update(on_quit);
        assert!(!left.exists(), "wiped at quit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Integration-1 follow-up 1: with two instances open, the played videos of both are wiped at quit, not only the
    /// last-opened one's.
    #[gpui::test]
    fn every_open_instance_s_videos_go_at_quit(cx: &mut gpui::TestAppContext) {
        let base = std::env::temp_dir().join(format!("dilla-t12-multi-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        cx.update(|cx| instance_opened(&a, cx));
        cx.update(|cx| instance_opened(&b, cx));
        for d in [&a, &b] {
            let left = media::open_dir(d);
            std::fs::create_dir_all(&left).unwrap();
            std::fs::write(left.join("v.mp4"), b"x").unwrap();
        }
        cx.update(on_quit);
        assert!(
            !media::open_dir(&a).exists(),
            "the first instance's video is wiped too"
        );
        assert!(
            !media::open_dir(&b).exists(),
            "the last instance's video is wiped"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    /// Integration-1 follow-up 2: what a paste, a drop or a pick goes to is the window's own composer target, never the
    /// last-drawn window's: window A drawn first and B last, A's paste still goes to A's channel.
    #[gpui::test]
    fn each_window_attaches_to_its_own_channel(cx: &mut gpui::TestAppContext) {
        let (one, two) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let a = cx.add_window(|_, _| Blank);
        let b = cx.add_window(|_, _| Blank);
        a.update(cx, |_, w, cx| track(w, None, Some(one), cx))
            .unwrap();
        b.update(cx, |_, w, cx| track(w, None, Some(two), cx))
            .unwrap();
        let in_a = a.update(cx, |_, w, cx| target(w, cx).channel).unwrap();
        let in_b = b.update(cx, |_, w, cx| target(w, cx).channel).unwrap();
        assert_eq!(in_a, Some(one), "A's paste goes to A's channel");
        assert_eq!(in_b, Some(two));
        // A window that is gone lets its target (and the client it holds) go.
        cx.update(|cx| {
            a.update(cx, |_, w, _| w.remove_window()).unwrap();
        });
        cx.run_until_parked();
        b.update(cx, |_, w, cx| track(w, None, Some(two), cx))
            .unwrap();
        let kept = cx.update(|cx| ui(cx).targets.len());
        assert_eq!(kept, 1, "a closed window's target is pruned");
    }

    /// A 1x1 GIF89a of two frames (black, then white), 100ms each.
    const TWO_FRAMES: &[u8] = &[
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x21, 0xf9, 0x04,
        0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x02, 0x02, 0x4c, 0x01, 0x00, 0x3b,
    ];

    /// The GIF picker's decoded previews leave GPUI's asset cache and the atlas when it closes (Escape, a second press,
    /// a pick); they would otherwise stay for the app's life.
    #[gpui::test]
    fn closing_the_picker_releases_its_previews(cx: &mut gpui::TestAppContext) {
        let open = |cx: &mut gpui::TestAppContext| {
            let preview = picture(TWO_FRAMES).expect("a GIF");
            let w = cx.add_window(|_, _| Blank);
            let decoded = w
                .update(cx, |_, w, cx| {
                    ui(cx).gif = Some(GifState {
                        previews: HashMap::from([("a".to_owned(), preview.clone())]),
                        ..GifState::default()
                    });
                    preview.clone().get_render_image(w, cx)
                })
                .unwrap();
            assert!(decoded.is_none(), "it decodes in the background");
            cx.run_until_parked();
            let decoded = w
                .update(cx, |_, w, cx| preview.clone().get_render_image(w, cx))
                .unwrap();
            assert!(decoded.is_some(), "decoded");
            preview
        };
        let preview = open(cx);
        assert!(cx.update(close_gifs), "it was open");
        cx.run_until_parked();
        assert!(cx.read(|cx| !preview.is_asset_cached(cx)), "released");
        assert!(cx.read(|cx| cx.global::<AttachmentsUi>().gif.is_none()));
        assert!(!cx.update(close_gifs), "none is open");
    }

    /// Attachments.tsx's play window: a posted GIF plays while at least half visible and for five minutes from its
    /// first play; after that it shows its still.
    #[test]
    fn a_posted_gif_plays_while_half_visible_for_five_minutes() {
        let t0 = Instant::now();
        let unseen = GifPlay::default();
        assert!(!unseen.may_play(t0), "not yet measured visible");
        let seen = GifPlay {
            visible: true,
            since: None,
        };
        assert!(seen.may_play(t0), "visible, never played");
        let playing = GifPlay {
            since: Some(t0),
            ..seen
        };
        assert!(playing.may_play(t0 + GIF_PLAY - Duration::from_millis(1)));
        assert!(
            !playing.may_play(t0 + GIF_PLAY),
            "five minutes on: the still"
        );
        assert!(
            !GifPlay {
                visible: false,
                ..playing
            }
            .may_play(t0),
            "scrolled away"
        );
    }

    #[test]
    fn sizes_read_as_shell_model_ts_formats_them() {
        assert_eq!(format_size(39), "39 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(48 * 1024), "48 KB");
        assert_eq!(format_size(192_512), "188 KB");
        assert_eq!(format_size(26_214_400), "25 MB");
        assert_eq!(format_size(1_572_864), "1.5 MB");
    }

    #[test]
    fn a_decompression_bomb_is_never_handed_to_gpui() {
        let mut bomb = b"GIF89a\xff\xff\xff\xff\x00\x00\x00".to_vec();
        bomb.extend_from_slice(&[
            0x2c, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0x02, 0x02, 0x4c, 0x01, 0x00, 0x3b,
        ]);
        assert!(
            picture(&bomb).is_none(),
            "the card keeps its still or its neutral box"
        );
        let ok = b"GIF89a\x01\x00\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x4c\x01\x00\x3b";
        assert!(picture(ok).is_some());
    }

    #[test]
    fn only_the_four_inline_types_are_pictures() {
        assert_eq!(
            image_format(b"\x89PNG\r\n\x1a\n...."),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            image_format(&[0xff, 0xd8, 0xff, 0xe0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            image_format(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
        assert_eq!(image_format(b"GIF89a"), Some(ImageFormat::Gif));
        assert_eq!(image_format(b"<svg xmlns="), None);
    }
}
