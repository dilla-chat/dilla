//! Ledges and occluders (seasonal effects plan, task A3): the store the effects layer reads.

use dilla_desktop_ui::ledge::{self, LedgeKind, LedgeRect, LedgeShape};
use gpui::{
    AnyView, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowId, div, point, px, size,
};

/// One box a [`Scene`] draws: a ledge or an occluder at `(x, y, w, h)`.
#[derive(Clone, Copy)]
enum Item {
    Ledge(f32, f32, f32, f32, usize),
    Occluder(f32, f32, f32, f32, usize),
    Region(f32, f32, f32, f32, ledge::RegionKind),
}

/// A view that draws boxes with ledges, optionally inside a clipping box at `(0, 100, 300, 200)`.
struct Scene {
    items: Vec<Item>,
    clipped: bool,
    begins: bool,
}

impl Scene {
    fn new(items: Vec<Item>) -> Scene {
        Scene {
            items,
            clipped: false,
            begins: true,
        }
    }
}

impl Render for Scene {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.begins {
            ledge::begin(window, cx);
        }
        let mut inner = div().absolute().size_full();
        for item in self.items.clone() {
            let (x, y, w, h, child) = match item {
                Item::Ledge(x, y, w, h, layer) => (
                    x,
                    y,
                    w,
                    h,
                    ledge::ledge(
                        LedgeKind::Composer,
                        LedgeShape::Rounded(px(8.0)),
                        px(500.0),
                        layer,
                    )
                    .into_any_element(),
                ),
                Item::Occluder(x, y, w, h, layer) => {
                    (x, y, w, h, ledge::occluder(layer).into_any_element())
                }
                Item::Region(x, y, w, h, kind) => {
                    (x, y, w, h, ledge::region(kind).into_any_element())
                }
            };
            inner = inner.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(child),
            );
        }
        if self.clipped {
            div().size_full().child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(100.0))
                    .w(px(300.0))
                    .h(px(200.0))
                    .overflow_hidden()
                    .child(inner),
            )
        } else {
            div().size_full().child(inner)
        }
    }
}

/// Draws a [`Scene`] cached inside a parent that can redraw without it.
struct Parent {
    child: Option<Entity<Scene>>,
}

impl Render for Parent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        let mut root = div().size_full();
        if let Some(child) = self.child.clone() {
            root = root
                .child(AnyView::from(child).cached(gpui::StyleRefinement::default().size_full()));
        }
        root
    }
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

fn window_id(vcx: &mut VisualTestContext) -> WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

fn visible(vcx: &mut VisualTestContext, id: WindowId) -> Vec<LedgeRect> {
    let mut out = Vec::new();
    vcx.update(|_, cx| ledge::visible(id, cx, &mut out));
    out
}

/// A window drawing `scene`, with the store open.
fn open_scene(
    cx: &mut TestAppContext,
    scene: Scene,
) -> (Entity<Scene>, &mut VisualTestContext, WindowId) {
    let (view, vcx) = cx.add_window_view(|_, _| scene);
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    (view, vcx, id)
}

#[gpui::test]
fn a_ledge_registers_its_painted_bounds_and_clip(cx: &mut TestAppContext) {
    let mut scene = Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]);
    scene.clipped = true;
    let (_, vcx, id) = open_scene(cx, scene);
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].bounds,
        Bounds::new(point(px(10.0), px(140.0)), size(px(100.0), px(30.0)))
    );
    assert_eq!(
        got[0].clip,
        Bounds::new(point(px(0.0), px(100.0)), size(px(300.0), px(200.0)))
    );
    assert_eq!(got[0].kind, LedgeKind::Composer);
    assert_eq!(got[0].shape, LedgeShape::Rounded(px(8.0)));
    assert_eq!(got[0].layer, 0);
    assert!(
        got[0].room <= px(40.0),
        "room is clamped to the clip: {:?}",
        got[0].room
    );
}

#[gpui::test]
fn a_cached_owner_keeps_its_ledges(cx: &mut TestAppContext) {
    let child = cx.new(|_| Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]));
    let (parent, vcx) = cx.add_window_view(|_, _| Parent {
        child: Some(child.clone()),
    });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| {
        cx.notify(parent.entity_id());
        cx.notify(child.entity_id());
    });
    draw(vcx);
    assert_eq!(visible(vcx, id).len(), 1);
    // Only the parent draws again: the cached child is reused and does not prepaint.
    for _ in 0..3 {
        vcx.update(|_, cx| cx.notify(parent.entity_id()));
        draw(vcx);
        assert_eq!(visible(vcx, id).len(), 1, "the cached child's ledge stays");
    }
}

