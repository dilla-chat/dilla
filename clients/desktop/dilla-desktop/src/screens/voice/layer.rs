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
//! ([`overlay`]). A picture drawn where the layer cannot reach (inside a deferred layer itself: the full-screen view) is
//! drawn in place, as without a layer, and its stage then redraws per frame ([`LayerState::unlayered`]). A window with no
//! layer (a test's bare view, a window that is not the app's) draws every picture in place.
//!
//! What may be shown (security review of 5f581b912, the E2EE media gate): the layer is a child of the window only while
//! it draws the shell ([`child`]); another screen clears its pictures. Each prepaint checks every picture again against
//! the call's state ([`may_show`]: the call is up in that channel, its media are not hidden, and the device is this one or
//! a verified one in the room), and drops one that fails, with no frame needed. A state that takes a stream or the call
//! away drops its slots and its images at once ([`follow`]).

use std::rc::Rc;
use std::sync::Arc;

use dilla_client::calls::CallPhase;
use dilla_client::state::{AppState, ChannelId};
use dilla_media::StreamKey;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Element, ElementId, EntityId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Render,
    RenderImage, Style, Styled, Window, WindowId, div,
};

use super::wid;

/// Builds a tile's picture from a stream's image (the element the tile itself would draw).
pub type MakePicture = Rc<dyn Fn(Arc<RenderImage>, &App) -> AnyElement>;

/// One picture a tile left for the layer.
#[derive(Clone)]
struct Slot {
    key: StreamKey,
    /// The call's channel the tile is of (`None`: none, so nothing is shown).
    channel: Option<ChannelId>,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    make: MakePicture,
}

/// A window's layer and the pictures it draws.
#[derive(Default)]
pub(super) struct LayerState {
    /// The window's layer view, while it has one.
    layer: Option<EntityId>,
    /// The layer prepainted in this frame: a slot laid out after it (in a deferred draw) is out of its reach.
    prepainted: bool,
    /// The pictures the conversation's last draw left (cleared when it draws again, [`begin`]).
    slots: Vec<Slot>,
    /// A picture of the last draw was drawn in place (out of the layer's reach): its stage redraws per frame.
    pub(super) unlayered: bool,
    /// The streams the stage last drew a picture of (one that comes or goes redraws the stage once).
    pub(super) facts: Vec<StreamKey>,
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

/// The layer of `window` while it draws a picture (and so is what a frame notifies), with whether the stage must redraw
/// per frame too.
pub(super) fn drawing(window: WindowId, cx: &App) -> Option<(EntityId, bool)> {
    let s = crate::per_window::get::<LayerState>(window, cx)?;
    let layer = s.layer?;
    (!s.slots.is_empty()).then_some((layer, s.unlayered))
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

/// The conversation of `window` draws again: the pictures of its last draw are gone (its tiles leave them anew).
pub fn begin(window: WindowId, cx: &mut App) {
    if crate::per_window::get::<LayerState>(window, cx).is_none() {
        return;
    }
    let s = state(window, cx);
    s.slots.clear();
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
        s.slots
            .retain(|slot| may_show(&voice, slot.channel, &slot.key.device));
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

/// The layer as the window's root draws it: over the shell while the shell is the screen (`shell`); with another screen
/// it is not drawn, and the pictures it held are gone.
pub fn child(
    layer: &gpui::Entity<VideoLayer>,
    shell: bool,
    window: WindowId,
    cx: &mut App,
) -> Option<AnyElement> {
    if shell {
        return Some(layer.clone().into_any_element());
    }
    clear(window, cx);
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

/// How many pictures `window`'s layer holds (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn slots(window: WindowId, cx: &App) -> usize {
    crate::per_window::get::<LayerState>(window, cx).map_or(0, |s| s.slots.len())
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

/// The window's video layer: the view a frame notifies.
pub struct VideoLayer {
    window: WindowId,
}

impl VideoLayer {
    /// The layer of `window`: from now on its tiles leave their pictures to it.
    pub fn new(window: &Window, cx: &mut Context<Self>) -> VideoLayer {
        let w = wid(window);
        state(w, cx).layer = Some(cx.entity_id());
        VideoLayer { window: w }
    }
}

impl Render for VideoLayer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = state(self.window, cx);
        s.renders += 1;
        s.prepainted = false;
        LayerElement {
            window: self.window,
        }
    }
}

/// The layer's element: nothing of its own in the layout; at prepaint (after the shell's, which left the slots) it lays
/// each picture out in its slot's box and clip, and paints them over the shell.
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
            Some(voice) => s
                .slots
                .retain(|slot| may_show(voice, slot.channel, &slot.key.device)),
            None => s.slots.clear(),
        }
        let slots = s.slots.clone();
        if slots.is_empty() {
            return Vec::new();
        }
        let images = super::stage::layer_images(window, cx);
        slots
            .into_iter()
            .filter_map(|slot| {
                let image = images.get(&slot.key)?.clone();
                let mut picture = div()
                    .w(slot.bounds.size.width)
                    .h(slot.bounds.size.height)
                    .child((slot.make)(image, cx))
                    .into_any_element();
                window.with_content_mask(Some(slot.mask), |window| {
                    picture.prepaint_as_root(
                        slot.bounds.origin,
                        slot.bounds.size.map(AvailableSpace::Definite),
                        window,
                        cx,
                    )
                });
                Some((slot.mask, picture))
            })
            .collect()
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
    VideoSlot {
        key,
        channel,
        image,
        make,
        picture: None,
    }
}

/// See [`slot`].
pub struct VideoSlot {
    key: StreamKey,
    channel: Option<ChannelId>,
    image: Arc<RenderImage>,
    make: MakePicture,
    /// The picture as drawn in place, made at layout.
    picture: Option<AnyElement>,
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
        let mut picture = (self.make)(self.image.clone(), cx);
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
        let reach = crate::per_window::get::<LayerState>(w, cx)
            .and_then(|s| s.layer.map(|_| !s.prepainted));
        match reach {
            Some(true) => {
                state(w, cx).slots.push(Slot {
                    key: self.key.clone(),
                    channel: self.channel,
                    bounds,
                    mask,
                    make: self.make.clone(),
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
    if layered {
        Overlay {
            child: Some(element.into_any_element()),
        }
        .into_any_element()
    } else {
        element.into_any_element()
    }
}

/// See [`overlay`].
struct Overlay {
    child: Option<AnyElement>,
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
            window.defer_draw(child, offset, 0, Some(mask));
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
