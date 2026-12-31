//! The vendored GPUI's DILLA PATCHes that only a window can show (core/vendor/README.md): the layout-unit rules and the
//! edge snap have their table tests in `dilla-desktop-ui/src/metrics.rs`; these draw a box and look at what the window did.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement, Pixels, Render, Styled, TestAppContext, Window, div, px,
};

/// A box that records its laid-out size (`Window::laid_out_size`) and its snapped bounds.
struct Probe {
    seen: Rc<Cell<Option<(f32, f32)>>>,
    style: gpui::StyleRefinement,
    /// Asks for the laid-out size in paint, where it may not be asked (review L m6).
    in_paint: bool,
}

impl IntoElement for Probe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Styled for Probe {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

impl Element for Probe {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        use gpui::Refineable as _;
        let mut style = gpui::Style::default();
        style.refine(&self.style);
        let id = window.request_layout(style, [], cx);
        (id, id)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut LayoutId,
        window: &mut Window,
        _: &mut App,
    ) {
        if self.in_paint {
            return;
        }
        let laid_out = f32::from(window.laid_out_size(*layout).width);
        self.seen
            .set(Some((laid_out, f32::from(bounds.size.width))));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        if self.in_paint {
            let laid_out = f32::from(window.laid_out_size(*layout).width);
            self.seen
                .set(Some((laid_out, f32::from(bounds.size.width))));
        }
    }
}

struct Host {
    seen: Rc<Cell<Option<(f32, f32)>>>,
    in_paint: bool,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let probe = Probe {
            seen: self.seen.clone(),
            style: gpui::StyleRefinement::default(),
            in_paint: self.in_paint,
        }
        .absolute()
        .left(px(100.5))
        .top(px(10.0))
        .w(px(54.609375))
        .h(px(20.0));
        div().size_full().relative().child(probe)
    }
}

/// Task 28: `Window::laid_out_size` answers the box as laid out (on the layout unit), not as its edges snap: a box at x
/// 100.5, 54.609375 wide, paints 54 px (101 to 155) at scale 2, and is laid out 54.609375 wide (what Chromium decides
/// its text's ellipsis against).
#[gpui::test]
fn laid_out_size_is_the_unsnapped_box(cx: &mut TestAppContext) {
    let seen = Rc::new(Cell::new(None));
    let host_seen = seen.clone();
    let (_, vcx) = cx.add_window_view(move |_, _| Host {
        seen: host_seen,
        in_paint: false,
    });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let (laid_out, painted) = seen.get().expect("the probe drew");
    assert_eq!(laid_out, 54.609375);
    assert_eq!(painted, 54.0);
}

/// Review L m6: `laid_out_size` is a prepaint read, as its sibling `layout_bounds` is: asked in paint, a debug build
/// says so.
#[cfg(debug_assertions)]
#[gpui::test]
#[should_panic(expected = "can only be called during request_layout, or prepaint")]
fn laid_out_size_is_asked_in_prepaint_only(cx: &mut TestAppContext) {
    let seen = Rc::new(Cell::new(None));
    let (_, vcx) = cx.add_window_view(move |_, _| Host {
        seen,
        in_paint: true,
    });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

/// A clickable box laid out at x 100.5, y 10.5, 54.609375 x 20 (it paints 101..155 x 11..31 at scale 2).
struct Clickable {
    clicks: Rc<Cell<u32>>,
}

impl Render for Clickable {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        let clicks = self.clicks.clone();
        div().size_full().relative().child(
            div()
                .id("target")
                .absolute()
                .left(px(100.5))
                .top(px(10.5))
                .w(px(54.609375))
                .h(px(20.0))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, _| {
                    clicks.set(clicks.get() + 1)
                }),
        )
    }
}