#[gpui::test]
fn an_owner_that_redraws_without_it_drops_it(cx: &mut TestAppContext) {
    let (view, vcx, id) = open_scene(
        cx,
        Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]),
    );
    assert_eq!(visible(vcx, id).len(), 1);
    vcx.update(|_, cx| {
        view.update(cx, |scene, cx| {
            scene.items.clear();
            cx.notify();
        })
    });
    draw(vcx);
    assert!(visible(vcx, id).is_empty());
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
}

#[gpui::test]
fn a_released_owner_drops_its_ledges(cx: &mut TestAppContext) {
    let child = cx.new(|_| Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]));
    let (parent, vcx) = cx.add_window_view(|_, _| Parent {
        child: Some(child.clone()),
    });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| {
        cx.notify(parent.entity_id());
        cx.notify(child.entity_id());
    });
    draw(vcx);
    assert_eq!(visible(vcx, id).len(), 1);
    drop(child);
    vcx.update(|_, cx| {
        parent.update(cx, |p, cx| {
            p.child = None;
            cx.notify();
        })
    });
    draw(vcx);
    draw(vcx);
    assert!(
        visible(vcx, id).is_empty(),
        "the released owner's ledge is gone"
    );
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
}

#[cfg(debug_assertions)]
#[gpui::test]
#[should_panic(expected = "ledge::begin")]
fn a_ledge_without_begin_panics_in_debug(cx: &mut TestAppContext) {
    let mut scene = Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]);
    scene.begins = false;
    let _ = open_scene(cx, scene);
}

#[gpui::test]
fn a_covered_ledge_holds_no_snow(cx: &mut TestAppContext) {
    // A dialog's occluder at priority 10 covers the edge of a ledge at layer 0; a popover's ledge at layer 20 is over it.
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Ledge(10.0, 40.0, 100.0, 30.0, 0),
            Item::Ledge(10.0, 40.0, 100.0, 30.0, 20),
            Item::Ledge(500.0, 40.0, 100.0, 30.0, 0),
            Item::Occluder(0.0, 0.0, 300.0, 300.0, 10),
        ]),
    );
    let got = visible(vcx, id);
    let layers: Vec<usize> = got.iter().map(|l| l.layer).collect();
    assert_eq!(got.len(), 2, "{layers:?}");
    assert!(
        got.iter().any(|l| l.layer == 20),
        "the ledge over the occluder is visible"
    );
    assert!(
        got.iter()
            .any(|l| l.layer == 0 && l.bounds.origin.x == px(500.0)),
        "a ledge clear of the occluder is visible"
    );
    assert!(
        !got.iter()
            .any(|l| l.layer == 0 && l.bounds.origin.x == px(10.0)),
        "the covered ledge is not"
    );
}

#[gpui::test]
fn a_scrolled_out_ledge_is_not_visible(cx: &mut TestAppContext) {
    let mut scene = Scene::new(vec![
        Item::Ledge(10.0, -60.0, 100.0, 30.0, 0),
        Item::Ledge(10.0, 20.0, 100.0, 30.0, 0),
        Item::Ledge(10.0, 400.0, 100.0, 30.0, 0),
    ]);
    scene.clipped = true;
    let (_, vcx, id) = open_scene(cx, scene);
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1, "only the one inside the clip: {got:?}");
    assert_eq!(got[0].bounds.origin.y, px(120.0));
}

#[gpui::test]
fn narrow_ledges_are_not_ledges(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Ledge(10.0, 40.0, 19.0, 30.0, 0),
            Item::Ledge(100.0, 40.0, 20.0, 30.0, 0),
        ]),
    );
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].bounds.size.width, px(20.0));
}

