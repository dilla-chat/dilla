//! The window's video layer (smooth video fix round 2, Jonas 2026-12-16: "only the video redraws").
//!
//! In gpui a view that is notified marks every view above it dirty, so a picture drawn inside the shell redraws the
//! shell, the panel it sits in and its siblings' renders on every frame. The call's pictures are therefore drawn by one
//! view outside the shell: [`VideoLayer`], the last child of the window's root ([`crate::app::AppView`]), over the shell
//! (which the root draws cached). A stage or DM call tile leaves a [`slot`] where its picture goes: the slot notes its
//! box (and its clip) as the shell lays it out, and the layer draws the stream's newest picture there, with the very
//! element the tile would have drawn. A frame notifies the layer alone ([`super::stage`]'s repaint loop): the root draws,
//! the shell and all of its panels are reused as they were.
//!
//! What sits over a picture in a tile (its caption, stat and tools) is drawn deferred, after the layer
//! ([`overlay`]). A picture or meter that sits in a deferred draw of the shell (the full-screen tile's view, "Your
//! share"'s thumbnail, a caption's speaking meter) is a late slot: the layer draws it in its late pass at that draw's
//! priority ([`late`]), a deferred draw it registers after the shell's, so it paints over that draw and under the ones
//! above it. The meter's animation frames then redraw the layer alone. A picture still out of the layer's reach is
//! drawn in place, and its stage redraws per frame ([`LayerState::unlayered`]). A window with no layer (a test's bare
//! view, a window that is not the app's) draws every picture in place. Each view of the shell leaves its slots anew each
//! time it draws ([`begin`]).
//!
//! What may be shown (security review of 5f581b912, the E2EE media gate): the layer is a child of the window only while
//! it draws the shell ([`child`]); another screen clears its pictures. Each prepaint checks every picture again against
//! the call's state ([`may_show`]: the call is up in that channel, its media are not hidden, and the device is this one or
//! a verified one in the room), and drops one that fails, with no frame needed. A state that takes a stream or the call
//! away drops its slots and its images at once ([`follow`]).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::state::{AppState, ChannelId};
use dilla_media::StreamKey;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Element, ElementId, EntityId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Point,
    Render, RenderImage, Style, Styled, Window, WindowId, div,
};

use super::wid;

/// Builds a tile's picture from a stream's image (the element the tile itself would draw).
pub type MakePicture = Rc<dyn Fn(Arc<RenderImage>, &App) -> AnyElement>;

/// Builds an element the layer draws and animates (a tile's speaking meter).
pub type MakeElement = Rc<dyn Fn(&App) -> AnyElement>;

/// The late passes' priorities (`deferred`): a slot drawn in one sits over what its own deferred draw painted (a
/// caption's meter, "Your share"'s thumbnail, the full-screen tile's picture) and under the draws above it.
pub mod late {
    /// A tile's caption (drawn over its picture at priority 0): its speaking meter.
    pub const METER: usize = 0;
    /// "Your share" (`your_share::popover`, priority 1): its thumbnail.
    pub const YOUR_SHARE: usize = 1;
    /// The full-screen tile's view.
    pub const FULL_SCREEN: usize = super::super::menu::layer::FULL_SCREEN_VIEW;
    /// Every late pass the layer draws.
    pub(super) const ALL: [usize; 3] = [METER, YOUR_SHARE, FULL_SCREEN];
}

/// What a slot draws.
#[derive(Clone)]
enum What {
    /// Stream `key`'s newest picture in `channel`'s call: shown only while it may be ([`may_show`]).
    Picture {
        key: StreamKey,
        channel: Option<ChannelId>,
        make: MakePicture,
    },
    /// An element of the layer's own (a speaking meter).
    Element(MakeElement),
}

