//! The add dialog's waveform (interface spec, Adding a sound, 2): 76px on `--bg-2` in a hairline edge; the selected part
//! is `--accent` on an `--accent-soft` band between two 8x24px handles, the rest `--control-edge-key`; a 1px playhead
//! shows where the preview is. Drag a handle to trim, drag the band to move it. The handles are sliders named "start" and
//! "end": the arrows move them 0.1 s, with Shift 1 s. A selection over 10 s turns the band, the handles and the length
//! `--warn`.
//!
//! The selection rules are pure ([`initial`], [`nudge`], [`dragged`]); [`draw`] draws them.

use std::cell::Cell;
use std::rc::Rc;

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::tokens::{color, radius};
use gpui::{
    AnyElement, App, Bounds, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, canvas, div, px, relative,
};

use super::clip::{MAX_CLIP_MS, MIN_CLIP_MS, Selection};
use super::m;

/// The selection a file starts with: all of a file of 10 s or less, else its first 10 s.
pub fn initial(duration_ms: u32) -> Selection {
    Selection {
        start_ms: 0,
        end_ms: duration_ms.min(MAX_CLIP_MS),
    }
}

/// The selection is longer than a clip may be.
pub fn too_long(sel: Selection) -> bool {
    sel.end_ms.saturating_sub(sel.start_ms) > MAX_CLIP_MS
}

/// Which handle a key or a drag moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Start,
    End,
}

/// `sel` with `handle` moved by `delta_ms` in a file `duration_ms` long: the start stays at or after 0 and at least
/// [`MIN_CLIP_MS`] before the end; the end at or before the file's end and at least that much after the start.
pub fn nudge(sel: Selection, handle: Handle, delta_ms: i64, duration_ms: u32) -> Selection {
    let min = i64::from(MIN_CLIP_MS);
    let (start, end, dur) = (
        i64::from(sel.start_ms),
        i64::from(sel.end_ms),
        i64::from(duration_ms),
    );
    let clamp = |v: i64, lo: i64, hi: i64| v.max(lo).min(hi.max(lo));
    match handle {
        Handle::Start => Selection {
            start_ms: clamp(start + delta_ms, 0, end - min) as u32,
            end_ms: sel.end_ms,
        },
        Handle::End => Selection {
            start_ms: sel.start_ms,
            end_ms: clamp(end + delta_ms, start + min, dur) as u32,
        },
    }
}

/// What a press on the waveform drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Handle(Handle),
    /// The band, grabbed this many ms after its start.
    Band(u32),
}

/// The ms under `x` px into a waveform `width` px wide of a file `duration_ms` long.
pub fn ms_at(x: f32, width: f32, duration_ms: u32) -> u32 {
    if width <= 0.0 {
        return 0;
    }
    ((x / width).clamp(0.0, 1.0) * duration_ms as f32).round() as u32
}

/// What a press at `ms` grabs: the nearer handle within a handle's width (`slop_ms`), else the band when inside it, else
/// the nearer handle, which jumps there.
pub fn grab(sel: Selection, ms: u32, slop_ms: u32) -> Drag {
    let (ds, de) = (ms.abs_diff(sel.start_ms), ms.abs_diff(sel.end_ms));
    if ds.min(de) <= slop_ms {
        return Drag::Handle(if ds <= de { Handle::Start } else { Handle::End });
    }
    if ms > sel.start_ms && ms < sel.end_ms {
        return Drag::Band(ms - sel.start_ms);
    }
    Drag::Handle(if ds <= de { Handle::Start } else { Handle::End })
}

