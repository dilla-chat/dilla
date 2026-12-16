//! The screen-share picker (GPUI parity plan Package 2; beta.5 `screen-capture.ts` `pick`, the packages/ui
//! `ScreenSourcePicker` it drew): Share in a call opens it over the window, it lists the screens and windows with a
//! thumbnail each (refreshed every 2 s, beta.5 `PICKER_REFRESH_MS`), and the person's choice starts the share of that
//! source. Cancel, Escape, the scrim, the 2-minute deadline (`PICKER_DEADLINE_MS`) or the window going away share
//! nothing. KDE Plasma on Wayland draws this same picker too (KDE share picker plan, D22), listing and capturing through
//! KWin's own window list and screencast, so a shared window brings its sound (D21). Elsewhere on Wayland (GNOME, a
//! sandboxed Dilla, an older KWin without the installed package's `.desktop` file) there is no picker: the system
//! portal's own dialog chooses (`dilla_media::sources::desktop::portal`), and is not remembered.
//! macOS draws this same picker since GPUI gaps Task 45 (D22), listing through ScreenCaptureKit: the first open in a
//! process asks for Screen Recording, and without it the picker's empty state says how to allow it.
//!
//! Jonas 2026-12-16 ("If the app has sound it should share it"): the picker asks nothing about sound. A shared window
//! brings its application's sound, a whole screen every application's but Dilla's (`voice::share_source`); the live
//! share's own menu can still pick another application or No sound.
//!
//! Security boundary (beta.5): the picker opens only from a press on the focused window ([`open`] refuses otherwise);
//! a choice is checked against the sources of the latest enumeration (a window that closed since is refused), and it
//! goes to the media session of the window that opened the picker, never another's.

pub mod apps;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dilla_desktop_ui::components::share_picker::TileKind;
use dilla_media::ShareOptions;
#[cfg(feature = "test-hooks")]
use dilla_media::app_audio::AppSource;
use dilla_media::sources::desktop::{self, DesktopSource, SourceKind};
use gpui::{App, Global, RenderImage, SharedString, Window, WindowId};

pub use view::overlay;

/// beta.5 `PICKER_REFRESH_MS`.
pub const REFRESH: Duration = Duration::from_secs(2);
/// Share flow Task 1: a refresh takes a new thumbnail only of a source whose thumbnail is at least this old.
pub const STALE: Duration = Duration::from_secs(2);
/// beta.5 `PICKER_DEADLINE_MS`.
pub const DEADLINE: Duration = Duration::from_secs(120);
/// beta.5 `THUMBNAIL`.
pub const THUMB_W: u32 = 320;
pub const THUMB_H: u32 = 180;
/// beta.5 `PICKER_SOURCES`: at most this many tiles.
pub const MAX_SOURCES: usize = 64;

/// One enumerated source: what it is, and its thumbnail as packed RGBA (`None`: it gave no frame).
#[derive(Clone)]
pub struct Found {
    pub source: DesktopSource,
    pub thumbnail: Option<dilla_media::Frame>,
}

/// One enumeration: the tiles and whether the system refused (macOS without Screen Recording).
#[derive(Clone, Default)]
pub struct Listing {
    pub found: Vec<Found>,
    pub denied: bool,
}

impl From<Vec<Found>> for Listing {
    fn from(found: Vec<Found>) -> Self {
        Self {
            found,
            denied: false,
        }
    }
}

/// Set when the picker that started a listing closes (a pick, Cancel, Escape, the deadline, its window going): the
/// listing then takes no further thumbnail (review I2: no stream outlives the picker but the chosen one).
pub type Cancel = Arc<AtomicBool>;

/// Lists the sources the picker offers (the tests' fake), told when to stop.
pub type Lister = Arc<dyn Fn(Cancel) -> Listing + Send + Sync>;

/// Whether a listing takes a new thumbnail of a source.
pub type Wants = Arc<dyn Fn(&DesktopSource) -> bool + Send + Sync>;