/// Task 28 (T6c review m5): the edge snap moves the hit box with the painted box: a pointer lands on a box exactly where
/// the box paints (101..155, 11..31), not where it was laid out (100.5..155.11, 10.5..30.5).
#[gpui::test]
fn hit_bounds_are_the_painted_bounds(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let (_, vcx) = cx.add_window_view(move |_, _| Clickable { clicks: c });
    vcx.update(|window, _| {
        assert_eq!(window.scale_factor(), 2.0, "the test platform's scale");
        window.refresh();
    });
    vcx.run_until_parked();
    let mut lands = |x: f32, y: f32| {
        let before = clicks.get();
        vcx.simulate_mouse_down(
            gpui::point(px(x), px(y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        vcx.simulate_mouse_up(
            gpui::point(px(x), px(y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        clicks.get() > before
    };
    // Inside the laid-out box, outside the painted one: no hit.
    assert!(!lands(100.75, 20.0), "left of the painted edge");
    assert!(!lands(155.05, 20.0), "right of the painted edge");
    assert!(!lands(120.0, 10.75), "above the painted edge");
    // Inside the painted box, at its edges: a hit.
    assert!(lands(101.25, 20.0));
    assert!(lands(154.75, 20.0));
    assert!(lands(120.0, 11.25));
    assert!(lands(120.0, 30.75));
    assert!(!lands(120.0, 31.25), "below the painted edge");
}

/// Task 28 (T6c review m5; final review I7): the dashed-border patch of the vendored wgpu shader (core/vendor/README.md,
/// "gpui-pre-wgpu 0.3.12") is in place: a thin border (under 3 CSS px, Blink's threshold, so the device width over the
/// scene's scale factor) dashes 3 widths on and 2 off, as Blink's StrokeData does; a thicker one keeps upstream's 2 on, 1
/// off. The shader runs on the GPU only (the parity screens that draw a dashed edge pin its pixels); this pins the
/// pattern the shader computes, and mirrors it.
#[test]
fn the_dashed_border_follows_blink_s_pattern() {
    let shader = include_str!("../../../../core/vendor/gpui-pre-wgpu/src/shaders.wgsl");
    let wgsl: String = shader.split_whitespace().collect::<Vec<_>>().join(" ");
    for line in [
        "scale_factor: f32,",
        "max(max(quad.border_widths.top, quad.border_widths.bottom), max(quad.border_widths.left, quad.border_widths.right)) / max(globals.scale_factor, 1e-3) < 3.0;",
        "let dash_length_per_width = select(2.0, 3.0, thin);",
        "let dash_gap_per_width = select(1.0, 2.0, thin);",
        "let dash_period_per_width = dash_length_per_width + dash_gap_per_width;",
    ] {
        assert!(wgsl.contains(line), "the shader computes: {line}");
    }
    let renderer = include_str!("../../../../core/vendor/gpui-pre-wgpu/src/wgpu_renderer.rs");
    assert!(
        renderer.contains("scene.scale_factor"),
        "the renderer hands the shader the scene's scale"
    );
    // The pattern (dash, gap) in device px for a border `w` device px wide at `scale`, as the shader selects it.
    let pattern = |w: f32, scale: f32| {
        let thin = w / scale < 3.0;
        let (on, off) = if thin { (3.0, 2.0) } else { (2.0, 1.0) };
        (on * w, off * w)
    };
    // The web's 1px dashed border at scale 2: 6 device px on, 4 off (Blink: 3 css px on, 2 off).
    assert_eq!(pattern(2.0, 2.0), (6.0, 4.0));
    assert_eq!(pattern(1.0, 1.0), (3.0, 2.0));
    // A 2px border (the drop overlay's) and a 1.5px one at scale 2, and a 1px one at scale 3: still thin in CSS px.
    assert_eq!(pattern(4.0, 2.0), (12.0, 8.0));
    assert_eq!(pattern(3.0, 2.0), (9.0, 6.0));
    assert_eq!(pattern(3.0, 3.0), (9.0, 6.0));
    assert_eq!(
        pattern(6.0, 2.0),
        (12.0, 6.0),
        "a 3px border keeps upstream's"
    );
}

/// Two focusable boxes with clicks: `own` also handles Enter and Space on key-down itself (stopping propagation, as the
/// member row, the rail and the channel rows do); `plain` has only its click.
struct Activation {
    own_clicks: Rc<Cell<u32>>,
    own_keys: Rc<Cell<u32>>,
    plain_clicks: Rc<Cell<u32>>,
    own: gpui::FocusHandle,
    plain: gpui::FocusHandle,
}

impl Render for Activation {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        use gpui::StatefulInteractiveElement as _;
        let (own_clicks, own_keys, plain_clicks) = (
            self.own_clicks.clone(),
            self.own_keys.clone(),
            self.plain_clicks.clone(),
        );
        div()
            .size_full()
            .child(
                div()
                    .id("own")
                    .size(px(20.0))
                    .track_focus(&self.own)
                    .on_click(move |_, _, _| own_clicks.set(own_clicks.get() + 1))
                    .on_key_down(move |e: &gpui::KeyDownEvent, _, cx| {
                        if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                            own_keys.set(own_keys.get() + 1);
                            cx.stop_propagation();
                        }
                    }),
            )
            .child(
                div()
                    .id("plain")
                    .size(px(20.0))
                    .track_focus(&self.plain)
                    .on_click(move |_, _, _| plain_clicks.set(plain_clicks.get() + 1)),
            )
    }
}

fn press_and_release(vcx: &mut gpui::VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap_or_else(|_| panic!("{key} is a key"));
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

/// Task 28 wave 2 (T28 parity review I4): an element that handles Enter or Space on key-down itself (stopping
/// propagation) is not also clicked by the key-up, so a toggle (the member row's card) does not open and close again; an
/// element with only a click is still clicked once by Enter and by Space, as a browser's activation behaviour runs only
/// for a keydown whose default was not prevented.
#[gpui::test]
fn a_key_down_the_element_handles_does_not_also_click(cx: &mut TestAppContext) {
    let own_clicks = Rc::new(Cell::new(0));
    let own_keys = Rc::new(Cell::new(0));
    let plain_clicks = Rc::new(Cell::new(0));
    let (oc, ok, pc) = (own_clicks.clone(), own_keys.clone(), plain_clicks.clone());
    let (view, vcx) = cx.add_window_view(move |_, cx| Activation {
        own_clicks: oc,
        own_keys: ok,
        plain_clicks: pc,
        own: cx.focus_handle(),
        plain: cx.focus_handle(),
    });
    vcx.update(|window, cx| {
        let own = view.read(cx).own.clone();
        window.focus(&own, cx);
    });
    vcx.run_until_parked();
    for key in ["enter", "space"] {
        press_and_release(vcx, key);
    }
    assert_eq!(own_keys.get(), 2, "the element's own key-down ran");
    assert_eq!(own_clicks.get(), 0, "and the key-up did not click it too");
    vcx.update(|window, cx| {
        let plain = view.read(cx).plain.clone();
        window.focus(&plain, cx);
    });
    vcx.run_until_parked();
    press_and_release(vcx, "enter");
    assert_eq!(plain_clicks.get(), 1, "Enter clicks a plain element once");
    press_and_release(vcx, "space");
    assert_eq!(plain_clicks.get(), 2, "and so does Space");
}

/// The member list (I4): Enter on a focused member row opens its card and leaves it open (the row toggles the card, so
/// a second activation from the key-up closed it again).
struct Members {
    card: Rc<Cell<bool>>,
}

impl Render for Members {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use dilla_desktop_ui::components::Presence;
        use dilla_desktop_ui::components::members::{GroupKind, ListGroup, ListMember, MemberList};
        let card = self.card.clone();
        div().size_full().child(
            MemberList::new(
                "members",
                vec![ListGroup {
                    id: "online".into(),
                    kind: GroupKind::Online,
                    title: "online".into(),
                    color: None,
                    members: vec![ListMember {
                        id: "ada".into(),
                        name: "ada".into(),
                        is_owner: false,
                        is_bot: false,
                        status: "".into(),
                        color: None,
                        presence: Some(Presence::Online),
                        picture: None,
                        voice: None,
                        in_channel: None,
                        said: "ada".into(),
                    }],
                }],
            )
            .on_open(move |_, _, _| card.set(!card.get())),
        )
    }
}

#[gpui::test]
fn enter_on_a_member_row_leaves_its_card_open(cx: &mut TestAppContext) {
    let card = Rc::new(Cell::new(false));
    let c = card.clone();
    let (_, vcx) = cx.add_window_view(move |_, _| Members { card: c });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    // The list is one tab stop: its first row.
    vcx.update(|window, cx| window.focus_next(cx));
    vcx.run_until_parked();
    press_and_release(vcx, "enter");
    assert!(card.get(), "the card is open after Enter");
    press_and_release(vcx, "enter");
    assert!(!card.get(), "a second Enter closes it");
}

/// A box of 13px text at 1.5 that records the window's line height inside it.
struct LineHeight {
    seen: Rc<Cell<f32>>,
}

impl Render for LineHeight {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        div()
            .size_full()
            .text_size(px(13.0))
            .line_height(gpui::relative(1.5))
            .child(
                gpui::canvas(
                    move |_, window, _| seen.set(f32::from(window.line_height())),
                    |_, _, _, _| {},
                )
                .size_full(),
            )
    }
}

/// Task 28 wave 2 (the bio textarea's residue): at a whole scale the window's line height lies on Chromium's layout unit,
/// so gpui-component's textarea lays 13px lines at 1.5 19.5px apart as the web's `<textarea>` does (upstream: 20).
#[gpui::test]
fn the_line_height_lies_on_the_layout_unit(cx: &mut TestAppContext) {
    let seen = Rc::new(Cell::new(0.0));
    let s = seen.clone();
    let (_, vcx) = cx.add_window_view(move |_, _| LineHeight { seen: s });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    // The test window is at scale 2 (the reference's scale).
    assert_eq!(vcx.update(|window, _| window.scale_factor()), 2.0);
    assert_eq!(seen.get(), 19.5);
    // Wave 2 review IJ m1: at a whole scale 1 too; at a fractional scale upstream's rounding stays (1.5 keeps 20).
    vcx.simulate_scale_factor_change(1.0);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_eq!(seen.get(), 19.5, "scale 1");
    vcx.simulate_scale_factor_change(1.5);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_eq!(
        seen.get(),
        20.0,
        "a fractional scale keeps upstream's whole px"
    );
}

/// An element whose key-down only prevents the default (no stop of propagation) is not clicked by the key-up either: the
/// README's activation rule counts both (wave 2 review IJ m1).
struct PreventDefault {
    clicks: Rc<Cell<u32>>,
    keys: Rc<Cell<u32>>,
    focus: gpui::FocusHandle,
}

impl Render for PreventDefault {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        use gpui::StatefulInteractiveElement as _;
        let (clicks, keys) = (self.clicks.clone(), self.keys.clone());
        div().size_full().child(
            div()
                .id("prevented")
                .size(px(20.0))
                .track_focus(&self.focus)
                .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                .on_key_down(move |e: &gpui::KeyDownEvent, window, _| {
                    if e.keystroke.key == "enter" {
                        keys.set(keys.get() + 1);
                        window.prevent_default();
                    }
                }),
        )
    }
}

#[gpui::test]
fn a_key_down_that_prevents_the_default_does_not_also_click(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let keys = Rc::new(Cell::new(0));
    let (c, k) = (clicks.clone(), keys.clone());
    let (view, vcx) = cx.add_window_view(move |_, cx| PreventDefault {
        clicks: c,
        keys: k,
        focus: cx.focus_handle(),
    });
    vcx.update(|window, cx| {
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    vcx.run_until_parked();
    press_and_release(vcx, "enter");
    assert_eq!(keys.get(), 1, "the element's own key-down ran");
    assert_eq!(clicks.get(), 0, "and the key-up did not click it");
    press_and_release(vcx, "space");
    assert_eq!(clicks.get(), 1, "Space, not prevented, still clicks");
}

/// Final review I7: the scene says the scale it was painted at, so the wgpu renderer measures a dashed border's width in
/// logical (CSS) px, Blink's unit for its thin-stroke dash ratio, whatever the scale.
#[gpui::test]
fn the_scene_carries_the_scale_it_was_painted_at(cx: &mut TestAppContext) {
    let seen = Rc::new(Cell::new(None));
    let (_, vcx) = cx.add_window_view(move |_, _| Host {
        seen,
        in_paint: false,
    });
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let (painted, scale) =
        vcx.update(|window, _| (window.painted_scale_factor(), window.scale_factor()));
    assert!(scale > 0.0);
    assert_eq!(painted, scale);
}

/// A window with one named button, as the instances picker's Continue is.
struct Labelled;

impl Render for Labelled {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        use gpui::StatefulInteractiveElement as _;
        div().size_full().child(
            div()
                .id("continue")
                .size(px(40.0))
                .role(gpui::Role::Button)
                .aria_label("Continue"),
        )
    }
}

/// The sixth change (core/vendor/README.md, "gpui-pre 0.3.12"): a macOS window's AccessKit adapter activates inside the
/// first accessibility query and answers it with what the activation callback hands over. Upstream handed over the
/// root alone, so VoiceOver and an AX walker saw the window as one empty AXGroup. A window that builds before
/// activation (macOS, Windows) hands over the last frame's whole tree, its button included.
#[gpui::test]
fn activation_hands_a_lazy_adapter_the_whole_tree(cx: &mut TestAppContext) {
    let (_, vcx) = cx.add_window_view(|_, _| Labelled);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    // A window that waits for activation (Linux, and upstream everywhere) has only the root to hand over. On macOS and
    // Windows the patch builds from the first frame by default, so there the tree already holds the button.
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let upstream = vcx.update(|window, _| window.a11y_tree_for_activation());
        assert_eq!(upstream.nodes.len(), 1, "the root alone: {upstream:?}");
    }

    vcx.update(|window, _| window.build_a11y_before_activation_for_test());
    vcx.run_until_parked();
    let handed = vcx.update(|window, _| window.a11y_tree_for_activation());
    let button = handed
        .nodes
        .iter()
        .find(|(_, node)| node.role() == gpui::Role::Button)
        .map(|(_, node)| node.label().map(str::to_owned));
    assert_eq!(button, Some(Some("Continue".to_owned())), "{handed:?}");
}

/// A focusable box with a click that handles Escape on key-down itself (stopping propagation, as a dialog's or a
/// popover's own Escape does).
struct EscapeGuard {
    clicks: Rc<Cell<u32>>,
    escapes: Rc<Cell<u32>>,
    focus: gpui::FocusHandle,
}

impl Render for EscapeGuard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        use gpui::StatefulInteractiveElement as _;
        let (clicks, escapes) = (self.clicks.clone(), self.escapes.clone());
        div().size_full().child(
            div()
                .id("guard")
                .size(px(20.0))
                .track_focus(&self.focus)
                .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                .on_key_down(move |e: &gpui::KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        escapes.set(escapes.get() + 1);
                        cx.stop_propagation();
                    }
                }),
        )
    }
}