/// `sel` dragged by `drag` to `ms` in a file `duration_ms` long.
pub fn dragged(sel: Selection, drag: Drag, ms: u32, duration_ms: u32) -> Selection {
    match drag {
        Drag::Handle(h) => {
            let to = match h {
                Handle::Start => sel.start_ms,
                Handle::End => sel.end_ms,
            };
            nudge(sel, h, i64::from(ms) - i64::from(to), duration_ms)
        }
        Drag::Band(grabbed) => {
            let len = sel.end_ms - sel.start_ms;
            let start = ms
                .saturating_sub(grabbed)
                .min(duration_ms.saturating_sub(len));
            Selection {
                start_ms: start,
                end_ms: start + len,
            }
        }
    }
}

/// "m:ss.t" of `ms` ("0:02.4").
pub fn clock(ms: u32) -> String {
    let tenths = ms / 100;
    format!("{}:{:02}.{}", tenths / 600, (tenths / 10) % 60, tenths % 10)
}

/// "s.t" of `ms` ("3.6").
pub fn seconds(ms: u32) -> String {
    format!("{}.{}", ms / 1000, (ms % 1000) / 100)
}

/// What [`draw`] draws.
pub struct WaveView<'a> {
    pub peaks: &'a [f32],
    pub sel: Selection,
    pub duration_ms: u32,
    /// Where the preview is, in ms, while it plays.
    pub playhead: Option<u32>,
}

/// The handlers the waveform calls.
/// A press or drag at a time in the file (ms).
pub type AtMs = Rc<dyn Fn(u32, &mut Window, &mut App)>;
/// A plain callback.
pub type Done = Rc<dyn Fn(&mut Window, &mut App)>;
/// A key on the waveform (`None`) or on one of its handles.
pub type OnKey = Rc<dyn Fn(Option<Handle>, &gpui::KeyDownEvent, &mut Window, &mut App)>;

pub struct WaveHandlers {
    pub focus: FocusHandle,
    pub start: FocusHandle,
    pub end: FocusHandle,
    /// The waveform's bounds as last drawn (a press converts its x to ms).
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub on_press: AtMs,
    pub on_drag: AtMs,
    pub on_release: Done,
    pub on_key: OnKey,
    pub start_label: &'static str,
    pub end_label: &'static str,
}

