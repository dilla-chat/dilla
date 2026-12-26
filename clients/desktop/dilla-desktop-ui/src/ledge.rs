//! Ledges and occluders for the seasonal effects layer (seasonal effects plan, task A3).
//!
//! A component that has a top edge snow may settle on leaves a [`ledge`] child; a thing drawn over the rest of the
//! window (a dialog, a popover, the full-screen tile) leaves an [`occluder`]. Both are zero-cost canvases: while no
//! store is open for the window ([`open`]), their prepaint returns at once and nothing is stored.
//!
//! The cached-view trap (recon §3): a reused (cached) view does not prepaint again, so "not painted this frame, so
//! gone" would drop every ledge on each frame. The store is owner-scoped instead, as the video layer's slots are: an
//! entry belongs to the view that was current at its prepaint ([`gpui::Window::current_view`]), stays until that view
//! draws again ([`begin`], which drops what the owner left and lets this draw leave it anew), or until the owner is
//! released (dropped at the next [`visible`]) or the screen changes ([`clear`], [`forget`]).
//!
//! Both elements are `absolute().inset_0()`: taffy resolves that against the host's padding box (inside its border), so
//! a ledge's top edge is the host's own padding and content never move it. A host's border (1px at most) is outside it:
//! the edge is that much below the visible top, which [`EDGE_STRIP`] allows for when an occluder is tested.
//!
//! Layers compare as plain numbers: an occluder covers a ledge of a lower layer. gpui paints a deferred draw nested in
//! another above it whatever its priority, so a component drawn that way (a popover in a dialog) must pass a layer
//! above its parent's for the numbers to say what the screen shows.
//!
//! Who paints a pile: the effects layer paints the falling snow and the piles of layer 0 at tree level, under every
//! deferred draw (Jonas, 2026-12-21: "the popup is not over the fallen snow"). A ledge of a higher layer (a dialog's, a
//! popover's) paints its own pile in its paint, through the window's [`set_pile_painter`]: it is the last child of its
//! overlay, so the pile is over that overlay's box and under whatever is drawn after it (a popover opened in the dialog).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gpui::{
    AnyWeakEntity, App, Bounds, Context, EntityId, Global, IntoElement, Pixels, Styled, Window,
    WindowId, canvas, point, px, size,
};

/// The narrowest top edge that is a ledge (spec §5).
pub const MIN_WIDTH: f32 = 20.0;

/// How far either side of a ledge's top edge an occluder must reach to cover it.
const EDGE_STRIP: f32 = 2.0;
/// How far an edge may sit above its clip and still count as inside it (a fractional scale puts it an ulp off).
const EDGE_TOLERANCE: f32 = 0.5;
/// A ledge with less of the window above it than this holds no snow.
const MIN_ROOM: f32 = 1.0;

/// What a ledge is (spec §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgeKind {
    VoicePanel,
    Composer,
    Embed,
    CodeBlock,
    Dialog,
    Popover,
    MessageAvatar,
    MemberAvatar,
    ReactionChip,
    /// A participant card of the voice stage (a person's camera or a share), on its outer box.
    VoiceTile,
}

impl LedgeKind {
    /// The tallest pile the kind holds, in px (spec §5; a popover has the dialog's row).
    pub const fn max(self) -> f32 {
        match self {
            LedgeKind::VoicePanel => 8.0,
            LedgeKind::Composer => 9.0,
            LedgeKind::Embed => 7.0,
            LedgeKind::CodeBlock => 6.0,
            LedgeKind::Dialog => 8.0,
            LedgeKind::Popover => 8.0,
            LedgeKind::MessageAvatar => 5.0,
            LedgeKind::MemberAvatar => 4.0,
            LedgeKind::ReactionChip => 4.0,
            LedgeKind::VoiceTile => 7.0,
        }
    }
}

/// The outline of a ledge's top edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LedgeShape {
    Rounded(Pixels),
    Circle,
}