/// Final review M2: a key-down between an activation key's down and up cancels the activation, as upstream's and a
/// browser's do, even when the element handles that key-down itself: Space down, Escape down (handled, propagation
/// stopped), Space up (Escape still held) clicks nothing. Space down and up alone still clicks.
#[gpui::test]
fn a_handled_key_down_between_cancels_an_armed_activation(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let escapes = Rc::new(Cell::new(0));
    let (c, e) = (clicks.clone(), escapes.clone());
    let (view, vcx) = cx.add_window_view(move |_, cx| EscapeGuard {
        clicks: c,
        escapes: e,
        focus: cx.focus_handle(),
    });
    vcx.update(|window, cx| {
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    vcx.run_until_parked();
    let down = |vcx: &mut gpui::VisualTestContext, key: &'static str| {
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.run_until_parked();
    };
    let up = |vcx: &mut gpui::VisualTestContext, key: &'static str| {
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
        vcx.run_until_parked();
    };
    // Escape is still held when Space comes up (a key-up of another key cancels on its own).
    down(vcx, "space");
    down(vcx, "escape");
    up(vcx, "space");
    up(vcx, "escape");
    assert_eq!(escapes.get(), 1, "the element handled Escape");
    assert_eq!(
        clicks.get(),
        0,
        "and the Space it interrupted did not click"
    );
    press_and_release(vcx, "space");
    assert_eq!(clicks.get(), 1, "Space alone still clicks");
}

