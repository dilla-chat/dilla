//! The crop dialog (spec 2026-12-15, Setting a picture): the existing form `Dialog` with a square view the picture is moved
//! under, a mask over it (a circle for a person, a rounded square for a server), a zoom slider, and Save and Cancel.
//!
//! [`CropState`] is the model: which square of the source is chosen, in the source's own pixels (the as-displayed,
//! EXIF-oriented ones that `probe` reports). The keys, the drag and the slider all move it; [`CropState::crop`] is what the
//! client crops to. [`CropDialog`] draws it and reports what the person did; the host owns the state.
//!
//! **Keyboard.** Focus starts on the view. Arrows move the chosen square by 2 % of its side, `+`, `=` and `-` zoom by a
//! tenth. Tab goes slider, Save, Cancel (the footer is drawn in that order and laid out Cancel first, Save last); Escape
//! cancels. **Motion.** An animated picture plays in the view; under Reduce Motion the host is handed the still.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, FocusHandle, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, Point,
    RenderImage, RenderOnce, SharedString, Styled, StyledImage, Window, canvas, div, img, px, quad,
};

use super::avatar::AvatarShape;
use super::button::{Button, ButtonSize, ButtonVariant};
use super::dialog::{Dialog, InitialFocus};
use super::voice_settings::slider::Slider;
use crate::a11y::{Accessible, Role};
use crate::metrics::focus_ring;
use crate::text::{line, root_line_height};
use crate::tokens::{color, layout, radius, text};

/// The least and the most zoom, and what a key step moves it by.
pub const ZOOM_MIN: f32 = 1.0;
pub const ZOOM_MAX: f32 = 4.0;
pub const ZOOM_STEP: f32 = 0.1;
/// An arrow moves the chosen square by this share of its side.
pub const PAN_STEP: f32 = 0.02;

/// A square of the source picture, in source pixels: what [`CropState::crop`] answers (the client's own `Crop` has the same
/// three fields; the host converts).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

/// A key the view takes.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum CropKey {
    Left,
    Right,
    Up,
    Down,
    ZoomIn,
    ZoomOut,
}

impl CropKey {
    /// The key a keystroke means, or `None` for one the view leaves alone. `key` is the keystroke's key, `typed` the
    /// character it types: `+` is shift and `=` on most layouts.
    pub fn of(key: &str, typed: Option<&str>) -> Option<Self> {
        match key {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "+" | "=" | "plus" | "add" => Some(Self::ZoomIn),
            "-" | "_" | "minus" | "subtract" => Some(Self::ZoomOut),
            _ => match typed {
                Some("+" | "=") => Some(Self::ZoomIn),
                Some("-" | "\u{2212}") => Some(Self::ZoomOut),
                _ => None,
            },
        }
    }
}

/// The chosen square: its zoom (1.0 is the whole short side) and where its top left sits in the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropState {
    src_w: u32,
    src_h: u32,
    zoom: f32,
    /// The square's top left corner, in source pixels.
    pan: (f32, f32),
}