/// One ledge, as painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeRect {
    /// Stable across frames while the same element draws in the same place in its owner's tree.
    pub key: u64,
    pub kind: LedgeKind,
    pub shape: LedgeShape,
    /// The component's box (its top edge is the ledge).
    pub bounds: Bounds<Pixels>,
    /// The content mask it was painted under (a scrolled-out ledge has its top outside it).
    pub clip: Bounds<Pixels>,
    /// The free room above the edge, at most `bounds.top - clip.top`.
    pub room: Pixels,
    /// 0 in the tree; the deferred priority of the dialog or popover that holds it.
    pub layer: usize,
    /// How strongly the host is drawn, 0 to 1: what the effects layer paints on it is as faint. It is read at the ledge's
    /// prepaint, so under a cached view whose ancestor fades without that view drawing again (on hover, on drag-over) it
    /// would keep an old value; no host does that today.
    ///
    /// Always 1 for a layer above 0, whose ledge paints its things itself, under whatever fade it sits in. Most sit inside
    /// their overlay's entrance and come in with it. The GIF picker's, the reminders' and the profile card's sit outside
    /// it: what is on them does not fade in with the overlay.
    pub opacity: f32,
}

struct Occluder {
    owner: EntityId,
    layer: usize,
    bounds: Bounds<Pixels>,
    /// Whether nothing of the window shows through it (the settings frame, a full-screen view): a window-wide opaque
    /// cover takes the top bar and the rail away. A see-through scrim (a dialog's, the search palette's) does not.
    opaque: bool,
}

/// A region of the window the snow keeps out of: the top bar (a ceiling) and the server rail (a wall at its right edge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    TopBar,
    Rail,
}

struct Region {
    owner: EntityId,
    kind: RegionKind,
    bounds: Bounds<Pixels>,
}

/// Paints the pile of the ledge with this key in the current paint, and says whether it painted any snow (the effects layer
/// sets it, [`set_pile_painter`]).
pub type PilePainter = Rc<dyn Fn(u64, &mut Window, &mut App) -> bool>;

#[derive(Default)]
struct Store {
    /// The window's effects layer (its entity) and what paints a ledge's own pile for it.
    painter: Option<(EntityId, PilePainter)>,
    /// What painted, in order, since the test cleared it (tests: the paint-order probe).
    #[cfg(any(test, feature = "advances-seam"))]
    order: Vec<Painted>,
    regions: Vec<Region>,
    owners: HashMap<EntityId, AnyWeakEntity>,
    ledges: Vec<(EntityId, LedgeRect)>,
    occluders: Vec<Occluder>,
    /// The keys of `ledges`, for the collision check.
    keys: HashSet<u64>,
    viewport: Bounds<Pixels>,
    /// The boxes of the call's pictures this frame (the video layer leaves them): falling snow is hidden by them.
    pictures: Vec<PictureBox>,
}

impl Store {
    /// Drops `owner`'s ledges and occluders.
    fn drop_owner(&mut self, owner: EntityId) {
        self.ledges.retain(|(o, _)| *o != owner);
        self.occluders.retain(|o| o.owner != owner);
        self.regions.retain(|r| r.owner != owner);
        // In place: this runs at every draw of every owner, and a new set each time would allocate each time.
        self.keys.clear();
        self.keys.extend(self.ledges.iter().map(|(_, l)| l.key));
    }
}

#[derive(Default)]
struct Registry(HashMap<WindowId, Store>);

impl Global for Registry {}

fn store(window: WindowId, cx: &mut App) -> Option<&mut Store> {
    if !cx.has_global::<Registry>() {
        return None;
    }
    cx.global_mut::<Registry>().0.get_mut(&window)
}

fn is_open(window: WindowId, cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|r| r.0.contains_key(&window))
}

/// Whether `window` has a store open (tests).
#[cfg(any(test, feature = "advances-seam"))]
pub fn opened(window: WindowId, cx: &App) -> bool {
    is_open(window, cx)
}

