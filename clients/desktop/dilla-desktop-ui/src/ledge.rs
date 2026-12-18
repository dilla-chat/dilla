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

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use gpui::{
    AnyWeakEntity, App, Bounds, Context, EntityId, Global, IntoElement, Pixels, Styled, Window,
    WindowId, canvas, point, px, size,
};

/// The narrowest top edge that is a ledge (spec §5).
pub const MIN_WIDTH: f32 = 20.0;

/// How far either side of a ledge's top edge an occluder must reach to cover it.
const EDGE_STRIP: f32 = 2.0;

/// What a ledge is (spec §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgeKind {
    VoicePanel,
    Composer,
    Embed,
    CodeBlock,
    Dialog,
    Popover,
    ServerIcon,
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
            LedgeKind::ServerIcon => 6.0,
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
}

struct Occluder {
    owner: EntityId,
    layer: usize,
    bounds: Bounds<Pixels>,
}

#[derive(Default)]
struct Store {
    owners: HashMap<EntityId, AnyWeakEntity>,
    ledges: Vec<(EntityId, LedgeRect)>,
    occluders: Vec<Occluder>,
    /// The keys of `ledges`, for the collision check.
    keys: HashSet<u64>,
    viewport: Bounds<Pixels>,
    /// The boxes of the call's pictures this frame (the video layer leaves them): falling snow is hidden by them.
    pictures: Vec<Bounds<Pixels>>,
}

impl Store {
    /// Drops `owner`'s ledges and occluders.
    fn drop_owner(&mut self, owner: EntityId) {
        self.ledges.retain(|(o, _)| *o != owner);
        self.occluders.retain(|o| o.owner != owner);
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
pub fn capacities(window: WindowId, cx: &App) -> Option<[usize; 3]> {
    let s = cx.try_global::<Registry>()?.0.get(&window)?;
    Some([
        s.ledges.capacity(),
        s.occluders.capacity(),
        s.keys.capacity(),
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
        s.keys.clear();
        s.pictures.clear();
    }
}

/// The video layer starts this frame's list of picture boxes.
pub fn pictures_begin(window: WindowId, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.pictures.clear();
    }
}

/// A picture of the call is drawn in `bounds` (its visible box): no flake is drawn over it.
pub fn picture(window: WindowId, bounds: Bounds<Pixels>, cx: &mut App) {
    if let Some(s) = store(window, cx) {
        s.pictures.push(bounds);
    }
}

/// The picture boxes of this frame, into `out` (cleared first).
pub fn pictures(window: WindowId, cx: &App, out: &mut Vec<Bounds<Pixels>>) {
    out.clear();
    if let Some(s) = cx.try_global::<Registry>().and_then(|r| r.0.get(&window)) {
        out.extend_from_slice(&s.pictures);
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
fn register(
    window: &mut Window,
    cx: &mut App,
    leave: impl FnOnce(&mut Store, EntityId, &mut Window),
) {
    let id = window.window_handle().window_id();
    if !is_open(id, cx) {
        return;
    }
    let owner = window.current_view();
    let viewport = Bounds {
        origin: point(px(0.0), px(0.0)),
        size: window.viewport_size(),
    };
    let Some(s) = store(id, cx) else { return };
    if cfg!(debug_assertions) && !s.owners.contains_key(&owner) {
        panic!(
            "ledge::begin was not called by the view that draws this ledge (view {owner:?}); call it at the top of \
             that view's render"
        );
    }
    s.viewport = viewport;
    leave(s, owner, window);
}

/// A ledge: `kind`'s top edge is this element's box. Add it as a child of the component; it is absolute and fills it.
/// Zero-cost while no store is open: its prepaint returns at once. `room` is the free space above the edge.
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
                // A clip that starts above the edge bounds the room. One that starts at the edge is most often the
                // host's own overflow box (a card that clips its picture), which says nothing of the room above.
                let above = bounds.origin.y - clip.origin.y;
                let room = if above > px(0.0) {
                    room.min(above)
                } else {
                    room
                };
                window.with_global_id("ledge".into(), |gid, _| {
                    let mut key = key_of(owner, gid, kind);
                    while !s.keys.insert(key) {
                        key = key.wrapping_add(1);
                    }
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
                        },
                    ));
                });
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .top(-outset)
    .left(-outset)
    .right(-outset)
    .bottom(-outset)
}

/// Something drawn over the window at deferred priority `layer`: ledges of a lower layer under its box hold nothing.
pub fn occluder(layer: usize) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            register(window, cx, |s, owner, _| {
                s.occluders.push(Occluder {
                    owner,
                    layer,
                    bounds,
                });
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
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
    for (_, l) in &s.ledges {
        if l.bounds.size.width < px(MIN_WIDTH) {
            continue;
        }
        let top = l.bounds.origin.y;
        let (left, right) = (l.bounds.origin.x, l.bounds.right());
        if top < l.clip.origin.y
            || top > l.clip.bottom()
            || right <= l.clip.origin.x
            || left >= l.clip.right()
        {
            continue;
        }
        if top < viewport.origin.y
            || top > viewport.bottom()
            || right <= viewport.origin.x
            || left >= viewport.right()
        {
            continue;
        }
        let strip = Bounds {
            origin: point(left, top - px(EDGE_STRIP)),
            size: size(l.bounds.size.width, px(EDGE_STRIP * 2.0)),
        };
        if s.occluders
            .iter()
            .any(|o| o.layer > l.layer && o.bounds.intersects(&strip))
        {
            continue;
        }
        out.push(*l);
    }
}