#[gpui::test]
fn without_open_nothing_is_stored(cx: &mut TestAppContext) {
    let (view, vcx) = cx.add_window_view(|_, _| {
        Scene::new(vec![
            Item::Ledge(10.0, 40.0, 100.0, 30.0, 0),
            Item::Occluder(0.0, 0.0, 50.0, 50.0, 10),
        ])
    });
    let id = window_id(vcx);
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
    assert!(visible(vcx, id).is_empty());
    // After close, too.
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 2);
    vcx.update(|_, cx| ledge::close(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
}

#[gpui::test]
fn clear_and_forget_drop_what_was_left(cx: &mut TestAppContext) {
    let (view, vcx, id) = open_scene(
        cx,
        Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]),
    );
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 1);
    vcx.update(|_, cx| ledge::forget(id, view.entity_id(), cx));
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 1);
    vcx.update(|_, cx| ledge::clear(id, cx));
    assert_eq!(vcx.update(|_, cx| ledge::held(id, cx)), 0);
}

#[test]
fn kinds_have_the_spec_heights() {
    use LedgeKind::*;
    let heights = [
        (VoicePanel, 8.0),
        (Composer, 9.0),
        (Embed, 7.0),
        (CodeBlock, 6.0),
        (Dialog, 8.0),
        (Popover, 8.0),
        (MessageAvatar, 5.0),
        (MemberAvatar, 4.0),
        (ReactionChip, 4.0),
    ];
    for (kind, max) in heights {
        assert_eq!(kind.max(), max, "{kind:?}");
    }
}

/// A padded, bordered host: the ledge and the occluder fill its padding box (inside the 1px border), not its content
/// box, so the padding does not move the edge.
struct Padded;

impl Render for Padded {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(px(50.0))
                    .top(px(60.0))
                    .w(px(200.0))
                    .h(px(100.0))
                    .p(px(10.0))
                    .border_1()
                    .child(ledge::ledge(
                        LedgeKind::Embed,
                        LedgeShape::Rounded(px(6.0)),
                        px(40.0),
                        0,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(400.0))
                    .top(px(60.0))
                    .w(px(200.0))
                    .h(px(100.0))
                    .child(ledge::ledge(
                        LedgeKind::Embed,
                        LedgeShape::Rounded(px(6.0)),
                        px(40.0),
                        0,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(400.0))
                    .top(px(60.0))
                    .w(px(200.0))
                    .h(px(100.0))
                    .p(px(10.0))
                    .border_1()
                    .child(ledge::occluder(5)),
            )
    }
}

#[gpui::test]
fn a_ledge_sits_on_its_hosts_outer_edge_whatever_its_padding(cx: &mut TestAppContext) {
    let (view, vcx) = cx.add_window_view(|_, _| Padded);
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    let outer = Bounds::new(point(px(51.0), px(61.0)), size(px(198.0), px(98.0)));
    let got = visible(vcx, id);
    assert_eq!(
        got.len(),
        1,
        "the padded occluder covers the ledge under it, from the host's edge: {got:?}"
    );
    assert_eq!(got[0].bounds, outer, "the ledge fills the padding box");
}

#[gpui::test]
fn a_live_emoji_picker_registers_without_a_panic(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::reactions::picker::{EmojiPicker, PickerLabels};
    use std::rc::Rc;
    cx.update(gpui_component::init);
    let labels = PickerLabels {
        label: "Pick an emoji".into(),
        search: "Search".into(),
        tone: "Skin tone".into(),
        empty: "Nothing".into(),
        section: Rc::new(|_| "Section".into()),
        tone_name: Rc::new(|_| "Tone".into()),
        count: Rc::new(|n| format!("{n} emoji")),
        custom: Rc::new(|n| format!("custom {n}").into()),
    };
    /// The picker under a 40 px bar, as it sits in the shell (at the window's top it has no room above it).
    struct Under(Entity<EmojiPicker>);
    impl Render for Under {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().pt(px(40.0)).child(self.0.clone())
        }
    }
    let (host, vcx) = cx.add_window_view(|window, cx| {
        let picker = cx.new(|cx| {
            EmojiPicker::new(
                "picker",
                labels,
                None,
                Rc::new(|_, _| Vec::new()),
                Rc::new(|_, _, _| Vec::new()),
                window,
                cx,
            )
        });
        Under(picker)
    });
    let view = host.read_with(vcx, |h, _| h.0.clone());
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    let got = visible(vcx, id);
    assert!(
        got.iter().any(|l| l.kind == LedgeKind::Popover),
        "the picker's panel is a popover ledge: {got:?}"
    );
}

