//! The overlay's content: a column of who is speaking, anchored to a corner of its window. Nothing is drawn while no
//! one is shown: the root has no background, border or shadow.

use std::time::Instant;

use dilla_client::calls::CallPhase;
use dilla_client::prefs::OverlayCorner;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, ElementId, InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    Styled, Task, Window, div, px,
};

use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, layout, radius, text};

#[cfg(feature = "test-hooks")]
use super::rows::cap;
use super::rows::{OverlayRow, Rows};
use crate::screens::voice;

/// Where the rows come from.
enum Source {
    /// The speaking set of the main window's call.
    Live(gpui::WindowId),
    /// Rows a test scripted (`overlay-sim`), the clock not read.
    #[cfg(feature = "test-hooks")]
    Fixed(Vec<OverlayRow>),
}

pub struct OverlayView {
    source: Source,
    corner: OverlayCorner,
    rows: Rows,
    /// The wake a timer is set for: the end of the earliest fade. The task is dropped (and so cancelled) when replaced.
    wake: Option<(Instant, Task<()>)>,
    /// Tests: the rows the last frame drew.
    #[cfg(feature = "test-hooks")]
    drawn: Vec<OverlayRow>,
}

impl OverlayView {
    /// An overlay of the call of the window `main`, in `corner`.
    pub fn new(main: gpui::WindowId, corner: OverlayCorner) -> Self {
        Self {
            source: Source::Live(main),
            corner,
            rows: Rows::default(),
            wake: None,
            #[cfg(feature = "test-hooks")]
            drawn: Vec::new(),
        }
    }

    /// An overlay of the rows a test scripted.
    #[cfg(feature = "test-hooks")]
    pub fn fixed(rows: Vec<OverlayRow>, corner: OverlayCorner) -> Self {
        Self {
            source: Source::Fixed(rows),
            corner,
            rows: Rows::default(),
            wake: None,
            drawn: Vec::new(),
        }
    }

    /// Tests: the rows the last frame drew.
    #[cfg(feature = "test-hooks")]
    pub fn drawn(&self) -> &[OverlayRow] {
        &self.drawn
    }

    /// The people to draw now, each with whether they are a bot, and how many more there are than fit.
    fn shown(&mut self, now: Instant, cx: &gpui::App) -> (Vec<(OverlayRow, bool)>, usize) {
        match &self.source {
            Source::Live(main) => {
                let Some(ui) = voice::ui_of(*main, cx).filter(|u| {
                    u.state.voice.call.phase == CallPhase::In
                        && u.state.voice.call.channel.is_some()
                }) else {
                    self.rows.clear();
                    return (Vec::new(), 0);
                };
                let state = &ui.state;
                self.rows
                    .update(&state.voice.speaking, |d| voice::user_of(state, d), now);
                let channel = state.voice.call.channel.and_then(|c| state.channel(c));
                let (rows, over) = self
                    .rows
                    .view(now, |u| Some(voice::name_of(state, channel, u).into()));
                let rows = rows
                    .into_iter()
                    .map(|r| {
                        let bot = voice::is_bot(state, channel, r.user);
                        (r, bot)
                    })
                    .collect();
                (rows, over)
            }
            #[cfg(feature = "test-hooks")]
            Source::Fixed(rows) => {
                let (rows, over) = cap(rows.clone());
                (rows.into_iter().map(|r| (r, false)).collect(), over)
            }
        }
    }

    /// Draws again when the earliest fade ends, by a timer, not by polling.
    fn wake_at(&mut self, now: Instant, cx: &mut Context<Self>) {
        let next = match self.source {
            Source::Live(_) => self.rows.next_wake(now),
            #[cfg(feature = "test-hooks")]
            Source::Fixed(_) => None,
        };
        match next {
            None => self.wake = None,
            Some(at) if self.wake.as_ref().is_some_and(|(w, _)| *w == at) => {}
            Some(at) => {
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(at.saturating_duration_since(Instant::now()))
                        .await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                });
                self.wake = Some((at, task));
            }
        }
    }
}

/// One person's row. `main` is the window of the call it shows (the in-call instance's): its pictures are that instance's,
/// never another's; a fixed row source has none.
fn row(
    r: &OverlayRow,
    bot: bool,
    main: Option<gpui::WindowId>,
    cx: &gpui::App,
) -> gpui::AnyElement {
    let hex = r.user.hex();
    let avatar = voice::person_avatar(
        ElementId::Name(format!("overlay-person-{hex}").into()),
        r.name.clone(),
        bot,
        // Speaking is the ring, as in the voice list; a row that is fading has stopped.
        r.fading.is_none(),
        main.and_then(|main| {
            crate::screens::avatars::person_picture(
                main,
                r.user,
                bot,
                dilla_client::features::avatars::FetchPriority::Call,
                cx,
            )
        }),
    );
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(voice::PERSON_GAP))
        .w(layout::OVERLAY_ROW_W)
        .h(layout::ROW_H_SUB)
        .px(layout::OVERLAY_PAD)
        .debug_selector(|| "overlay-row".to_owned())
        .rounded(radius::MD)
        .bg(color::SURFACE)
        .opacity(1.0 - r.fading.unwrap_or(0.0))
        .child(div().flex_none().child(avatar))
        .child(
            div().flex_1().min_w_0().overflow_hidden().child(
                line(
                    r.name.clone(),
                    text::UI,
                    f32::from(layout::OVERLAY_LINE_H),
                    color::FG_STRONG,
                )
                .ellipsis(),
            ),
        )
        .into_any_element()
}

/// The row that stands for the people who did not fit.
fn more(count: usize) -> gpui::AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(layout::OVERLAY_ROW_W)
        .h(layout::ROW_H_SUB)
        .px(layout::OVERLAY_PAD)
        .debug_selector(|| "overlay-row".to_owned())
        .rounded(radius::MD)
        .bg(color::SURFACE)
        .child(line(
            SharedString::from(format!("+{count}")),
            text::UI,
            f32::from(layout::OVERLAY_LINE_H),
            color::FG_2,
        ))
        .into_any_element()
}

impl Render for OverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let (rows, over) = self.shown(now, cx);
        self.wake_at(now, cx);
        #[cfg(feature = "test-hooks")]
        {
            self.drawn = rows.iter().map(|(r, _)| r.clone()).collect();
        }
        let bottom = matches!(
            self.corner,
            OverlayCorner::BottomLeft | OverlayCorner::BottomRight
        );
        let right = matches!(
            self.corner,
            OverlayCorner::TopRight | OverlayCorner::BottomRight
        );
        // The platform's overlay window sits the margin from its corner already; a test window (`overlay-sim`) fills the
        // screen shot, so the margin is drawn inside it.
        #[cfg(feature = "test-hooks")]
        let inset = matches!(self.source, Source::Fixed(_));
        #[cfg(not(feature = "test-hooks"))]
        let inset = false;
        let main = match &self.source {
            Source::Live(main) => Some(*main),
            #[cfg(feature = "test-hooks")]
            Source::Fixed(_) => None,
        };
        // Rows grow away from the corner: the first to speak is nearest it.
        div()
            .size_full()
            .flex()
            .when(bottom, |d| d.flex_col_reverse())
            .when(!bottom, |d| d.flex_col())
            .gap(layout::OVERLAY_GAP)
            .when(inset, |d| d.p(layout::OVERLAY_MARGIN))
            .when(right, |d| d.items_end())
            .when(!right, |d| d.items_start())
            .children(rows.iter().map(|(r, bot)| row(r, *bot, main, cx)))
            .when(over > 0, |d| d.child(more(over)))
    }
}