/// gpui-pre-linux's DILLA PATCH (Package 9): AltGr's state, which gpui's `Modifiers` cannot carry, is kept for the app on
/// the thread that handles the keyboard, starting let go.
#[cfg(target_os = "linux")]
#[test]
fn altgr_s_state_is_kept_for_the_app() {
    assert!(!gpui_linux::level3_shift_active(), "let go at the start");
    gpui_linux::set_level3_shift_active(true);
    assert!(gpui_linux::level3_shift_active());
    let other = std::thread::spawn(gpui_linux::level3_shift_active)
        .join()
        .unwrap();
    assert!(!other, "kept on its own thread");
    gpui_linux::set_level3_shift_active(false);
    assert!(!gpui_linux::level3_shift_active());
}

/// Every file under `dir`, walked depth-first (no fixed list: a new source file is checked too).
fn files_under(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// `text` with comments and the insides of string and char literals blanked to spaces, newlines kept, so byte offsets
/// and line numbers are unchanged. A `//` inside a string (`"http://"`) starts no comment, and a throw named inside a
/// string or comment is not a throw.
fn masked(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let blank = |out: &mut [u8], from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                let end = b[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(b.len(), |n| i + n);
                blank(&mut out, i, end);
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
                blank(&mut out, i, end);
                i = end;
            }
            q @ (b'"' | b'\'') => {
                let mut j = i + 1;
                while j < b.len() && b[j] != q && b[j] != b'\n' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                let end = j.min(b.len());
                blank(&mut out, i + 1, end);
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// The 1-based lines of `text` that throw a std exception type (parens or brace-init, `std::` or `::std::`, the type
/// possibly on the next line) instead of going through `throw_error`. Comments and string literals are not read.
fn offending_throws(text: &str) -> Vec<usize> {
    const TYPES: [&str; 10] = [
        "runtime_error",
        "logic_error",
        "invalid_argument",
        "domain_error",
        "length_error",
        "out_of_range",
        "range_error",
        "overflow_error",
        "underflow_error",
        "exception",
    ];
    let code = masked(text);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let skip_ws = |mut i: usize| {
        while code.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    };
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = code[from..].windows(5).position(|w| w == b"throw") {
        let start = from + at;
        from = start + 5;
        if start > 0 && word(code[start - 1]) {
            continue;
        }
        let mut i = from;
        if code.get(i).is_some_and(|&c| word(c)) {
            continue; // `throw_error`, `thrower`
        }
        i = skip_ws(i);
        if code[i..].starts_with(b"::") {
            i += 2;
        }
        if code[i..].starts_with(b"std::") {
            i += 5;
        }
        let hit = TYPES.iter().any(|t| {
            code[i..].starts_with(t.as_bytes()) && {
                let j = skip_ws(i + t.len());
                matches!(code.get(j), Some(b'(' | b'{'))
            }
        });
        if hit {
            found.push(1 + code[..start].iter().filter(|&&c| c == b'\n').count());
        }
    }
    found
}

/// The vendored NVIDIA SDK (`src/nvidia/`): its exceptions own their text, so the guard skips it.
fn is_nvidia(path: &std::path::Path) -> bool {
    path.components().any(|c| c.as_os_str() == "nvidia")
}

#[test]
fn offending_throws_flags_std_exceptions_with_parens_or_braces() {
    let bad = "a\nthrow std::runtime_error(\"x\");\nthrow std::logic_error{msg};\n  throw std::invalid_argument(s);\n";
    assert_eq!(offending_throws(bad), vec![2, 3, 4]);
    let ok =
        "throw;\nthrow_error(\"x\");\nthrow OwnedError(s);\n// throw std::runtime_error(\"x\");\n";
    assert!(offending_throws(ok).is_empty());
}

#[test]
fn offending_throws_sees_through_spelling_and_layout() {
    assert_eq!(offending_throws("throw ::std::runtime_error(s);"), vec![1]);
    assert_eq!(
        offending_throws("a;\nthrow\n    std::runtime_error(s);"),
        vec![2]
    );
    assert_eq!(
        offending_throws("x\n\nthrow std::logic_error\n{m};"),
        vec![3]
    );
    assert_eq!(
        offending_throws("f(\"http://x\"); throw std::runtime_error(s);"),
        vec![1],
        "a // inside a string starts no comment"
    );
}

#[test]
fn offending_throws_ignores_comments_and_string_literals() {
    let block =
        "/* throw std::runtime_error(s);\n   throw std::logic_error(s); */\nthrow_error(s);\n";
    assert!(offending_throws(block).is_empty());
    // A string literal that names a throw is not a throw (documented choice: literals are blanked).
    assert!(offending_throws("log(\"throw std::runtime_error(x)\");").is_empty());
    // Line numbers survive a block comment before the throw.
    assert_eq!(
        offending_throws("/* a\nb */\nthrow std::exception{};"),
        vec![3]
    );
}

#[test]
fn nvidia_sources_are_skipped() {
    let root = std::path::Path::new("webrtc-sys");
    assert!(is_nvidia(&root.join("src/nvidia/NvCodecUtils.h")));
    assert!(!is_nvidia(&root.join("src/frame_cryptor.cpp")));
    assert!(!is_nvidia(&root.join("include/livekit/rtc_error.h")));
}

/// The webrtc-sys DILLA PATCH (core/vendor/README.md): on Windows the glue is compiled with
/// `_HAS_EXCEPTIONS=0`, where `std::runtime_error` keeps only a pointer to its message, so a thrown
/// temporary's text was freed before cxx read it. Every throw goes through `throw_error`, which owns it
/// (except the vendored NVIDIA SDK in `src/nvidia/`).
#[test]
fn webrtc_sys_throws_only_owned_errors() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../core/vendor/webrtc-sys");
    let mut files = Vec::new();
    files_under(&root.join("src"), &mut files);
    files_under(&root.join("include"), &mut files);
    assert!(
        files.len() > 20,
        "walked only {} files under {}",
        files.len(),
        root.display()
    );
    let mut sites = Vec::new();
    for file in files
        .iter()
        .filter(|f| !is_nvidia(f.strip_prefix(&root).unwrap()))
    {
        let text = std::fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let text = String::from_utf8_lossy(&text);
        for n in offending_throws(&text) {
            sites.push(format!(
                "{}:{}",
                file.strip_prefix(&root).unwrap().display(),
                n
            ));
        }
    }
    assert!(
        sites.is_empty(),
        "throw livekit_ffi::throw_error(..) instead at:\n{}",
        sites.join("\n")
    );
}