/// The capacities of the store's ledge list, occluder list and key set (tests: they must not change from frame to frame).
#[cfg(any(test, feature = "advances-seam"))]
pub fn capacities(window: WindowId, cx: &App) -> Option<[usize; 4]> {
    let s = cx.try_global::<Registry>()?.0.get(&window)?;
    Some([
        s.ledges.capacity(),
        s.occluders.capacity(),
        s.keys.capacity(),
        s.pictures.capacity(),
    ])
}

/// `window` collects ledges from now on.
pub fn open(window: WindowId, cx: &mut App) {
    cx.default_global::<Registry>().0.entry(window).or_default();
}

/// `window` collects nothing, and what it held is gone.
pub fn close(window: WindowId, cx: &mut App) {
    if cx.has_global::<Registry>() {
        cx.global_mut::<Registry>().0.remove(&window);
    }
}

/// The view `cx` draws again: what its last draw left is gone (it leaves it anew). Call it at the top of the render of
/// every view that draws a [`ledge`] or an [`occluder`], directly or through a component.
pub fn begin<V: 'static>(window: &Window, cx: &mut Context<V>) {
    let id = window.window_handle().window_id();
    if !is_open(id, cx) {
        return;
    }
    let owner = cx.entity_id();
    let weak: AnyWeakEntity = cx.weak_entity().into();
    if let Some(s) = store(id, cx) {
        s.drop_owner(owner);
        s.owners.insert(owner, weak);
    }
}

/// The view `owner` draws nothing of this (its panel is not drawn now): its ledges and occluders are gone.
pub fn forget(window: WindowId, owner: EntityId, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.drop_owner(owner);
        s.owners.remove(&owner);
    }
}

/// The window draws another screen: nothing is held.
pub fn clear(window: WindowId, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.owners.clear();
        s.ledges.clear();
        s.occluders.clear();
        s.regions.clear();
        s.keys.clear();
        s.pictures.clear();
    }
}

/// The effects layer `layer` paints the piles of the ledges of a layer above 0 with `painter` from now on. The ledge
/// calls it in its own paint; nothing is painted while the store holds none.
pub fn set_pile_painter(
    window: WindowId,
    layer: EntityId,
    painter: impl Fn(u64, &mut Window, &mut App) -> bool + 'static,
    cx: &mut App,
) {
    if let Some(s) = store(window, cx) {
        s.painter = Some((layer, Rc::new(painter)));
    }
}

/// The effects layer whose painter the store holds, if any.
pub fn pile_painter_of(window: WindowId, cx: &App) -> Option<EntityId> {
    cx.try_global::<Registry>()?
        .0
        .get(&window)?
        .painter
        .as_ref()
        .map(|(l, _)| *l)
}

/// The view that drew the ledge with this key (its draw paints the ledge's own pile, see [`set_pile_painter`]).
pub fn owner_of(window: WindowId, key: u64, cx: &App) -> Option<EntityId> {
    let s = cx.try_global::<Registry>()?.0.get(&window)?;
    s.ledges.iter().find(|(_, l)| l.key == key).map(|(o, _)| *o)
}

/// A ledge of a layer above 0 paints its pile: the store's painter does it, in this paint.
fn paint_own_pile(key: u64, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(painter) = store(id, cx).and_then(|s| s.painter.as_ref().map(|(_, p)| p.clone()))
    else {
        return;
    };
    let painted = painter(key, window, cx);
    #[cfg(any(test, feature = "advances-seam"))]
    if painted && let Some(s) = store(id, cx) {
        let kind = s
            .ledges
            .iter()
            .find(|(_, l)| l.key == key)
            .map(|(_, l)| (l.kind, l.layer));
        if let Some((kind, layer)) = kind {
            s.note(Painted::Pile { kind, layer });
        }
    }
    #[cfg(not(any(test, feature = "advances-seam")))]
    let _ = painted;
}