/// One listing the picker asks for.
pub struct Round {
    /// Set when the picker goes: no further thumbnail is taken.
    pub cancel: Cancel,
    /// The open tab's kind: its sources' thumbnails are taken first.
    pub first: SourceKind,
    /// Whether a source gets a new thumbnail this time.
    pub wants: Wants,
    landed: tokio::sync::mpsc::UnboundedSender<Found>,
}

impl Round {
    /// Hands one thumbnail to the picker as soon as it is taken.
    pub fn landed(&self, found: Found) {
        let _ = self.landed.send(found);
    }
}

/// Lists the sources the picker offers, one [`Round`] at a time (the real one: [`enumerate`]; the tests' fakes).
pub type RoundLister = Arc<dyn Fn(Round) -> Listing + Send + Sync>;

/// Every screen, then every window, with a 320 x 180 thumbnail of each source `round` wants, its open tab's first, each
/// handed to the picker as it is taken; at most [`MAX_SOURCES`] (`desktop::snapshot_until`), stopping at its cancel.
/// Blocking: the refresh loop runs it on its own thread.
pub fn enumerate(round: &Round) -> Listing {
    let snapshot = desktop::snapshot_until(
        MAX_SOURCES,
        THUMB_W,
        THUMB_H,
        &desktop::Wanted {
            first: round.first,
            take: &*round.wants,
        },
        &|| round.cancel.load(Ordering::Acquire),
        &mut |source, frame| {
            round.landed(Found {
                source: source.clone(),
                thumbnail: Some(frame.clone()),
            })
        },
    );
    listing(snapshot)
}

fn listing(snapshot: desktop::Snapshot) -> Listing {
    Listing {
        found: snapshot
            .sources
            .into_iter()
            .map(|(source, thumbnail)| Found { source, thumbnail })
            .collect(),
        denied: snapshot.denied,
    }
}

/// A tile: its stable key (the kind and the capturer's id) and what it shows.
#[derive(Clone)]
pub struct Tile {
    pub key: SharedString,
    pub source: DesktopSource,
    pub image: Option<Arc<RenderImage>>,
    /// When `image` was taken (the executor's clock); `None` without one.
    pub taken: Option<Instant>,
}

pub fn key_of(source: &DesktopSource) -> SharedString {
    let kind = match source.kind {
        SourceKind::Screen => "screen",
        SourceKind::Window => "window",
    };
    format!("{kind}:{}", source.id).into()
}