/// One picture (or meter) a view of the shell left for the layer.
#[derive(Clone)]
struct Slot {
    /// The view that left it (it leaves its slots anew each time it draws, [`begin`]).
    owner: EntityId,
    /// Drawn in the late pass of this priority (over that deferred draw), or with the layer's own draw.
    late: Option<usize>,
    /// Left after its late pass's first pass had run (from a draw nested in one at that priority: the full-screen
    /// caption's meter): only the second pass draws it, also on the frames that redraw the layer alone, so it stays over
    /// what that nested draw paints (the caption's scrim).
    nested: bool,
    what: What,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
}

impl Slot {
    /// Whether it may be drawn with the call's state `voice` now.
    fn allowed(&self, voice: &AppState) -> bool {
        match &self.what {
            What::Picture { key, channel, .. } => may_show(voice, *channel, &key.device),
            What::Element(_) => true,
        }
    }

    /// Its element, laid out in its box and clip (none for a picture with no image).
    fn build(
        &self,
        images: &HashMap<StreamKey, Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(ContentMask<Pixels>, AnyElement)> {
        let inner = match &self.what {
            What::Picture { key, make, .. } => make(images.get(key)?.clone(), cx),
            What::Element(make) => make(cx),
        };
        let mut element = div()
            .w(self.bounds.size.width)
            .h(self.bounds.size.height)
            .child(inner)
            .into_any_element();
        window.with_content_mask(Some(self.mask), |window| {
            element.prepaint_as_root(
                self.bounds.origin,
                self.bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            )
        });
        Some((self.mask, element))
    }
}

/// A window's layer and the pictures it draws.
#[derive(Default)]
pub(super) struct LayerState {
    /// The window's layer view, while it has one.
    layer: Option<EntityId>,
    /// The window draws its layer (the shell is the screen, [`child`]).
    shown: bool,
    /// The layer prepainted in this frame: a slot laid out after it (in a deferred draw) is out of its reach.
    prepainted: bool,
    /// The pictures the shell's views left at their last draws (a view's go when it draws again, [`begin`]).
    slots: Vec<Slot>,
    /// The late slots drawn in this frame (a late pass draws, in a second pass, those left after it).
    late_drawn: Vec<usize>,
    /// The late passes whose first pass has run in this frame.
    late_first: Vec<usize>,
    /// The streams' images of this frame, once read.
    images: Option<HashMap<StreamKey, Arc<RenderImage>>>,
    /// A picture of the last draw was drawn in place (out of the layer's reach): its stage redraws per frame.
    pub(super) unlayered: bool,
    /// The streams the stage last drew a picture of (one that comes or goes redraws the stage once).
    pub(super) facts: Vec<StreamKey>,
    /// The screen shares (their devices) whose pictures this draw painted, every pass of it: what this device watches
    /// ([`super::watching`]), handed over at the layer's paint, once all of a frame's prepaints ran.
    painted: std::collections::BTreeSet<dilla_client::state::DeviceId>,
    /// How many times the layer drew (tests).
    renders: u64,
}

fn state(window: WindowId, cx: &mut App) -> &mut LayerState {
    crate::per_window::get_mut::<LayerState>(window, cx)
}

/// Whether `window` has a video layer: its tiles leave their pictures to it and draw what is over them deferred.
pub fn active(window: WindowId, cx: &App) -> bool {
    crate::per_window::get::<LayerState>(window, cx).is_some_and(|s| s.layer.is_some())
}

/// Whether `window` has a video layer that is not drawn now (another screen than the shell): a frame redraws nothing.
pub(super) fn hidden(window: WindowId, cx: &App) -> bool {
    crate::per_window::get::<LayerState>(window, cx).is_some_and(|s| s.layer.is_some() && !s.shown)
}

/// The layer of `window` while it draws a picture (and so is what a frame notifies), with whether the stage must redraw
/// per frame too.
pub(super) fn drawing(window: WindowId, cx: &App) -> Option<(EntityId, bool)> {
    let s = crate::per_window::get::<LayerState>(window, cx)?;
    let layer = s.layer?;
    (s.shown && !s.slots.is_empty()).then_some((layer, s.unlayered))
}

/// `window`'s stage facts as it last drew them.
pub(super) fn facts(window: WindowId, cx: &App) -> Vec<StreamKey> {
    crate::per_window::get::<LayerState>(window, cx)
        .map(|s| s.facts.clone())
        .unwrap_or_default()
}

pub(super) fn set_facts(window: WindowId, facts: Vec<StreamKey>, cx: &mut App) {
    state(window, cx).facts = facts;
}

/// View `owner` of `window` draws again: the slots of its last draw are gone (it leaves them anew).
pub fn begin(window: WindowId, owner: EntityId, cx: &mut App) {
    if crate::per_window::get::<LayerState>(window, cx).is_none() {
        return;
    }
    let s = state(window, cx);
    s.slots.retain(|slot| slot.owner != owner);
    s.unlayered = false;
}

/// Whether the picture of stream device `device` (hex) may be shown in `channel` now: the call is up there, its media
/// are not hidden (a pause or a block), and the device is this one or a remote one whose tile is `ok` (in the room, on
/// the roster and verified). Unverified frames are never shown (session.ts `show`).
pub(super) fn may_show(state: &AppState, channel: Option<ChannelId>, device: &str) -> bool {
    let Some(channel) = channel else {
        return false;
    };
    if state.voice.call.phase == CallPhase::Idle
        || state.voice.call.channel != Some(channel)
        || super::media_hidden(state, channel)
    {
        return false;
    }
    super::own_device(state).is_some_and(|d| d.hex() == device)
        || super::remote_tiles(state, channel)
            .iter()
            .any(|(_, d, s)| *s == super::TileState::Ok && d.hex() == device)
}

/// `window`'s voice state changed ([`super::sync`]): a picture that may no longer be shown goes now, its slot and its
/// image (the layer draws again without it).
pub(super) fn follow(window: WindowId, cx: &mut App) {
    let Some(ui) = super::ui_of(window, cx) else {
        return;
    };
    let voice = ui.state.clone();
    let call = voice.voice.call.channel;
    let mut gone = Vec::new();
    let ui = super::ui_mut(window, cx);
    ui.images.retain(|k, (_, image)| {
        let keep = may_show(&voice, call, &k.device);
        if !keep {
            gone.push(image.clone());
        }
        keep
    });
    let mut notify = None;
    if crate::per_window::get::<LayerState>(window, cx).is_some() {
        let s = state(window, cx);
        let before = s.slots.len();
        s.slots.retain(|slot| slot.allowed(&voice));
        if s.slots.len() != before {
            notify = s.layer;
        }
    }
    for image in gone {
        cx.drop_image(image, None);
    }
    if let Some(layer) = notify {
        cx.notify(layer);
    }
}

/// `window`'s layer draws again (what it draws with a picture changed: a simulated badge).
#[cfg(feature = "test-hooks")]
pub(super) fn redraw(window: WindowId, cx: &mut App) {
    if let Some(layer) = crate::per_window::get::<LayerState>(window, cx).and_then(|s| s.layer) {
        cx.notify(layer);
    }
}

/// The layer as the window's root draws it, told each draw whether the shell is in the tree (`shell`): over the shell
/// then; with another screen it is not drawn, the pictures it held are gone, and a frame redraws nothing.
pub fn child(
    layer: &gpui::Entity<VideoLayer>,
    shell: bool,
    window: WindowId,
    cx: &mut App,
) -> Option<AnyElement> {
    if crate::per_window::get::<LayerState>(window, cx).is_some() {
        state(window, cx).shown = shell;
    }
    if shell {
        return Some(layer.clone().into_any_element());
    }
    clear(window, cx);
    // Final fixes D1: another screen (Settings) paints no share, so this window watches none; the layer, not drawn, would
    // never say so itself.
    super::watching::hidden(window, cx);
    None
}

/// `window` draws no conversation: its layer holds no picture.
pub fn clear(window: WindowId, cx: &mut App) {
    if crate::per_window::get::<LayerState>(window, cx).is_some() {
        let s = state(window, cx);
        s.slots.clear();
        s.unlayered = false;
        s.facts.clear();
    }
}

/// How many pictures (and meters) `window`'s layer holds (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn slots(window: WindowId, cx: &App) -> usize {
    crate::per_window::get::<LayerState>(window, cx).map_or(0, |s| s.slots.len())
}