/// What the paint-order probe saw paint (tests).
#[cfg(any(test, feature = "advances-seam"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Painted {
    /// The effects layer's tree-level pass: the falling snow and the piles of layer 0.
    Snow,
    /// An occluder of this layer, over this box.
    Occluder {
        layer: usize,
        bounds: Bounds<Pixels>,
    },
    /// A ledge's own pile, of this kind and layer.
    Pile { kind: LedgeKind, layer: usize },
    /// A [`paint_mark`].
    Mark(&'static str),
}

/// How many entries the paint-order probe keeps (the oldest half goes past it): a long run never grows it without bound.
#[cfg(any(test, feature = "advances-seam"))]
const ORDER_CAP: usize = 4096;

#[cfg(any(test, feature = "advances-seam"))]
impl Store {
    fn note(&mut self, what: Painted) {
        if self.order.len() >= ORDER_CAP {
            self.order.drain(..ORDER_CAP / 2);
        }
        self.order.push(what);
    }
}

/// The paint-order probe notes `what` as painted now (tests).
#[cfg(any(test, feature = "advances-seam"))]
pub fn note_painted(window: WindowId, what: Painted, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.note(what);
    }
}

/// The paint-order probe starts over (tests): clear it, draw, read [`paint_order`].
#[cfg(any(test, feature = "advances-seam"))]
pub fn paint_order_clear(window: WindowId, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.order.clear();
    }
}

/// What painted since [`paint_order_clear`], in order (tests).
#[cfg(any(test, feature = "advances-seam"))]
pub fn paint_order(window: WindowId, cx: &App) -> Vec<Painted> {
    cx.try_global::<Registry>()
        .and_then(|r| r.0.get(&window))
        .map_or_else(Vec::new, |s| s.order.clone())
}

/// An element that notes [`Painted::Mark`] when it paints (tests): add it to what has no occluder (a toast, a popover).
#[cfg(any(test, feature = "advances-seam"))]
pub fn paint_mark(name: &'static str) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            note_painted(window.window_handle().window_id(), Painted::Mark(name), cx);
        },
    )
    .absolute()
}

/// A picture of the call: its visible box and the deferred priority its draw sits at (0 for the layer's own).
#[derive(Clone, Copy, Debug)]
pub struct PictureBox {
    pub layer: usize,
    pub bounds: Bounds<Pixels>,
}

/// What is drawn over a picture: its deferred layer, whether it is opaque, and its box.
pub type Cover = (usize, bool, Bounds<Pixels>);

/// The video layer starts this frame's list of picture boxes.
pub fn pictures_begin(window: WindowId, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.pictures.clear();
    }
}

/// A picture of the call is drawn in `bounds` (its visible box): no flake is drawn over it.
/// `layer` is the deferred priority the picture is drawn at: snow over what a higher layer draws over it is not hidden. A
/// picture drawn in place (out of the video layer's reach) leaves no box.
pub fn picture(window: WindowId, bounds: Bounds<Pixels>, layer: usize, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.pictures.push(PictureBox { layer, bounds });
    }
}

/// The picture boxes of this frame into `out`, and the occluders' (layer, opaque, box) into `over` (both cleared first). Read it in
/// the effects layer's paint: the full-screen view's nested pass leaves its boxes after the layer's prepaint.
pub fn pictures(window: WindowId, cx: &App, out: &mut Vec<PictureBox>, over: &mut Vec<Cover>) {
    out.clear();
    over.clear();
    if let Some(s) = cx.try_global::<Registry>().and_then(|r| r.0.get(&window)) {
        out.extend_from_slice(&s.pictures);
        over.extend(s.occluders.iter().map(|o| (o.layer, o.opaque, o.bounds)));
    }
}

/// How many ledges and occluders `window` holds (tests).
pub fn held(window: WindowId, cx: &App) -> usize {
    cx.try_global::<Registry>()
        .and_then(|r| r.0.get(&window))
        .map_or(0, |s| s.ledges.len() + s.occluders.len())
}