/// One window's open picker.
pub struct Picker {
    pub tab: TileKind,
    pub selected: Option<SharedString>,
    /// The latest enumeration; `None` until the first one lands.
    pub tiles: Option<Vec<Tile>>,
    /// The latest enumeration was refused by the system (macOS without Screen Recording): the empty state says how to
    /// allow it.
    pub denied: bool,
    /// The stream quality the share starts at.
    pub options: ShareOptions,
    /// How many listings have finished.
    pub listings: u64,
    opened: Instant,
    generation: u64,
    enumerating: bool,
    /// Its listings' stop: set when the picker goes ([`Drop`]), whichever way it goes.
    cancel: Cancel,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// Every window's open picker, and where the sources come from.
#[derive(Default)]
pub struct SharePickers {
    open: HashMap<WindowId, Picker>,
    next: u64,
    lister: Option<TestLister>,
    /// Tests: the system portal chooses, as on GNOME ([`set_portal`]).
    #[cfg(feature = "test-hooks")]
    portal: bool,
}

impl Global for SharePickers {}

/// The tests' source list (the real [`enumerate`] otherwise). With one set the picker is used even under a Wayland
/// session (the tests' list stands in for the portal's choice). It runs on the executor (deterministic) and hands its
/// thumbnails over only when it returns; a test of thumbnails landing one by one uses [`set_round_lister`].
pub fn set_lister(lister: Lister, cx: &mut App) {
    cx.default_global::<SharePickers>().lister = Some(TestLister {
        list: Arc::new(move |round: Round| lister(round.cancel)),
        threaded: false,
    });
}

/// [`set_lister`] with a lister that sees each [`Round`]: what it should take, and where a thumbnail goes as it lands.
/// It runs on its own thread, as the real listing does (a test with one allows the executor to park).
pub fn set_round_lister(lister: RoundLister, cx: &mut App) {
    cx.default_global::<SharePickers>().lister = Some(TestLister {
        list: lister,
        threaded: true,
    });
}

/// The tests' lister, and whether it runs on its own thread (as the real one does) or on the executor.
#[derive(Clone)]
struct TestLister {
    list: RoundLister,
    threaded: bool,
}

/// Whether the system portal chooses the source instead of the picker (Linux on Wayland without KWin's protocols, and
/// no test list).
pub fn portal(cx: &App) -> bool {
    let pickers = cx.try_global::<SharePickers>();
    #[cfg(feature = "test-hooks")]
    if pickers.is_some_and(|p| p.portal) {
        return true;
    }
    pickers.is_none_or(|p| p.lister.is_none()) && desktop::portal()
}

/// Tests: the system portal chooses the source (GNOME and the other non-KDE Wayland desktops), whatever the session.
#[cfg(feature = "test-hooks")]
pub fn set_portal(on: bool, cx: &mut App) {
    cx.default_global::<SharePickers>().portal = on;
}

/// The stop of `window`'s open picker's listings (tests: a pick or a cancel sets it).
pub fn listing_cancel(window: WindowId, cx: &App) -> Option<Cancel> {
    picker_of(window, cx).map(|p| p.cancel.clone())
}

pub fn picker_of(window: WindowId, cx: &App) -> Option<&Picker> {
    cx.try_global::<SharePickers>()?.open.get(&window)
}

pub fn is_open(window: WindowId, cx: &App) -> bool {
    picker_of(window, cx).is_some()
}

/// Opens the picker over `window`, for a share at `options`: only while the window is the focused one (a press on it
/// came first). False when it did not open.
pub fn open(options: ShareOptions, window: &mut Window, cx: &mut App) -> bool {
    if !window.is_window_active() {
        return false;
    }
    let id = window.window_handle().window_id();
    let pickers = cx.default_global::<SharePickers>();
    if pickers.open.contains_key(&id) {
        return true;
    }
    pickers.next += 1;
    let generation = pickers.next;
    pickers.open.insert(
        id,
        Picker {
            // Windows first (Jonas 2026-11-29): the picker opens on its first tab.
            tab: TileKind::Window,
            selected: None,
            tiles: None,
            denied: false,
            options,
            listings: 0,
            opened: Instant::now(),
            generation,
            enumerating: false,
            cancel: Cancel::default(),
        },
    );
    refresh_loop(id, generation, cx);
    window.refresh();
    true
}

/// Closes `window`'s picker, sharing nothing.
pub fn cancel(window: WindowId, cx: &mut App) {
    close(window, cx);
    refresh(window, cx);
}

/// Takes `window`'s picker away and lets its thumbnails go from the window's image cache.
fn close(window: WindowId, cx: &mut App) -> Option<Picker> {
    if !cx.has_global::<SharePickers>() {
        return None;
    }
    let mut picker = cx.global_mut::<SharePickers>().open.remove(&window)?;
    drop_images(window, picker.tiles.take().unwrap_or_default(), cx);
    Some(picker)
}

fn drop_images(window: WindowId, tiles: Vec<Tile>, cx: &mut App) {
    drop_image_list(
        window,
        tiles.into_iter().filter_map(|t| t.image).collect(),
        cx,
    );
}

fn drop_image_list(window: WindowId, images: Vec<Arc<RenderImage>>, cx: &mut App) {
    if images.is_empty() {
        return;
    }
    if let Some(handle) = cx.windows().into_iter().find(|w| w.window_id() == window) {
        let _ = handle.update(cx, |_, window, cx| {
            for image in images {
                cx.drop_image(image, Some(window));
            }
        });
    }
}

/// The person chose `key`: the picker closes and, when `key` is one of the latest enumeration's sources, that source's
/// share starts in `window`'s own call, bringing its own sound (Jonas 2026-12-16: nothing is asked). A key the latest
/// enumeration does not hold (its window closed) is refused and the picker stays.
pub fn share(window: WindowId, key: &SharedString, cx: &mut App) -> bool {
    let Some(picker) = picker_of(window, cx) else {
        return false;
    };
    let Some(source) = picker
        .tiles
        .iter()
        .flatten()
        .find(|t| &t.key == key)
        .map(|t| t.source.clone())
    else {
        return false;
    };
    let options = picker.options;
    close(window, cx);
    crate::screens::voice::share_source(window, source, options, None, cx);
    refresh(window, cx);
    true
}

/// The selected tile of `window`'s picker, when the open tab shows it.
fn selected_tile(window: WindowId, cx: &App) -> Option<&Tile> {
    let p = picker_of(window, cx)?;
    let key = p.selected.as_ref()?;
    p.tiles
        .iter()
        .flatten()
        .find(|t| &t.key == key && tab_of(t.source.kind) == p.tab)
}

fn tab_of(kind: SourceKind) -> TileKind {
    match kind {
        SourceKind::Screen => TileKind::Screen,
        SourceKind::Window => TileKind::Window,
    }
}

/// Whether Share would start the selected tile's share now (what the Share button's state says; tests): a tile is
/// selected, nothing else is asked.
#[cfg(feature = "test-hooks")]
pub fn can_share(window: WindowId, cx: &App) -> bool {
    selected_tile(window, cx).is_some()
}

pub fn select(window: WindowId, key: SharedString, cx: &mut App) {
    if let Some(p) = cx
        .try_global::<SharePickers>()
        .and_then(|p| p.open.get(&window))
        && p.selected.as_ref() != Some(&key)
    {
        if let Some(p) = cx.global_mut::<SharePickers>().open.get_mut(&window) {
            p.selected = Some(key);
        }
        refresh(window, cx);
    }
}

pub fn set_tab(window: WindowId, tab: TileKind, cx: &mut App) {
    if let Some(p) = cx.default_global::<SharePickers>().open.get_mut(&window)
        && p.tab != tab
    {
        p.tab = tab;
        p.selected = None;
    }
    refresh(window, cx);
}

/// Automation (`share-sim <state>`, parity shots of #37): `window` shows the picker, or the portal's sound pre-step, in a
/// fixed state, with made-up screens, windows and playing applications and no listing behind it:
/// - `screen-quiet`: the Screens tab, the first screen selected (no sound row since 2026-12-16).
/// - `window`: the Windows tab, Valheim's window selected.
/// - `portal-apps`, `portal-chosen`, `portal-empty`, `portal-loading`: the portal's pre-step with three applications
///   (and Valheim chosen), with none, and while its list is read.
#[cfg(feature = "test-hooks")]
pub fn simulate(window: WindowId, what: &str, cx: &mut App) -> Result<(), String> {
    let app = |pid: u32, label: &str| AppSource {
        serial: u64::from(pid) * 10,
        pid,
        label: label.to_owned(),
    };
    let three = vec![
        app(4101, "Valheim"),
        app(4102, "Firefox"),
        app(4103, "Spotify"),
    ];
    if let Some((list, chosen)) = match what {
        "portal-apps" => Some((Some(three.clone()), None)),
        "portal-chosen" => Some((Some(three.clone()), Some(Some(three[0].clone())))),
        "portal-empty" => Some((Some(Vec::new()), None)),
        "portal-loading" => Some((None, None)),
        _ => None,
    } {
        apps::show_before_share(window, list, chosen, cx);
        refresh(window, cx);
        return Ok(());
    }
    let (tab, selected) = match what {
        "screen-quiet" => (TileKind::Screen, "screen:1"),
        "window" => (TileKind::Window, "window:11"),
        other => return Err(format!("unknown share-sim state {other}")),
    };
    let source = |kind, id, title: &str| DesktopSource {
        kind,
        id,
        title: title.to_owned(),
        owner: None,
    };
    let tiles = [
        source(SourceKind::Screen, 1, "Built-in display"),
        source(SourceKind::Screen, 2, "DELL U2720Q"),
        source(SourceKind::Window, 11, "Valheim"),
        source(SourceKind::Window, 12, "Firefox — dilla.chat"),
        source(SourceKind::Window, 13, "Terminal"),
    ]
    .into_iter()
    .map(|source| Tile {
        key: key_of(&source),
        source,
        image: None,
        taken: None,
    })
    .collect();
    let pickers = cx.default_global::<SharePickers>();
    pickers.next += 1;
    let generation = pickers.next;
    pickers.open.insert(
        window,
        Picker {
            tab,
            selected: Some(selected.into()),
            tiles: Some(tiles),
            denied: false,
            options: ShareOptions::default(),
            listings: 0,
            opened: Instant::now(),
            generation,
            enumerating: false,
            cancel: Cancel::default(),
        },
    );
    refresh(window, cx);
    Ok(())
}

/// A window that closes takes its picker with it.
pub fn forget(window: WindowId, cx: &mut App) {
    if cx.has_global::<SharePickers>() {
        cx.global_mut::<SharePickers>().open.remove(&window);
    }
}

/// Whether a picker refresh is running for `window` (tests).
pub fn enumerated(window: WindowId, cx: &App) -> bool {
    picker_of(window, cx).is_some_and(|p| p.tiles.is_some())
}

pub(crate) fn refresh(window: WindowId, cx: &mut App) {
    if let Some(handle) = cx.windows().into_iter().find(|w| w.window_id() == window) {
        let _ = handle.update(cx, |_, window, _| window.refresh());
    }
}

/// Enumerates on its own thread now and every [`REFRESH`] while this picker (`generation`) is open, one enumeration at
/// a time; past [`DEADLINE`], or when its window is gone, the picker closes. Before the first real enumeration (no test
/// list) it asks for what listing needs (macOS: Screen Recording, once per process), off the UI thread too: the open
/// was the person's press on the focused window.
///
/// Share flow Task 1 (KDE: one KWin stream per thumbnail, about 6 s for all): each thumbnail shows as soon as it is
/// taken ([`Round::landed`]), the open tab's first; a tile keeps its last thumbnail until a newer one comes or its source
/// goes; and after the first listing a refresh takes only the open tab's sources whose thumbnail is [`STALE`].
fn refresh_loop(window: WindowId, generation: u64, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut first = true;
        loop {
            let lister = cx.update(|cx| {
                let alive = cx.windows().iter().any(|w| w.window_id() == window);
                let now = cx.background_executor().now();
                let pickers = cx.default_global::<SharePickers>();
                let current = pickers
                    .open
                    .get(&window)
                    .is_some_and(|p| p.generation == generation);
                if !current {
                    return None;
                }
                let over = pickers
                    .open
                    .get(&window)
                    .is_some_and(|p| p.opened.elapsed() >= DEADLINE);
                if !alive || over {
                    if alive {
                        close(window, cx);
                    } else {
                        pickers.open.remove(&window);
                    }
                    return None;
                }
                let lister = pickers.lister.clone();
                let p = pickers.open.get_mut(&window)?;
                if p.enumerating {
                    return Some(None);
                }
                p.enumerating = true;
                let (first, wants) = wanted(p, now);
                Some(Some((lister, p.cancel.clone(), first, wants, now)))
            });
            match lister {
                None => {
                    cx.update(|cx| refresh(window, cx));
                    return;
                }
                Some(Some((lister, cancel, kind, wants, round_at))) => {
                    let ask = std::mem::take(&mut first);
                    // Review m7: where thumbnails are slow (KDE: one KWin stream each), the first open shows the
                    // tiles by name at once and each thumbnail as it is taken.
                    if ask && lister.is_none() {
                        let quick = cx
                            .background_executor()
                            .spawn(async move { desktop::quick_titles(MAX_SOURCES) })
                            .await;
                        if let Some(quick) = quick {
                            cx.update(|cx| first_names(window, generation, listing(quick), cx));
                        }
                    }
                    let started = Instant::now();
                    let (sink, mut landed) = tokio::sync::mpsc::unbounded_channel();
                    let (done, finished) = tokio::sync::oneshot::channel();
                    let round = Round {
                        cancel,
                        first: kind,
                        wants,
                        landed: sink,
                    };
                    // The round (and with it the thumbnails' channel) goes when the listing returns.
                    let threaded = lister.as_ref().is_none_or(|l| l.threaded);
                    let run = move || {
                        let listing = match lister {
                            Some(l) => (l.list)(round),
                            None => {
                                if ask {
                                    desktop::request_access();
                                }
                                let listing = enumerate(&round);
                                drop(round);
                                listing
                            }
                        };
                        let _ = done.send(listing);
                    };
                    if threaded {
                        // Its own thread, so each thumbnail reaches the picker while the next one is taken.
                        let spawned = std::thread::Builder::new()
                            .name("dilla-share-list".into())
                            .spawn(run);
                        if spawned.is_err() {
                            log::warn!("share picker: no thread for the listing");
                        }
                    } else {
                        // A plain list (the tests' [`set_lister`]) lands no thumbnail early: the executor runs it.
                        cx.background_executor()
                            .spawn(async move { run() })
                            .detach();
                    }
                    while let Some(found) = landed.recv().await {
                        cx.update(|cx| land(window, generation, found, cx));
                    }
                    match finished.await {
                        Ok(listing) => cx.update(|cx| {
                            merge(window, generation, listing, (round_at, started), cx)
                        }),
                        // The listing never finished (its thread did not start, or it panicked): the tiles stay as
                        // they are, and the next refresh lists again.
                        Err(_) => cx.update(|cx| {
                            log::warn!("share picker: a listing ended without a result");
                            if let Some(p) = cx
                                .default_global::<SharePickers>()
                                .open
                                .get_mut(&window)
                                .filter(|p| p.generation == generation)
                            {
                                p.enumerating = false;
                            }
                        }),
                    }
                }
                Some(None) => {}
            }
            cx.background_executor().timer(REFRESH).await;
        }
    })
    .detach();
}

