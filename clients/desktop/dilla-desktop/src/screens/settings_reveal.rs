//! Opening the settings at a row (plan 2026-12-17 Task 6, README §8): a search result, or a route that carries an anchor
//! (ruling R6: `/settings/sync` is Devices & sync at its Sync group), opens its section and then brings the anchor's row
//! into view in the settings body, focuses its control and rings it with the focus ring for 1.2 s. Under reduced motion
//! there is no ring: it only scrolls and focuses.
//!
//! A host asks with [`request`] (per window, after its guard let the person go); the section draws the anchored row or
//! group inside a [`RevealTarget`], which does the rest the first frames it is drawn. A request ends after [`RING`],
//! drawn or not, so a section the person cannot see never takes the focus later.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Styled, Window, WindowId, canvas, div, px,
};

use dilla_desktop_ui::components::settings::frame::{BodyReveal, reveal_in_body};
use dilla_desktop_ui::components::settings::row::RING_WIDTH;
use dilla_desktop_ui::tokens::{color, radius};

/// How long the ring shows (README §8: 1.2 s).
pub const RING: Duration = Duration::from_millis(1200);

/// The most frames a target tries to come into view (a body still laying out, an entrance still moving it).
const MAX_TRIES: u8 = 32;

#[derive(Clone, Debug)]
struct Pending {
    anchor: &'static str,
    seq: u64,
    /// Whether the ring shows (never under reduced motion), until [`RING`] is up.
    ring: bool,
    /// The target was brought into view and its control focused: nothing more to do but ring.
    reached: bool,
    tries: u8,
}

#[derive(Default)]
struct Reveals {
    by_window: HashMap<WindowId, Pending>,
    seq: u64,
}

impl gpui::Global for Reveals {}

/// Opens `anchor` in `window`'s settings: the next time its [`RevealTarget`] is drawn there it is scrolled into view, its
/// control focused and, unless motion is reduced, ringed until [`RING`] is up. A newer request replaces an older one.
pub fn request(window: AnyWindowHandle, anchor: &'static str, cx: &mut App) {
    let ring = !cx.reduce_motion();
    let reveals = cx.default_global::<Reveals>();
    reveals.seq += 1;
    let seq = reveals.seq;
    reveals.by_window.insert(
        window.window_id(),
        Pending {
            anchor,
            seq,
            ring,
            reached: false,
            tries: 0,
        },
    );
    cx.spawn(async move |cx| {
        cx.background_executor().timer(RING).await;
        cx.update(|cx| {
            if let Some(r) = cx.try_global::<Reveals>()
                && r.by_window.get(&window.window_id()).map(|p| p.seq) == Some(seq)
            {
                cx.global_mut::<Reveals>()
                    .by_window
                    .remove(&window.window_id());
                let _ = window.update(cx, |_, window, _| window.refresh());
            }
        });
    })
    .detach();
    cx.refresh_windows();
}

/// The anchor `window` is opening, while its request lasts (tests and hosts).
pub fn pending(window: WindowId, cx: &App) -> Option<&'static str> {
    cx.try_global::<Reveals>()?
        .by_window
        .get(&window)
        .map(|p| p.anchor)
}

/// Whether `anchor` rings in `window` now.
pub fn ringing(window: WindowId, anchor: &str, cx: &App) -> bool {
    cx.try_global::<Reveals>()
        .and_then(|r| r.by_window.get(&window))
        .is_some_and(|p| p.anchor == anchor && p.ring)
}

fn update(window: WindowId, seq: u64, cx: &mut App, f: impl FnOnce(&mut Pending)) {
    if let Some(mut p) = cx
        .try_global::<Reveals>()
        .and_then(|r| r.by_window.get(&window))
        .filter(|p| p.seq == seq)
        .cloned()
    {
        f(&mut p);
        cx.global_mut::<Reveals>().by_window.insert(window, p);
    }
}

type Build = Box<dyn FnOnce(bool) -> AnyElement>;