fn key_of(owner: EntityId, id: &impl Hash, kind: LedgeKind) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    owner.hash(&mut h);
    id.hash(&mut h);
    std::mem::discriminant(&kind).hash(&mut h);
    h.finish()
}

/// Notes the element's box for the view drawing it. Returns at once while no store is open.
fn register<R>(
    window: &mut Window,
    cx: &mut App,
    leave: impl FnOnce(&mut Store, EntityId, &mut Window) -> R,
) -> Option<R> {
    let id = window.window_handle().window_id();
    if !is_open(id, cx) {
        return None;
    }
    let owner = window.current_view();
    let viewport = Bounds {
        origin: point(px(0.0), px(0.0)),
        size: window.viewport_size(),
    };
    let s = store(id, cx)?;
    if cfg!(debug_assertions) && !s.owners.contains_key(&owner) {
        panic!(
            "ledge::begin was not called by the view that draws this ledge (view {owner:?}); call it at the top of \
             that view's render"
        );
    }
    s.viewport = viewport;
    Some(leave(s, owner, window))
}

/// `room` bounded by the `above` the edge has over its clip's top; within [`EDGE_TOLERANCE`] of it counts as at the clip (the
/// host's own box), which says nothing of the room.
///
/// "At the clip" holds only where the clip is the host's own box (its left and width match the ledge's): a scroll
/// container's top, wider than the ledge, bounds the room however near the edge is to it.
fn room_under_clip(
    room: Pixels,
    above: Pixels,
    clip: Bounds<Pixels>,
    bounds: Bounds<Pixels>,
) -> Pixels {
    let tol = px(EDGE_TOLERANCE);
    let hosts = (clip.origin.x - bounds.origin.x).abs() <= tol
        && (clip.size.width - bounds.size.width).abs() <= tol;
    if above > tol {
        room.min(above)
    } else if hosts {
        room
    } else {
        room.min(above.max(Pixels::ZERO))
    }
}

/// Whether the edge at `top` is above its clip's top, by more than [`EDGE_TOLERANCE`] (scrolled out).
fn edge_above_clip(top: Pixels, clip_top: Pixels) -> bool {
    top < clip_top - px(EDGE_TOLERANCE)
}

/// A ledge: `kind`'s top edge is this element's box. Add it as a child of the component; it is absolute and fills it.
/// Zero-cost while no store is open: its prepaint returns at once. `room` is the free space above the edge.
///
/// A ledge of a `layer` above 0 (in a dialog or a popover) paints its own pile (see the module's notes): make it the
/// overlay's last child, outside any box that clips, so the pile is over the overlay and nothing of it covers the pile.
pub fn ledge(kind: LedgeKind, shape: LedgeShape, room: Pixels, layer: usize) -> impl IntoElement {
    ledge_outset(kind, shape, room, layer, Pixels::ZERO)
}