impl CropState {
    /// The largest square, centred.
    pub fn new(src_w: u32, src_h: u32) -> Self {
        let mut s = Self {
            src_w: src_w.max(1),
            src_h: src_h.max(1),
            zoom: ZOOM_MIN,
            pan: (0.0, 0.0),
        };
        let side = s.side();
        s.pan = ((s.src_w as f32 - side) / 2.0, (s.src_h as f32 - side) / 2.0);
        s
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn source(&self) -> (u32, u32) {
        (self.src_w, self.src_h)
    }

    /// The square's side in source pixels (not yet rounded).
    pub fn side(&self) -> f32 {
        self.src_w.min(self.src_h) as f32 / self.zoom
    }

    /// The square's top left, in source pixels.
    pub fn origin(&self) -> (f32, f32) {
        self.pan
    }

    fn clamp(&mut self) {
        let side = self.side();
        self.pan.0 = self.pan.0.clamp(0.0, (self.src_w as f32 - side).max(0.0));
        self.pan.1 = self.pan.1.clamp(0.0, (self.src_h as f32 - side).max(0.0));
    }

    /// Zooms to `z` (within the range) about the square's centre.
    pub fn set_zoom(&mut self, z: f32) {
        let z = z.clamp(ZOOM_MIN, ZOOM_MAX);
        let before = self.side();
        let centre = (self.pan.0 + before / 2.0, self.pan.1 + before / 2.0);
        self.zoom = z;
        let after = self.side();
        self.pan = (centre.0 - after / 2.0, centre.1 - after / 2.0);
        self.clamp();
    }

    /// A key: an arrow moves the square by [`PAN_STEP`] of its side, `+` and `-` zoom by [`ZOOM_STEP`].
    pub fn key(&mut self, k: CropKey) {
        let step = self.side() * PAN_STEP;
        match k {
            CropKey::Left => self.pan.0 -= step,
            CropKey::Right => self.pan.0 += step,
            CropKey::Up => self.pan.1 -= step,
            CropKey::Down => self.pan.1 += step,
            CropKey::ZoomIn | CropKey::ZoomOut => {
                // Steps of a tenth from a tenth: no float drift to 3.9999.
                let tenths = (self.zoom * 10.0).round();
                let next = if k == CropKey::ZoomIn {
                    tenths + 1.0
                } else {
                    tenths - 1.0
                };
                self.set_zoom(next / 10.0);
                return;
            }
        }
        self.clamp();
    }

    /// The picture follows a drag of `(dx, dy)` view pixels in a view `view_side` pixels wide: the square moves the other way.
    pub fn drag(&mut self, dx: f32, dy: f32, view_side: f32) {
        if view_side <= 0.0 {
            return;
        }
        let scale = self.side() / view_side;
        self.pan.0 -= dx * scale;
        self.pan.1 -= dy * scale;
        self.clamp();
    }

    /// The chosen square in whole source pixels, inside the source.
    pub fn crop(&self) -> CropRect {
        let side = (self.side().round() as u32).clamp(1, self.src_w.min(self.src_h));
        let x = (self.pan.0.round().max(0.0) as u32).min(self.src_w - side);
        let y = (self.pan.1.round().max(0.0) as u32).min(self.src_h - side);
        CropRect { x, y, side }
    }
}

/// The slider's scale: tenths of zoom.
fn tenths(zoom: f32) -> i32 {
    (zoom * 10.0).round() as i32
}

type KeyHandler = Rc<dyn Fn(CropKey, &mut Window, &mut App) + 'static>;
type DragHandler = Rc<dyn Fn(f32, f32, f32, &mut Window, &mut App) + 'static>;
type ZoomHandler = Rc<dyn Fn(f32, &mut Window, &mut App) + 'static>;
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
/// The automation build's probe: laid over a control by its id (`crop-view`, `crop-zoom`, `crop-save`, `crop-cancel`) with the
/// control's focus handle, so a test finds it and knows when it holds the focus.
pub type Probe = Rc<dyn Fn(&'static str, &FocusHandle) -> gpui::AnyElement + 'static>;

/// The corner of a server's mask, as a share of the view (the rail tile's `--r-xl` on its 38px box, rounded up).
const SERVER_MASK_SHARE: f32 = 0.28;

#[derive(IntoElement)]
pub struct CropDialog {
    id: &'static str,
    title: SharedString,
    zoom_label: SharedString,
    hint: SharedString,
    save_label: SharedString,
    cancel_label: SharedString,
    shape: AvatarShape,
    /// What the view shows: the whole source scaled down, its frames when it plays.
    image: Arc<RenderImage>,
    state: CropState,
    busy: bool,
    on_key: Option<KeyHandler>,
    on_drag: Option<DragHandler>,
    on_zoom: Option<ZoomHandler>,
    on_save: Option<CloseHandler>,
    on_cancel: Option<CloseHandler>,
    probe: Option<Probe>,
}

impl CropDialog {
    pub fn new(
        id: &'static str,
        title: impl Into<SharedString>,
        image: Arc<RenderImage>,
        state: CropState,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            zoom_label: SharedString::default(),
            hint: SharedString::default(),
            save_label: SharedString::default(),
            cancel_label: SharedString::default(),
            shape: AvatarShape::Circle,
            image,
            state,
            busy: false,
            on_key: None,
            on_drag: None,
            on_zoom: None,
            on_save: None,
            on_cancel: None,
            probe: None,
        }
    }

    /// See [`Probe`].
    pub fn probe(mut self, probe: Probe) -> Self {
        self.probe = Some(probe);
        self
    }

    /// The strings: the slider's name, the hint under the view, Save and Cancel.
    pub fn labels(
        mut self,
        zoom: impl Into<SharedString>,
        hint: impl Into<SharedString>,
        save: impl Into<SharedString>,
        cancel: impl Into<SharedString>,
    ) -> Self {
        self.zoom_label = zoom.into();
        self.hint = hint.into();
        self.save_label = save.into();
        self.cancel_label = cancel.into();
        self
    }

    /// `Circle` for a person, `Server` for a server's icon.
    pub fn shape(mut self, shape: AvatarShape) -> Self {
        self.shape = shape;
        self
    }

    /// A save in progress: Save and the controls rest, and the dialog does not close.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn on_key(mut self, f: impl Fn(CropKey, &mut Window, &mut App) + 'static) -> Self {
        self.on_key = Some(Rc::new(f));
        self
    }