fn fraction(ms: u32, duration_ms: u32) -> f32 {
    if duration_ms == 0 {
        0.0
    } else {
        (ms as f32 / duration_ms as f32).clamp(0.0, 1.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_el(
    id: &'static str,
    label: &'static str,
    at: f32,
    value_ms: u32,
    tint: gpui::Hsla,
    focus: &FocusHandle,
    on_key: OnKey,
    which: Handle,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y(Role::Slider, label)
        .aria_numeric_value(f64::from(value_ms) / 1000.0)
        .track_focus(focus)
        .absolute()
        .top(px((m::WAVE_H - m::HANDLE_H) / 2.0))
        .left(relative(at))
        .ml(-px(m::HANDLE_W / 2.0))
        .w(px(m::HANDLE_W))
        .h(px(m::HANDLE_H))
        .rounded(radius::SM)
        .bg(tint)
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_key_down(move |e, window, cx| on_key(Some(which), e, window, cx))
}

/// The waveform of `view`, `id` `add-sound-wave`.
pub fn draw(view: WaveView<'_>, h: WaveHandlers) -> AnyElement {
    let long = too_long(view.sel);
    let (tint, band) = if long {
        (color::WARN, color::WARN_TINT)
    } else {
        (color::ACCENT, color::ACCENT_SOFT)
    };
    let (from, to) = (
        fraction(view.sel.start_ms, view.duration_ms),
        fraction(view.sel.end_ms, view.duration_ms),
    );
    let n = view.peaks.len().max(1);
    let bars = view.peaks.iter().enumerate().map(|(i, p)| {
        let centre = (i as f32 + 0.5) / n as f32;
        let inside = centre >= from && centre <= to;
        div()
            .w(px(m::BAR_W))
            .h(px((p * (m::WAVE_H - m::HANDLE_W)).max(m::BAR_W)))
            .rounded(radius::SM)
            .bg(if inside {
                tint
            } else {
                color::CONTROL_EDGE_KEY
            })
    });
    let bounds = h.bounds.clone();
    let (press, drag, release) = (h.on_press.clone(), h.on_drag.clone(), h.on_release.clone());
    let (press_b, drag_b) = (bounds.clone(), bounds.clone());
    let ms_of = move |b: &Rc<Cell<Option<Bounds<Pixels>>>>, x: Pixels, dur: u32| {
        b.get().map_or(0, |b| {
            ms_at(f32::from(x - b.left()), f32::from(b.size.width), dur)
        })
    };
    let dur = view.duration_ms;
    let key = h.on_key.clone();
    let mut wave = div()
        .id("add-sound-wave")
        .debug_selector(|| "add-sound-wave".to_owned())
        .a11y(Role::Group, "waveform")
        .track_focus(&h.focus)
        .relative()
        .w_full()
        .h(px(m::WAVE_H))
        .bg(color::BG_2)
        .border_1()
        .border_color(color::HAIRLINE)
        .rounded(radius::MD)
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_key_down(move |e, window, cx| key(None, e, window, cx))
        .on_mouse_down(MouseButton::Left, move |e, window, cx| {
            press(ms_of(&press_b, e.position.x, dur), window, cx)
        })
        .on_mouse_move(move |e, window, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                drag(ms_of(&drag_b, e.position.x, dur), window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| release(window, cx))
        .child(
            canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        // The band under the bars.
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from))
                .w(relative((to - from).max(0.0)))
                .bg(band),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(m::HANDLE_W))
                .children(bars),
        );
    if let Some(at) = view.playhead {
        wave = wave.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(fraction(at, view.duration_ms)))
                .w(px(m::PLAYHEAD_W))
                .bg(color::FG),
        );
    }
    wave.child(handle_el(
        "add-sound-start",
        h.start_label,
        from,
        view.sel.start_ms,
        tint,
        &h.start,
        h.on_key.clone(),
        Handle::Start,
    ))
    .child(handle_el(
        "add-sound-end",
        h.end_label,
        to,
        view.sel.end_ms,
        tint,
        &h.end,
        h.on_key.clone(),
        Handle::End,
    ))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_10s_or_less_starts_fully_selected_and_a_longer_one_with_its_first_10s() {
        assert_eq!(initial(3_600).end_ms, 3_600);
        assert_eq!(initial(10_000).end_ms, 10_000);
        assert_eq!(
            initial(12_000),
            Selection {
                start_ms: 0,
                end_ms: 10_000
            }
        );
    }

    #[test]
    fn the_handles_stay_in_the_file_and_apart() {
        let s = Selection {
            start_ms: 0,
            end_ms: 1_000,
        };
        assert_eq!(nudge(s, Handle::Start, -100, 5_000).start_ms, 0);
        assert_eq!(nudge(s, Handle::Start, 5_000, 5_000).start_ms, 990);
        assert_eq!(nudge(s, Handle::End, 9_000, 5_000).end_ms, 5_000);
        assert_eq!(nudge(s, Handle::End, -5_000, 5_000).end_ms, 10);
    }

    #[test]
    fn the_band_moves_whole_inside_the_file() {
        let s = Selection {
            start_ms: 1_000,
            end_ms: 3_000,
        };
        assert_eq!(grab(s, 2_000, 50), Drag::Band(1_000));
        let moved = dragged(s, Drag::Band(1_000), 4_500, 5_000);
        assert_eq!(
            moved,
            Selection {
                start_ms: 3_000,
                end_ms: 5_000
            }
        );
        assert_eq!(grab(s, 1_020, 50), Drag::Handle(Handle::Start));
    }

    #[test]
    fn clocks_read_as_the_reference_does() {
        assert_eq!(clock(2_400), "0:02.4");
        assert_eq!(clock(66_000), "1:06.0");
        assert_eq!(seconds(3_600), "3.6");
    }
}