/// [`ledge`] on the host's outer box: `outset` is the host's border width, so a border that changes (a speaking ring) does
/// not move the ledge.
pub fn ledge_outset(
    kind: LedgeKind,
    shape: LedgeShape,
    room: Pixels,
    layer: usize,
    outset: Pixels,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            // A host's own clip is its padding box; its outer box (the border) is the host's, so the clip grows by `outset`.
            let clip = window.content_mask().bounds;
            let clip = Bounds {
                origin: point(clip.origin.x - outset, clip.origin.y - outset),
                size: size(
                    clip.size.width + outset * 2.0,
                    clip.size.height + outset * 2.0,
                ),
            };
            register(window, cx, |s, owner, window| {
                let mut kept = 0;
                // A clip that starts above the edge bounds the room. One that starts at the edge is most often the
                // host's own overflow box (a card that clips its picture), which says nothing of the room above.
                // (Within half a pixel counts as at the edge: at a fractional scale the clip is an ulp off.)
                let room = room_under_clip(room, bounds.origin.y - clip.origin.y, clip, bounds);
                // An overlay's ledge paints its things in its own paint, which already has the overlay's fade.
                let opacity = if layer == 0 {
                    window.painting_opacity()
                } else {
                    1.0
                };
                window.with_global_id("ledge".into(), |gid, _| {
                    let mut key = key_of(owner, gid, kind);
                    while !s.keys.insert(key) {
                        key = key.wrapping_add(1);
                    }
                    kept = key;
                    s.ledges.push((
                        owner,
                        LedgeRect {
                            key,
                            kind,
                            shape,
                            bounds,
                            clip,
                            room,
                            layer,
                            opacity,
                        },
                    ));
                });
                kept
            })
            // Only an overlay's ledge paints its pile; the layer's own pass paints those of the tree.
            .filter(|_| layer > 0)
        },
        |_, key: Option<u64>, window, cx| {
            if let Some(key) = key {
                paint_own_pile(key, window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
    .top(-outset)
    .left(-outset)
    .right(-outset)
    .bottom(-outset)
}

/// Something drawn over the window at deferred priority `layer`: ledges of a lower layer under its box hold nothing.
/// Opaque: drawn over the whole window, it also takes the top bar and the rail away (see [`scrim_occluder`]).
pub fn occluder(layer: usize) -> impl IntoElement {
    occluder_of(layer, true)
}

/// A see-through scrim over the window at deferred priority `layer` (a dialog's, the search palette's): it covers the
/// ledges under it as [`occluder`] does, but the top bar and the rail still show through it, so the snow and the
/// holidays' lights keep out of them.
pub fn scrim_occluder(layer: usize) -> impl IntoElement {
    occluder_of(layer, false)
}

fn occluder_of(layer: usize, opaque: bool) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            // What the occluder's own clip hides of it is no cover.
            let bounds = bounds.intersect(&window.content_mask().bounds);
            register(window, cx, |s, owner, _| {
                s.occluders.push(Occluder {
                    owner,
                    layer,
                    bounds,
                    opaque,
                });
            });
            bounds
        },
        move |_, bounds, window, cx| {
            #[cfg(any(test, feature = "advances-seam"))]
            note_painted(
                window.window_handle().window_id(),
                Painted::Occluder { layer, bounds },
                cx,
            );
            #[cfg(not(any(test, feature = "advances-seam")))]
            let _ = (bounds, window, cx);
        },
    )
    .absolute()
    .inset_0()
}