/// A ledge resting just under the top of a scroll container wider than itself has next to no room (its pile would grow
/// over the header), not its whole room. (The host's own clip, as wide as the ledge, is another matter: unit-tested in
/// `ledge.rs`.)
#[gpui::test]
fn a_ledge_just_under_a_lists_top_has_no_room(cx: &mut TestAppContext) {
    let mut scene = Scene::new(vec![Item::Ledge(10.0, 0.3, 100.0, 30.0, 0)]);
    scene.clipped = true;
    let (_, vcx, id) = open_scene(cx, scene);
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].room <= px(0.5), "room {:?}", got[0].room);
}

/// A ledge at the window's top has no room above it for snow: it is not a ledge, and one with a few pixels is clamped.
#[gpui::test]
fn the_room_is_at_most_the_windows_own(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Ledge(10.0, 0.0, 100.0, 30.0, 0),
            Item::Ledge(200.0, 0.4, 100.0, 30.0, 0),
            Item::Ledge(400.0, 5.0, 100.0, 30.0, 0),
        ]),
    );
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].room, px(5.0));
}

fn solids_of(vcx: &mut VisualTestContext, id: WindowId) -> Vec<Bounds<gpui::Pixels>> {
    let mut out = Vec::new();
    vcx.update(|_, cx| ledge::solids(id, cx, &mut out));
    out
}

/// A ledge host is a solid box (its whole box, not only its top edge); one under an occluder of a higher layer is not, and a
/// full-screen host at the window's top is one although it holds no snow of its own.
#[gpui::test]
fn a_host_is_a_solid_box_unless_something_covers_it(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]),
    );
    assert_eq!(
        solids_of(vcx, id),
        vec![Bounds::new(
            point(px(10.0), px(40.0)),
            size(px(100.0), px(30.0))
        )]
    );
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Ledge(10.0, 40.0, 100.0, 30.0, 0),
            Item::Occluder(0.0, 20.0, 300.0, 100.0, 1),
        ]),
    );
    assert!(solids_of(vcx, id).is_empty(), "a hidden card is not solid");
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![Item::Ledge(0.0, 0.0, 1280.0, 800.0, 0)]),
    );
    assert!(visible(vcx, id).is_empty(), "no snow room above the window");
    assert_eq!(solids_of(vcx, id).len(), 1, "but it is a box");
}

/// I1: a host whose top is scrolled out of its clip is still a box, as the part that shows.
#[gpui::test]
fn a_host_scrolled_past_its_top_is_a_box_as_far_as_it_shows(cx: &mut TestAppContext) {
    let mut scene = Scene::new(vec![Item::Ledge(10.0, -20.0, 100.0, 100.0, 0)]);
    scene.clipped = true;
    let (_, vcx, id) = open_scene(cx, scene);
    assert!(
        visible(vcx, id).is_empty(),
        "its top edge is out of view: no snow"
    );
    // The scene's clip box is (0, 100)-(300, 300); the host spans window y 80..180: 100..180 shows.
    assert_eq!(
        solids_of(vcx, id),
        vec![Bounds::new(
            point(px(10.0), px(100.0)),
            size(px(100.0), px(80.0))
        )]
    );
}

/// I2: an overlay over only the top strip of a host leaves the rest of it solid.
#[gpui::test]
fn an_overlay_over_a_top_strip_leaves_the_host_solid(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Ledge(10.0, 40.0, 100.0, 100.0, 0),
            Item::Occluder(0.0, 20.0, 300.0, 40.0, 1),
        ]),
    );
    assert!(visible(vcx, id).is_empty(), "its edge is covered: no snow");
    assert_eq!(solids_of(vcx, id).len(), 1, "the card is still a box");
}

/// M8: the rail is a wall: a ledge at its edge is kept, one in it is dropped.
#[gpui::test]
fn a_ledge_in_the_rail_is_dropped_and_one_at_its_edge_kept(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Region(0.0, 0.0, 56.0, 800.0, ledge::RegionKind::Rail),
            Item::Ledge(56.0, 100.0, 100.0, 30.0, 0),
            Item::Ledge(55.0, 200.0, 100.0, 30.0, 0),
        ]),
    );
    let kept = visible(vcx, id);
    assert_eq!(kept.len(), 1);
    assert_eq!(f32::from(kept[0].bounds.origin.x), 56.0);
    assert_eq!(
        vcx.update(|_, cx| ledge::exclusions(id, cx)),
        (0.0, Some(56.0))
    );
}