/// How many of `window`'s layer's slots are drawn late, at `priority` (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn late_slots(window: WindowId, priority: usize, cx: &App) -> usize {
    crate::per_window::get::<LayerState>(window, cx).map_or(0, |s| {
        s.slots
            .iter()
            .filter(|slot| slot.late == Some(priority))
            .count()
    })
}

/// How many stream images `window` keeps (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn images(window: WindowId, cx: &App) -> usize {
    super::ui_of(window, cx).map_or(0, |ui| ui.images.len())
}

/// How many times `window`'s layer drew (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn renders(window: WindowId, cx: &App) -> u64 {
    crate::per_window::get::<LayerState>(window, cx).map_or(0, |s| s.renders)
}

/// The views that left `window`'s layer a screen share's picture draw again (the stage, the DM call box, "Your share"):
/// what they say of a share changed. Whether there was one.
pub(super) fn notify_share_owners(window: WindowId, cx: &mut App) -> bool {
    let Some(s) = crate::per_window::get::<LayerState>(window, cx) else {
        return false;
    };
    let owners: std::collections::BTreeSet<EntityId> = s
        .slots
        .iter()
        .filter(|slot| {
            matches!(&slot.what, What::Picture { key, .. } if key.kind == dilla_media::ShareKind::Screen)
        })
        .map(|slot| slot.owner)
        .collect();
    for owner in &owners {
        cx.notify(*owner);
    }
    !owners.is_empty()
}