/// What the next listing of `p` takes, at `now` (the executor's clock): the open tab's sources first; on the first
/// listing every source, after it only the open tab's sources without a thumbnail or with one [`STALE`].
fn wanted(p: &Picker, now: Instant) -> (SourceKind, Wants) {
    let first = match p.tab {
        TileKind::Screen => SourceKind::Screen,
        TileKind::Window => SourceKind::Window,
    };
    let only = (p.listings > 0).then_some(first);
    let fresh: HashSet<SharedString> = p
        .tiles
        .iter()
        .flatten()
        .filter(|t| {
            t.image.is_some()
                && t.taken
                    .is_some_and(|at| now.saturating_duration_since(at) < STALE)
        })
        .map(|t| t.key.clone())
        .collect();
    (
        first,
        Arc::new(move |s: &DesktopSource| {
            only.is_none_or(|k| s.kind == k) && !fresh.contains(&key_of(s))
        }),
    )
}

/// One thumbnail as it is taken: its tile (a new one when the listing names a source the picker has not shown yet)
/// shows it at once, and its previous thumbnail goes.
fn land(window: WindowId, generation: u64, found: Found, cx: &mut App) {
    if found.thumbnail.is_none() {
        return;
    }
    let now = cx.background_executor().now();
    let mut new = tile(found);
    new.taken = Some(now);
    let pickers = cx.default_global::<SharePickers>();
    let mut gone = Vec::new();
    match pickers.open.get_mut(&window) {
        Some(p) if p.generation == generation => {
            let tiles = p.tiles.get_or_insert_with(Vec::new);
            match tiles.iter_mut().find(|t| t.key == new.key) {
                Some(t) => {
                    gone.extend(t.image.take());
                    t.image = new.image;
                    t.taken = new.taken;
                }
                None => tiles.push(new),
            }
        }
        // The picker closed meanwhile: the thumbnail goes.
        _ => gone.extend(new.image),
    }
    drop_image_list(window, gone, cx);
    refresh(window, cx);
}