/// I3: a window-wide overlay covers the bar and the rail: no ceiling and no wall, and a ledge in the overlay's own layer
/// keeps its snow where the rail would be.
#[gpui::test]
fn a_window_wide_overlay_leaves_no_ghost_rail_or_bar(cx: &mut TestAppContext) {
    let (_, vcx, id) = open_scene(
        cx,
        Scene::new(vec![
            Item::Region(0.0, 0.0, 56.0, 800.0, ledge::RegionKind::Rail),
            Item::Region(0.0, 0.0, 1280.0, 44.0, ledge::RegionKind::TopBar),
            Item::Occluder(0.0, 0.0, 5000.0, 5000.0, 1),
            Item::Ledge(10.0, 100.0, 100.0, 30.0, 1),
        ]),
    );
    assert_eq!(vcx.update(|_, cx| ledge::exclusions(id, cx)), (0.0, None));
    assert_eq!(
        visible(vcx, id).len(),
        1,
        "the settings ledge keeps its snow"
    );
}

/// A host fading at `inner` inside a list fading at `outer`, with a ledge of `layer`.
struct Fading {
    outer: f32,
    inner: f32,
    layer: usize,
}

impl Render for Fading {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div().size_full().opacity(self.outer).child(
            div()
                .absolute()
                .left(px(10.0))
                .top(px(40.0))
                .w(px(100.0))
                .h(px(30.0))
                .opacity(self.inner)
                .child(ledge::ledge(
                    LedgeKind::Embed,
                    LedgeShape::Rounded(px(6.0)),
                    px(40.0),
                    self.layer,
                )),
        )
    }
}

fn faded(cx: &mut TestAppContext, outer: f32, inner: f32, layer: usize) -> f32 {
    let (view, vcx) = cx.add_window_view(|_, _| Fading {
        outer,
        inner,
        layer,
    });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    vcx.update(|_, cx| cx.notify(view.entity_id()));
    draw(vcx);
    let got = visible(vcx, id);
    assert_eq!(got.len(), 1, "a faint host's ledge is still there");
    got[0].opacity
}

#[gpui::test]
fn a_ledge_is_as_faint_as_its_host_is_drawn(cx: &mut TestAppContext) {
    assert_eq!(faded(cx, 1.0, 1.0, 0), 1.0);
    assert_eq!(
        faded(cx, 0.5, 0.5, 0),
        0.25,
        "the list's fade times the row's"
    );
    assert_eq!(faded(cx, 1.0, 0.0, 0), 0.0, "a row that has not started");
}

/// Review focus 1: what sits on a dialog is painted inside the dialog's own fade.
#[gpui::test]
fn an_overlays_ledge_is_not_faded_a_second_time(cx: &mut TestAppContext) {
    assert_eq!(faded(cx, 1.0, 0.5, 1), 1.0);
}

/// A cached view whose parent fades leaves its ledge anew at each step.
struct FadingParent {
    child: Entity<Scene>,
    opacity: f32,
}

impl Render for FadingParent {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ledge::begin(window, cx);
        div().size_full().opacity(self.opacity).child(
            AnyView::from(self.child.clone()).cached(gpui::StyleRefinement::default().size_full()),
        )
    }
}

#[gpui::test]
fn a_cached_views_ledge_follows_its_parents_fade(cx: &mut TestAppContext) {
    let child = cx.new(|_| Scene::new(vec![Item::Ledge(10.0, 40.0, 100.0, 30.0, 0)]));
    let (parent, vcx) = cx.add_window_view(|_, _| FadingParent {
        child: child.clone(),
        opacity: 0.25,
    });
    vcx.simulate_resize(size(px(1280.0), px(800.0)));
    let id = window_id(vcx);
    vcx.update(|_, cx| ledge::open(id, cx));
    for opacity in [0.25, 0.75, 1.0] {
        vcx.update(|window, cx| {
            parent.update(cx, |p, cx| {
                p.opacity = opacity;
                cx.notify();
            });
            if opacity == 0.25 {
                // The store has just opened: every view leaves its ledges in it.
                window.refresh();
            }
        });
        draw(vcx);
        assert_eq!(visible(vcx, id)[0].opacity, opacity);
    }
}