/// Seasonal effects: the visible box of each picture drawn (not a meter), with the priority it is drawn at (a late slot's,
/// else 0): no flake of the snow is drawn over it, unless something drawn over the picture is. A picture drawn in place (out
/// of the layer's reach) leaves no box.
fn note_pictures<'a>(window: WindowId, slots: impl Iterator<Item = &'a Slot>, cx: &mut App) {
    for slot in slots {
        if matches!(slot.what, What::Picture { .. }) {
            let visible = slot.bounds.intersect(&slot.mask.bounds);
            // An empty intersection gives a zero-size box at the clip's corner.
            if visible.size.width > gpui::Pixels::ZERO && visible.size.height > gpui::Pixels::ZERO {
                dilla_desktop_ui::ledge::picture(window, visible, slot.late.unwrap_or(0), cx);
            }
        }
    }
}

/// `window`'s layer painted these pictures in this draw: the screen shares among them are watched.
fn note_painted<'a>(window: WindowId, slots: impl Iterator<Item = &'a Slot>, cx: &mut App) {
    let s = state(window, cx);
    for slot in slots {
        if let What::Picture { key, .. } = &slot.what
            && key.kind == dilla_media::ShareKind::Screen
            && let Some(device) = super::watching::device_of(&key.device)
        {
            s.painted.insert(device);
        }
    }
}

/// The streams' images of `window` for this frame (read once per frame).
fn frame_images(window: &mut Window, cx: &mut App) -> HashMap<StreamKey, Arc<RenderImage>> {
    let w = wid(window);
    if let Some(images) = state(w, cx).images.clone() {
        return images;
    }
    let images = super::stage::layer_images(window, cx);
    state(w, cx).images = Some(images.clone());
    images
}

/// The window's video layer: the view a frame notifies.
pub struct VideoLayer {
    window: WindowId,
    /// While it draws a screen share's picture: the call's feed whose share badges it follows, and the task that redraws
    /// the layer when they change ([`super::share_badge_changes`]).
    badges: Option<(
        std::sync::Weak<super::frames::FrameFeed>,
        gpui::Task<()>,
        gpui::Task<()>,
    )>,
    /// Share quality badge Task 3: the window no longer presented (minimised, hidden) watches nothing.
    _visibility: gpui::Subscription,
}