/// `row` as the reveal target of `anchor` (it rings itself while the anchor is opened).
pub fn anchored(
    anchor: &'static str,
    row: dilla_desktop_ui::components::settings::row::SettingsRow,
) -> AnyElement {
    RevealTarget::row(anchor, move |ring| row.ring(ring).into_any_element()).into_any_element()
}

/// `child` (a group or a block) as the reveal target of `anchor`.
pub fn anchored_block(anchor: &'static str, child: impl IntoElement + 'static) -> AnyElement {
    RevealTarget::block(anchor, child).into_any_element()
}

/// Where an anchor is drawn in its section: a row (which rings itself, `SettingsRow::ring`) or a group (the target draws
/// the ring around it). Its debug name is `settings-anchor-<anchor>`.
#[derive(IntoElement)]
pub struct RevealTarget {
    anchor: &'static str,
    /// The target draws the ring around its content (a group); a row draws its own.
    ring_self: bool,
    build: Build,
}

impl RevealTarget {
    /// A row: `build` gets whether it rings now and puts that on the row (`SettingsRow::ring`).
    pub fn row(anchor: &'static str, build: impl FnOnce(bool) -> AnyElement + 'static) -> Self {
        Self {
            anchor,
            ring_self: false,
            build: Box::new(build),
        }
    }

    /// A group or a block: the ring goes around `child`.
    pub fn block(anchor: &'static str, child: impl IntoElement + 'static) -> Self {
        Self {
            anchor,
            ring_self: true,
            build: Box::new(move |_| child.into_any_element()),
        }
    }
}

impl RenderOnce for RevealTarget {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let anchor = self.anchor;
        let wid = window.window_handle().window_id();
        let pending = cx
            .try_global::<Reveals>()
            .and_then(|r| r.by_window.get(&wid))
            .filter(|p| p.anchor == anchor)
            .cloned();
        let ring = pending.as_ref().is_some_and(|p| p.ring);
        let mut el = div()
            .id(ElementId::Name(format!("settings-anchor-{anchor}").into()))
            .debug_selector(move || format!("settings-anchor-{anchor}"))
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .child((self.build)(ring && !self.ring_self));
        if ring && self.ring_self {
            el = el.child(
                div()
                    .debug_selector(move || format!("settings-anchor-{anchor}-ring"))
                    .absolute()
                    .inset_0()
                    .rounded(radius::XL)
                    .border(px(RING_WIDTH))
                    .border_color(color::ACCENT),
            );
        }
        if let Some(p) = pending.filter(|p| !p.reached) {
            // The target's own handle, out of the tab order: focusing it and then the next stop lands on the first
            // control inside it.
            let focus = window
                .use_keyed_state(
                    ElementId::Name(format!("settings-anchor-focus-{anchor}").into()),
                    cx,
                    |_, cx| cx.focus_handle().tab_stop(false),
                )
                .read(cx)
                .clone();
            let seq = p.seq;
            el = el.track_focus(&focus).child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| match reveal_in_body(bounds, window, cx) {
                        BodyReveal::InView => {
                            update(wid, seq, cx, |p| p.reached = true);
                            window.defer(cx, move |window, cx| {
                                window.focus(&focus, cx);
                                window.focus_next(cx);
                                // A group with no control that takes the focus (a disabled Load, say): the next tab
                                // stop is outside it, so the focus stays on the group rather than jumping away.
                                if !focus.contains_focused(window, cx) {
                                    window.focus(&focus, cx);
                                }
                            });
                        }
                        BodyReveal::Moved | BodyReveal::NotLaidOut => {
                            let mut give_up = false;
                            update(wid, seq, cx, |p| {
                                p.tries += 1;
                                if p.tries >= MAX_TRIES {
                                    p.reached = true;
                                    give_up = true;
                                }
                            });
                            if !give_up {
                                window.defer(cx, |window, _| window.refresh());
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        el
    }
}