    /// A drag of the view: `(dx, dy, view_side)` in pixels.
    pub fn on_drag(mut self, f: impl Fn(f32, f32, f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_drag = Some(Rc::new(f));
        self
    }

    pub fn on_zoom(mut self, f: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_zoom = Some(Rc::new(f));
        self
    }

    pub fn on_save(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_save = Some(Rc::new(f));
        self
    }

    pub fn on_cancel(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(f));
        self
    }
}

/// Where the image sits in a view `view` pixels wide: its size and its top left, so the chosen square fills the view.
pub fn image_box(state: &CropState, view: f32) -> ((f32, f32), (f32, f32)) {
    let scale = view / state.side();
    let (w, h) = state.source();
    let (x, y) = state.origin();
    (
        (w as f32 * scale, h as f32 * scale),
        (-x * scale, -y * scale),
    )
}

/// The mask over the view: the scrim everywhere but in the circle (or the rounded square). One quad, bigger than the view
/// by its half, with the scrim as its border and the hole as its inside, so the view's own clip trims it to the square.
fn mask(shape: AvatarShape, scrim: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _cx| {
            let view = bounds.size.width.min(bounds.size.height);
            let hole = match shape {
                AvatarShape::Server => view * SERVER_MASK_SHARE,
                _ => view / 2.0,
            };
            let grow = view / 2.0;
            window.paint_quad(quad(
                bounds.dilate(grow),
                hole + grow,
                Hsla { a: 0.0, ..scrim },
                grow,
                scrim,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

struct ViewMemory {
    focus: FocusHandle,
    zoom: FocusHandle,
    save: FocusHandle,
    cancel: FocusHandle,
    last: Rc<Cell<Option<Point<Pixels>>>>,
}

impl RenderOnce for CropDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory = window.use_keyed_state(
            (gpui::ElementId::from(self.id), "crop-view"),
            cx,
            |_, cx| ViewMemory {
                focus: cx.focus_handle().tab_stop(true),
                zoom: cx.focus_handle().tab_stop(true),
                save: cx.focus_handle().tab_stop(true),
                cancel: cx.focus_handle().tab_stop(true),
                last: Rc::new(Cell::new(None)),
            },
        );
        let (focus, zoom_focus, save_focus, cancel_focus, last) = memory.read_with(cx, |m, _| {
            (
                m.focus.clone(),
                m.zoom.clone(),
                m.save.clone(),
                m.cancel.clone(),
                m.last.clone(),
            )
        });
        let probe = self.probe.clone();
        let probed =
            move |id: &'static str, handle: &FocusHandle| probe.as_ref().map(|p| p(id, handle));
        let view_side = f32::from(layout::CROP_VIEW);
        let (size, at) = image_box(&self.state, view_side);

        // The picture, scaled and placed so the chosen square fills the view; under it the mask.
        let picture = img(gpui::ImageSource::Render(self.image.clone()))
            .object_fit(ObjectFit::Fill)
            .absolute()
            .left(px(at.0))
            .top(px(at.1))
            .w(px(size.0))
            .h(px(size.1));

        let on_key = self.on_key.clone();
        let (down_last, down_focus) = (last.clone(), focus.clone());
        let (move_last, up_last) = (last.clone(), last.clone());
        let on_drag = self.on_drag.clone();
        let drag_layer = canvas(
            |_, _, _| (),
            move |_, (), window, _cx| {
                let (last, on_drag) = (move_last.clone(), on_drag.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                    let Some(from) = last.get() else { return };
                    if !event.dragging() {
                        last.set(None);
                        return;
                    }
                    last.set(Some(event.position));
                    if let Some(f) = &on_drag {
                        f(
                            f32::from(event.position.x - from.x),
                            f32::from(event.position.y - from.y),
                            view_side,
                            window,
                            cx,
                        );
                    }
                });
                let up = up_last.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| up.set(None));
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // The view: a focus stop that takes the keys, and the picture's drag.
        let view = div()
            .id((gpui::ElementId::from(self.id), "crop-view"))
            .a11y(Role::Group, self.title.clone())
            .track_focus(&focus)
            .tab_stop(true)
            .relative()
            .flex_none()
            .overflow_hidden()
            .size(layout::CROP_VIEW)
            .rounded(radius::LG)
            .bg(color::BG)
            .cursor_grab()
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(picture)
            .child(mask(self.shape, color::SCRIM))
            .child(drag_layer)
            .children(probed("crop-view", &focus))
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    down_focus.focus(window, cx);
                    down_last.set(Some(event.position));
                },
            )
            .on_key_down(move |event, window, cx| {
                let k = &event.keystroke;
                if let Some(key) = CropKey::of(&k.key, k.key_char.as_deref())
                    && let Some(f) = &on_key
                {
                    cx.stop_propagation();
                    f(key, window, cx);
                }
            });

        let zoom_row = {
            let on_zoom = self.on_zoom.clone();
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .w(layout::CROP_VIEW)
                .child(line(
                    self.zoom_label.clone(),
                    text::XS,
                    root_line_height(text::XS),
                    color::FG_2,
                ))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| "crop-zoom".to_owned())
                        .children(probed("crop-zoom", &zoom_focus))
                        .child(
                            Slider::new(
                                "crop-zoom",
                                tenths(self.state.zoom()),
                                tenths(ZOOM_MIN),
                                tenths(ZOOM_MAX),
                            )
                            .focus_handle(&zoom_focus)
                            .label(self.zoom_label.clone())
                            .disabled(self.busy)
                            .on_change(move |value, _, window, cx| {
                                if let Some(f) = &on_zoom {
                                    f(value as f32 / 10.0, window, cx);
                                }
                            }),
                        ),
                )
        };

        let body = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(layout::CROP_GAP)
            .child(view)
            .child(zoom_row)
            .child(line(
                self.hint.clone(),
                text::XS,
                root_line_height(text::XS),
                color::FG_3,
            ));

        let on_save = self.on_save.clone();
        let on_cancel_button = self.on_cancel.clone();
        // Save comes first in the tree, so Tab reaches it before Cancel; the row is laid out Cancel, Save.
        let footer = div()
            .flex()
            .flex_row_reverse()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .relative()
                    .debug_selector(|| "crop-save".to_owned())
                    .children(probed("crop-save", &save_focus))
                    .child(
                        Button::new("crop-save", self.save_label.clone())
                            .focus_handle(&save_focus)
                            .variant(ButtonVariant::Accent)
                            .size(ButtonSize::Dialog)
                            .disabled(self.busy)
                            .on_click(move |_, window, cx| {
                                if let Some(f) = &on_save {
                                    f(window, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .debug_selector(|| "crop-cancel".to_owned())
                    .children(probed("crop-cancel", &cancel_focus))
                    .child(
                        Button::new("crop-cancel", self.cancel_label.clone())
                            .focus_handle(&cancel_focus)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Dialog)
                            .disabled(self.busy)
                            .on_click(move |_, window, cx| {
                                if let Some(f) = &on_cancel_button {
                                    f(window, cx);
                                }
                            }),
                    ),
            );

        let on_cancel = self.on_cancel.clone();
        Dialog::new(self.id, self.title.clone(), self.cancel_label.clone())
            .show_default_close(false)
            .can_close(!self.busy)
            .initial_focus(InitialFocus::Handle(focus))
            .on_close(move |window, cx| {
                if let Some(f) = &on_cancel {
                    f(window, cx);
                }
            })
            .body(body)
            .footer(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_starts_centred_and_largest() {
        let s = CropState::new(1000, 600);
        assert_eq!(
            s.crop(),
            CropRect {
                x: 200,
                y: 0,
                side: 600
            }
        );
        let s = CropState::new(300, 900);
        assert_eq!(
            s.crop(),
            CropRect {
                x: 0,
                y: 300,
                side: 300
            }
        );
    }

    #[test]
    fn keys_pan_and_zoom_within_bounds() {
        let mut s = CropState::new(1000, 600);
        for _ in 0..100 {
            s.key(CropKey::Right);
        }
        let c = s.crop();
        assert_eq!(c.x + c.side, 1000, "the square rests on the right edge");
        for _ in 0..100 {
            s.key(CropKey::Left);
        }
        assert_eq!(s.crop().x, 0);
        for _ in 0..100 {
            s.key(CropKey::Down);
            s.key(CropKey::Up);
        }
        assert_eq!(s.crop().y, 0, "a square as tall as the picture cannot move");

        for _ in 0..40 {
            s.key(CropKey::ZoomIn);
        }
        assert_eq!(s.zoom(), 4.0);
        assert_eq!(s.crop().side, 150);
        for _ in 0..100 {
            s.key(CropKey::ZoomOut);
        }
        assert_eq!(s.zoom(), 1.0);
        assert_eq!(s.crop().side, 600);
    }

    #[test]
    fn an_arrow_moves_two_percent_of_the_visible_side() {
        let mut s = CropState::new(1000, 600);
        s.key(CropKey::ZoomIn);
        s.key(CropKey::ZoomIn);
        s.key(CropKey::ZoomIn);
        s.key(CropKey::ZoomIn);
        s.key(CropKey::ZoomIn);
        // Zoom 1.5: a 400 px square; 2 % is 8 px.
        let before = s.origin().0;
        s.key(CropKey::Right);
        assert!((s.origin().0 - before - 8.0).abs() < 0.01);
    }

    #[test]
    fn zoom_keeps_the_centre() {
        let mut s = CropState::new(1000, 600);
        let c = s.origin().0 + s.side() / 2.0;
        s.set_zoom(2.0);
        let after = s.origin().0 + s.side() / 2.0;
        assert!((c - after).abs() < 0.01);
        s.set_zoom(9.0);
        assert_eq!(s.zoom(), 4.0);
        s.set_zoom(0.2);
        assert_eq!(s.zoom(), 1.0);
    }

    #[test]
    fn drag_maps_view_pixels_to_source_pixels() {
        let mut s = CropState::new(1000, 600);
        s.set_zoom(2.0);
        // A 300 px square in a 300 px view: one view pixel is one source pixel. The picture follows the pointer, so the
        // square moves the other way.
        let x0 = s.origin().0;
        s.drag(10.0, 0.0, 300.0);
        assert!((s.origin().0 - (x0 - 10.0)).abs() < 0.01);
        // In a 150 px view a view pixel is two source pixels.
        let x1 = s.origin().0;
        s.drag(-10.0, 0.0, 150.0);
        assert!((s.origin().0 - (x1 + 20.0)).abs() < 0.01);
        // Never past an edge.
        s.drag(100_000.0, 100_000.0, 300.0);
        assert_eq!(s.crop().x, 0);
        assert_eq!(s.crop().y, 0);
        s.drag(-100_000.0, -100_000.0, 300.0);
        let c = s.crop();
        assert_eq!((c.x + c.side, c.y + c.side), (1000, 600));
    }

    #[test]
    fn the_keys_a_keystroke_means() {
        assert_eq!(CropKey::of("left", None), Some(CropKey::Left));
        assert_eq!(CropKey::of("=", Some("=")), Some(CropKey::ZoomIn));
        assert_eq!(CropKey::of("equal", Some("+")), Some(CropKey::ZoomIn));
        assert_eq!(CropKey::of("-", Some("-")), Some(CropKey::ZoomOut));
        assert_eq!(CropKey::of("a", Some("a")), None);
    }

    #[test]
    fn the_image_fills_the_view_with_the_chosen_square() {
        let mut s = CropState::new(1000, 600);
        let ((w, h), (x, y)) = image_box(&s, 300.0);
        assert_eq!((w, h), (500.0, 300.0));
        assert_eq!((x, y), (-100.0, 0.0));
        s.set_zoom(2.0);
        let ((w, _), _) = image_box(&s, 300.0);
        assert_eq!(w, 1000.0);
    }
}