/// This element's box is a region the snow keeps out of ([`RegionKind`]): add it as a child of the top bar or the rail.
/// It is absolute and fills it, takes no hit and has no node.
pub fn region(kind: RegionKind) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let _ = register(window, cx, |s, owner, _| {
                s.regions.push(Region {
                    owner,
                    kind,
                    bounds,
                });
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The top bar's bottom edge (0 with no top bar) and the rail's right edge (none without a rail), as drawn this frame.
pub fn exclusions(window: WindowId, cx: &App) -> (f32, Option<f32>) {
    let Some(s) = cx.try_global::<Registry>().and_then(|r| r.0.get(&window)) else {
        return (0.0, None);
    };
    exclusions_of(s)
}

fn exclusions_of(s: &Store) -> (f32, Option<f32>) {
    exclusions_from(
        s.regions.iter().map(|r| (r.kind, r.bounds)),
        s.occluders.iter().map(|o| (o.layer, o.opaque, o.bounds)),
    )
}

/// The ceiling and the wall of `regions`, under `occluders` (`(layer, opaque, bounds)`).
fn exclusions_from(
    regions: impl Iterator<Item = (RegionKind, Bounds<Pixels>)>,
    occluders: impl Iterator<Item = (usize, bool, Bounds<Pixels>)> + Clone,
) -> (f32, Option<f32>) {
    let mut ceiling = 0.0_f32;
    let mut wall: Option<f32> = None;
    for (kind, bounds) in regions {
        // A window-wide opaque overlay (the settings frame, a full-screen view) is over the bar and the rail: they are not
        // there. A see-through scrim leaves them where they are.
        if occluders
            .clone()
            .any(|(layer, opaque, o)| layer > 0 && opaque && covers(&o, &bounds))
        {
            continue;
        }
        match kind {
            RegionKind::TopBar => ceiling = ceiling.max(f32::from(bounds.bottom())),
            RegionKind::Rail => {
                let right = f32::from(bounds.right());
                wall = Some(wall.map_or(right, |w| w.max(right)));
            }
        }
    }
    (ceiling, wall)
}

/// Whether `outer` contains all of `inner`.
fn covers(outer: &Bounds<Pixels>, inner: &Bounds<Pixels>) -> bool {
    outer.origin.x <= inner.origin.x
        && outer.origin.y <= inner.origin.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

/// The boxes of the ledge hosts drawn now (the visible part of each, in the window), into `out` (cleared first): what the
/// snow cannot enter. Whatever part of a host is inside its clip and the window is a box, though its top edge is scrolled
/// out, or it holds no snow of its own (a full-screen card at the window's top). A host is not one only when an
/// occluder of a higher layer covers all of that part.
pub fn solids(window: WindowId, cx: &App, out: &mut Vec<Bounds<Pixels>>) {
    out.clear();
    let Some(s) = cx.try_global::<Registry>().and_then(|r| r.0.get(&window)) else {
        return;
    };
    for (_, l) in &s.ledges {
        let b = l.bounds.intersect(&l.clip).intersect(&s.viewport);
        if b.size.width <= px(0.0) || b.size.height <= px(0.0) {
            continue;
        }
        if s.occluders
            .iter()
            .any(|o| o.layer > l.layer && covers(&o.bounds, &b))
        {
            continue;
        }
        out.push(b);
    }
}

/// Whether the ledge's top edge is inside its clip and the window, and no occluder of a higher layer covers it.
fn on_screen(s: &Store, l: &LedgeRect) -> bool {
    let viewport = s.viewport;
    let top = l.bounds.origin.y;
    let (left, right) = (l.bounds.origin.x, l.bounds.right());
    if edge_above_clip(top, l.clip.origin.y)
        || top > l.clip.bottom()
        || right <= l.clip.origin.x
        || left >= l.clip.right()
        || top < viewport.origin.y
        || top > viewport.bottom()
        || right <= viewport.origin.x
        || left >= viewport.right()
    {
        return false;
    }
    let strip = Bounds {
        origin: point(left, top - px(EDGE_STRIP)),
        size: size(l.bounds.size.width, px(EDGE_STRIP * 2.0)),
    };
    !s.occluders
        .iter()
        .any(|o| o.layer > l.layer && o.bounds.intersects(&strip))
}

/// The ledges that may hold snow now: the top edge is inside its clip and the window, the box is at least
/// [`MIN_WIDTH`] wide and no occluder of a higher layer covers the edge. Entries of owners that are gone are dropped
/// first. Fills `out` (cleared first).
pub fn visible(window: WindowId, cx: &mut App, out: &mut Vec<LedgeRect>) {
    out.clear();
    let Some(s) = store(window, cx) else { return };
    let dead: Vec<EntityId> = s
        .owners
        .iter()
        .filter(|(_, w)| !w.is_upgradable())
        .map(|(id, _)| *id)
        .collect();
    for id in dead {
        s.owners.remove(&id);
        s.drop_owner(id);
    }
    let viewport = s.viewport;
    let (ceiling, wall) = exclusions_of(s);
    for (_, l) in &s.ledges {
        if l.bounds.size.width < px(MIN_WIDTH) || !on_screen(s, l) {
            continue;
        }
        let top = l.bounds.origin.y;
        // None inside the rail, nor the top bar: no snow there.
        if wall.is_some_and(|w| f32::from(l.bounds.origin.x) < w) {
            continue;
        }
        // The room above is the window's own at most (under the top bar, if there is one): a card at the window's top
        // has none, and its pile would be drawn out of view (swallowing the snow that lands on it).
        // (A ledge whose own room is none, a popover hung against its opener, is kept: it simply holds no snow.)
        let window_room = top - viewport.origin.y.max(px(ceiling));
        if window_room < px(MIN_ROOM) {
            continue;
        }
        let mut l = *l;
        l.room = l.room.min(window_room);
        out.push(l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At a fractional scale (1.25, 1.5) the clip's top and the edge are an ulp apart: the edge is at the clip, with its
    /// whole room, and not scrolled out.
    #[test]
    fn an_edge_an_ulp_off_its_clip_is_at_it() {
        for scale in [1.0_f32, 1.25, 1.5] {
            let clip = 100.3 / scale;
            for off in [-1e-4, 0.0, 1e-4] {
                let top = (clip + 7.0 / scale) - 7.0 / scale + off;
                assert!(
                    !edge_above_clip(px(top), px(clip)),
                    "scale {scale} off {off}"
                );
                let host = Bounds::new(point(px(10.0), px(top)), size(px(100.0), px(30.0)));
                let mask = Bounds::new(point(px(10.0), px(clip)), size(px(100.0), px(200.0)));
                assert_eq!(
                    room_under_clip(px(12.0), px(top - clip), mask, host),
                    px(12.0),
                    "scale {scale} off {off}"
                );
            }
        }
        assert!(edge_above_clip(px(99.0), px(100.0)), "a real scroll-out");
        let host = Bounds::new(point(px(10.0), px(105.0)), size(px(100.0), px(30.0)));
        let mask = Bounds::new(point(px(10.0), px(100.0)), size(px(100.0), px(200.0)));
        assert_eq!(room_under_clip(px(12.0), px(5.0), mask, host), px(5.0));
        // A scroll container wider than the ledge: a ledge resting just under its top has that much room, not all of it.
        let list = Bounds::new(point(px(0.0), px(100.0)), size(px(300.0), px(200.0)));
        let host = Bounds::new(point(px(10.0), px(100.3)), size(px(100.0), px(30.0)));
        assert_eq!(room_under_clip(px(12.0), px(0.3), list, host), px(0.3));
    }

    /// A see-through scrim over the whole window (the search palette, a dialog) leaves the top bar and the rail; an opaque
    /// window-wide cover (the settings frame, a full-screen view) takes them away; a popover over part of the bar does
    /// neither.
    #[test]
    fn only_an_opaque_cover_takes_the_bar_and_the_rail() {
        let window = Bounds::new(point(px(0.0), px(0.0)), size(px(1200.0), px(800.0)));
        let bar = Bounds::new(point(px(0.0), px(0.0)), size(px(1200.0), px(37.0)));
        let rail = Bounds::new(point(px(0.0), px(37.0)), size(px(64.0), px(763.0)));
        let regions = [(RegionKind::TopBar, bar), (RegionKind::Rail, rail)];
        let at = |occ: &[(usize, bool, Bounds<Pixels>)]| {
            exclusions_from(regions.iter().copied(), occ.iter().copied())
        };
        assert_eq!(at(&[]), (37.0, Some(64.0)));
        assert_eq!(at(&[(10, false, window)]), (37.0, Some(64.0)), "a scrim");
        assert_eq!(at(&[(10, true, window)]), (0.0, None), "an opaque cover");
        let popover = Bounds::new(point(px(900.0), px(20.0)), size(px(300.0), px(400.0)));
        assert_eq!(at(&[(5, true, popover)]), (37.0, Some(64.0)), "a popover");
        assert_eq!(
            at(&[(0, true, window)]),
            (37.0, Some(64.0)),
            "the tree's own layer"
        );
    }
}