impl VideoLayer {
    /// The layer of `window`: from now on its tiles leave their pictures to it.
    pub fn new(window: &Window, cx: &mut Context<Self>) -> VideoLayer {
        let w = wid(window);
        let id = cx.entity_id();
        let s = state(w, cx);
        s.layer = Some(id);
        s.shown = true;
        let visibility = window.observe_window_visibility(move |visibility, _, cx| {
            if !visibility.is_visible() {
                super::watching::hidden(w, cx);
            }
        });
        VideoLayer {
            window: w,
            badges: None,
            _visibility: visibility,
        }
    }

    /// Share quality badge Task 2: a share's badge is drawn with its picture, by this layer, so a badge change (once a
    /// second at most, never per frame) redraws the layer alone, not the shell. While the layer draws a screen share's
    /// picture it follows the badges of the call's feed (a new call's feed anew); with none, it lets go, and the feed's
    /// once-a-second measure stops with nobody observing.
    fn follow_badges(&mut self, cx: &mut Context<Self>) {
        let screens = state(self.window, cx).slots.iter().any(|slot| {
            matches!(&slot.what, What::Picture { key, .. } if key.kind == dilla_media::ShareKind::Screen)
        });
        let feed = super::ui_of(self.window, cx)
            .and_then(|ui| ui.feed())
            .filter(|_| screens);
        let Some(feed) = feed else {
            self.badges = None;
            return;
        };
        let same = self.badges.as_ref().is_some_and(|(followed, _, _)| {
            followed
                .upgrade()
                .is_some_and(|followed| Arc::ptr_eq(&followed, &feed))
        });
        if same {
            return;
        }
        let mut changes = feed.badge_changes();
        changes.mark_unchanged();
        let task = cx.spawn(async move |layer, cx| {
            while changes.changed().await.is_ok() {
                if layer.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        // Share quality badge Task 2 follow-up (Jonas 2026-12-16): a share that starts or stops reading lower changes its
        // tile's accessible name ("…, now 720p 30"), which the view that drew the tile says: that view draws again,
        // once per flip (a live value alone moves only the layer).
        let mut names = feed.name_changes();
        names.mark_unchanged();
        let window = self.window;
        let named = cx.spawn(async move |layer, cx| {
            while names.changed().await.is_ok() {
                let named = layer.update(cx, |_, cx| {
                    notify_share_owners(window, cx);
                });
                if named.is_err() {
                    return;
                }
            }
        });
        self.badges = Some((Arc::downgrade(&feed), task, named));
    }
}

impl Render for VideoLayer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_badges(cx);
        let s = state(self.window, cx);
        s.renders += 1;
        s.prepainted = false;
        s.late_drawn.clear();
        s.late_first.clear();
        s.images = None;
        s.painted.clear();
        LayerElement {
            window: self.window,
        }
    }
}

/// The layer's element: nothing of its own in the layout; at prepaint (after the shell's, which left the slots) it lays
/// each picture out in its slot's box and clip, and paints them over the shell. Its late passes are deferred draws at
/// [`late::ALL`]'s priorities, registered after the shell's own: each paints over the shell's draw of its priority.
struct LayerElement {
    window: WindowId,
}

impl IntoElement for LayerElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for LayerElement {
    type RequestLayoutState = ();
    type PrepaintState = Vec<(ContentMask<Pixels>, AnyElement)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let voice = super::ui_of(self.window, cx).map(|ui| ui.state.clone());
        let s = state(self.window, cx);
        s.prepainted = true;
        // Every picture is checked again against the state now: one that may no longer be shown goes, frame or not.
        match &voice {
            Some(voice) if s.shown => s.slots.retain(|slot| slot.allowed(voice)),
            _ => s.slots.clear(),
        }
        let shown = s.shown;
        let slots: Vec<Slot> = s
            .slots
            .iter()
            .filter(|slot| slot.late.is_none())
            .cloned()
            .collect();
        if shown {
            for priority in late::ALL {
                let mut pass = LatePass {
                    window: self.window,
                    priority,
                    second: false,
                }
                .into_any_element();
                // Laid out here, as `deferred`'s child is in the tree: it has no box of its own.
                pass.layout_as_root(
                    gpui::Size::default().map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                window.defer_draw(pass, Point::default(), priority, None);
            }
        }
        // Seasonal effects: this frame's picture boxes start here (the late passes add theirs).
        dilla_desktop_ui::ledge::pictures_begin(self.window, cx);
        if slots.is_empty() {
            return Vec::new();
        }
        let images = frame_images(window, cx);
        let built: Vec<_> = slots
            .iter()
            .filter_map(|slot| Some((slot, slot.build(&images, window, cx)?)))
            .collect();
        note_pictures(self.window, built.iter().map(|(slot, _)| *slot), cx);
        note_painted(self.window, built.iter().map(|(slot, _)| *slot), cx);
        built.into_iter().map(|(_, picture)| picture).collect()
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        pictures: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (mask, picture) in pictures.iter_mut() {
            window.with_content_mask(Some(*mask), |window| picture.paint(window, cx));
        }
        // Every prepaint of this draw (the late passes' too) ran before any paint: what was painted is whole now.
        let painted = state(self.window, cx).painted.clone();
        super::watching::observe(self.window, painted, window.is_visible(), cx);
    }
}

/// A late pass of the layer (a deferred draw at `priority`): the late slots of that priority, over what the shell drew
/// deferred at it. Its first pass draws the slots left so far; a slot left by a draw nested in one of them (a caption of
/// the full-screen view) comes after it, so the first pass asks for a second, nested, which draws those.
struct LatePass {
    window: WindowId,
    priority: usize,
    second: bool,
}

impl IntoElement for LatePass {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for LatePass {
    type RequestLayoutState = ();
    type PrepaintState = Vec<(ContentMask<Pixels>, AnyElement)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let voice = super::ui_of(self.window, cx).map(|ui| ui.state.clone());
        let s = state(self.window, cx);
        let priority = self.priority;
        if !self.second {
            s.late_first.push(priority);
        }
        let mut todo = Vec::new();
        for (i, slot) in s.slots.iter().enumerate() {
            if slot.late == Some(priority)
                && (self.second || !slot.nested)
                && !s.late_drawn.contains(&i)
                && voice.as_ref().is_some_and(|v| slot.allowed(v))
            {
                todo.push(slot.clone());
                s.late_drawn.push(i);
            }
        }
        if !self.second {
            let mut pass = LatePass {
                window: self.window,
                priority,
                second: true,
            }
            .into_any_element();
            pass.layout_as_root(
                gpui::Size::default().map(AvailableSpace::Definite),
                window,
                cx,
            );
            window.defer_draw(pass, Point::default(), priority, None);
        }
        if todo.is_empty() {
            return Vec::new();
        }
        let images = frame_images(window, cx);
        let built: Vec<_> = todo
            .iter()
            .filter_map(|slot| Some((slot, slot.build(&images, window, cx)?)))
            .collect();
        note_pictures(self.window, built.iter().map(|(slot, _)| *slot), cx);
        note_painted(self.window, built.iter().map(|(slot, _)| *slot), cx);
        built.into_iter().map(|(_, picture)| picture).collect()
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        pictures: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (mask, picture) in pictures.iter_mut() {
            window.with_content_mask(Some(*mask), |window| picture.paint(window, cx));
        }
    }
}

/// A tile's picture of stream `key` (`image`, drawn by `make`): left to the window's layer when it has one and can reach
/// it, drawn in place otherwise.
pub fn slot(
    key: StreamKey,
    channel: Option<ChannelId>,
    image: Arc<RenderImage>,
    make: MakePicture,
) -> VideoSlot {
    let in_place = {
        let make = make.clone();
        Rc::new(move |cx: &App| make(image.clone(), cx)) as MakeElement
    };
    VideoSlot {
        what: What::Picture { key, channel, make },
        in_place,
        late: None,
        picture: None,
    }
}

/// An element the window's layer draws and animates in its place (a tile's speaking meter, at [`late::METER`] or the
/// priority it is drawn over): its animation frames redraw the layer alone. `hold` is what its owner lays out and draws
/// in its place, a still box of its size: laid out there, an animation would ask its owner for frames.
pub fn element(make: MakeElement, hold: MakeElement, late: usize) -> VideoSlot {
    VideoSlot {
        what: What::Element(make),
        in_place: hold,
        late: Some(late),
        picture: None,
    }
}

/// See [`slot`].
pub struct VideoSlot {
    what: What,
    /// What it draws in place (laid out in any case: the slot's box).
    in_place: MakeElement,
    late: Option<usize>,
    /// The picture as drawn in place, made at layout.
    picture: Option<AnyElement>,
}

impl VideoSlot {
    /// Drawn in the layer's late pass at `priority`: over a deferred draw of that priority it sits in (the full-screen
    /// tile's view, "Your share").
    pub fn late(mut self, priority: usize) -> Self {
        self.late = Some(priority);
        self
    }