/// The listing is done (`round_at`: when it started, the executor's clock; `started`: the wall clock): its sources are
/// the picker's tiles from now on, in its order. A tile keeps its thumbnail when the listing has none for it (or only
/// the one that already landed); the tiles of the sources that went take their thumbnails with them.
fn merge(
    window: WindowId,
    generation: u64,
    listing: Listing,
    (round_at, started): (Instant, Instant),
    cx: &mut App,
) {
    let now = cx.background_executor().now();
    let pickers = cx.default_global::<SharePickers>();
    let Some(p) = pickers
        .open
        .get_mut(&window)
        .filter(|p| p.generation == generation)
    else {
        return;
    };
    p.enumerating = false;
    p.listings += 1;
    p.denied = listing.denied;
    let mut before: HashMap<SharedString, Tile> = p
        .tiles
        .take()
        .unwrap_or_default()
        .into_iter()
        .map(|t| (t.key.clone(), t))
        .collect();
    let mut gone = Vec::new();
    let tiles: Vec<Tile> = listing
        .found
        .into_iter()
        .map(|found| match before.remove(&key_of(&found.source)) {
            Some(mut t) => {
                let landed_now = t.taken.is_some_and(|at| at >= round_at);
                if found.thumbnail.is_some() && !landed_now {
                    let new = tile(found);
                    gone.extend(t.image.take());
                    t.image = new.image;
                    t.taken = Some(now);
                    t.source = new.source;
                } else {
                    t.source = found.source;
                }
                t
            }
            None => {
                let mut t = tile(found);
                t.taken = t.image.is_some().then_some(now);
                t
            }
        })
        .collect();
    gone.extend(before.into_values().filter_map(|t| t.image));
    // A refresh that dropped the chosen source (its window closed) drops the selection.
    if p.selected
        .as_ref()
        .is_some_and(|k| !tiles.iter().any(|t| &t.key == k))
    {
        p.selected = None;
    }
    log::info!(
        "share picker: {} sources, {} thumbnails, {} ms",
        tiles.len(),
        tiles.iter().filter(|t| t.image.is_some()).count(),
        started.elapsed().as_millis()
    );
    p.tiles = Some(tiles);
    drop_image_list(window, gone, cx);
    refresh(window, cx);
}

/// The quick listing's tiles (names, no thumbnails), shown only while the picker (`generation`) has no listing yet.
fn first_names(window: WindowId, generation: u64, quick: Listing, cx: &mut App) {
    let pickers = cx.default_global::<SharePickers>();
    if let Some(p) = pickers.open.get_mut(&window)
        && p.generation == generation
        && p.tiles.is_none()
    {
        p.tiles = Some(quick.found.into_iter().map(tile).collect());
        refresh(window, cx);
    }
}

fn tile(found: Found) -> Tile {
    let image = found.thumbnail.and_then(|f| {
        // GPUI draws BGRA.
        let mut bgra = f.to_rgba();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        image::RgbaImage::from_raw(f.width, f.height, bgra)
            .map(|buf| Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
    });
    Tile {
        key: key_of(&found.source),
        source: found.source,
        image,
        taken: None,
    }
}