    /// [`Self::late`] when `priority` is some.
    pub fn late_at(mut self, priority: Option<usize>) -> Self {
        self.late = priority.or(self.late);
        self
    }
}

impl IntoElement for VideoSlot {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for VideoSlot {
    type RequestLayoutState = ();
    /// Whether the layer draws the picture.
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut picture = (self.in_place)(cx);
        let id = picture.request_layout(window, cx);
        self.picture = Some(picture);
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let w = wid(window);
        let mask = window.content_mask();
        let owner = window.current_view();
        // A late slot is drawn by the late pass of its priority, which comes after this; any other only by the layer's
        // own draw, if it has not drawn yet.
        let reach = crate::per_window::get::<LayerState>(w, cx).and_then(|s| {
            s.layer
                .filter(|_| s.shown)
                .map(|_| self.late.is_some() || !s.prepainted)
        });
        match reach {
            Some(true) => {
                let s = state(w, cx);
                let nested = self.late.is_some_and(|p| s.late_first.contains(&p));
                s.slots.push(Slot {
                    owner,
                    late: self.late,
                    nested,
                    what: self.what.clone(),
                    bounds,
                    mask,
                });
                true
            }
            reach => {
                if reach == Some(false) {
                    state(w, cx).unlayered = true;
                }
                if let Some(picture) = self.picture.as_mut() {
                    picture.prepaint(window, cx);
                }
                false
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        layered: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !*layered && let Some(picture) = self.picture.as_mut() {
            picture.paint(window, cx);
        }
    }
}

/// What sits over a tile's picture (its caption, stat, tools): drawn after the layer's pictures when the window has one
/// (`layered`), in place otherwise. It keeps the tile's clip (gpui's `deferred` drops it).
pub fn overlay(element: impl IntoElement, layered: bool) -> AnyElement {
    overlay_at(element, layered, 0)
}

/// [`overlay`] at `priority`: over a late slot of that priority (the full-screen tile's tools and caption, "Your
/// share"'s live tag).
pub fn overlay_at(element: impl IntoElement, layered: bool, priority: usize) -> AnyElement {
    if layered {
        Overlay {
            child: Some(element.into_any_element()),
            priority,
        }
        .into_any_element()
    } else {
        element.into_any_element()
    }
}

/// See [`overlay`].
struct Overlay {
    child: Option<AnyElement>,
    priority: usize,
}

impl IntoElement for Overlay {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Overlay {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = match self.child.as_mut() {
            Some(child) => child.request_layout(window, cx),
            None => window.request_layout(Style::default(), [], cx),
        };
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(child) = self.child.take() {
            let offset = window.element_offset();
            let mask = window.content_mask();
            window.defer_draw(child, offset, self.priority, Some(mask));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}
