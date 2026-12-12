//! The music player (`packages/ui/src/NowPlaying`; Signal README 6.6): the card, which holds a 52px art tile, the state
//! line, the title and meta, a 4px progress bar with its times, play/pause, skip, stop, the volume and the "Up next" toggle
//! that opens the queue; and the compact section on top of the voice panel (58px: a hairline, the Bot's 22px square, the
//! title over "pos / dur" ("Paused · pos / dur" while paused), play/pause and skip, a 3px bar).
//!
//! The controls are Tab stops and activate with Enter or Space as any button does. When the card itself is focused, Space
//! plays and pauses. Without control a press says why in a toast ([`show_toast`]) and does nothing else. The playing state
//! shows as its `--ok` colour and the equaliser bars beside it, which bounce; the card, its queue and the
//! stage bar rise in once (`d-up`, [`crate::motion`]). With reduced motion (the references are shot with it) the bars
//! stand at full height and nothing rises.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::components::avatar::{Avatar, AvatarShape, AvatarSize};
use crate::components::toast::show_error_toast_in;
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::motion::{EASE, equaliser, offset_style, rise_in};
use crate::text::{line, line_height, root_line_height};
use crate::tokens::{color, font, motion, radius, text};

/// What the player shows of the track playing.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerTrack {
    pub title: SharedString,
    pub duration_s: f64,
}

/// One row of the queue list (the track playing is first, tinted).
#[derive(Clone, Debug, PartialEq)]
pub struct QueueRow {
    pub title: SharedString,
    pub by: SharedString,
    pub duration_s: Option<f64>,
    pub current: bool,
}

/// The visible words of the player, filled by the caller from its strings (`music.*`).
#[derive(Clone, Debug)]
pub struct NowPlayingLabels {
    /// The state line: "Now playing", "Paused", "Stopped".
    pub playing: SharedString,
    pub paused: SharedString,
    pub stopped: SharedString,
    /// The title while nothing plays: "Nothing playing".
    pub idle: SharedString,
    /// The controls' names (their tooltips and accessible names).
    pub play: SharedString,
    pub pause: SharedString,
    pub skip: SharedString,
    pub stop: SharedString,
    /// The card's queue toggle, already filled: "Up next · 3".
    pub queue: SharedString,
    /// The stage bar's count, already filled: "3 up next".
    pub up_next: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NowPlayingVariant {
    /// The player in the channel where `/play` ran.
    Card,
    /// The section on top of the voice panel.
    Compact,
    /// The bar on top of the voice stage (NowPlaying.css `.d-np--stage`).
    Stage,
}

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a press does when the player says you may not control it: gets the control that was pressed. See
/// [`NowPlaying::on_refused`].
type Refused = Rc<dyn Fn(Option<Action>, &mut Window, &mut App)>;
type Toggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

// The compact section (voice panel spec, Now playing), every metric named.
const COMPACT_PAD_Y: f32 = 10.0;
const COMPACT_PAD_X: f32 = 8.0;
const COMPACT_INSET: f32 = 6.0;
const COMPACT_ROW_H: f32 = 28.0;
const COMPACT_ROW_GAP: f32 = 8.0;
const COMPACT_BAR_GAP: f32 = 6.0;
const COMPACT_BAR: f32 = 3.0;
const COMPACT_BUTTON: f32 = 26.0;
const COMPACT_BUTTON_GAP: f32 = 2.0;
const COMPACT_GLYPH: f32 = 14.0;
const COMPACT_TIME_LINE: f32 = 14.0;
/// The compact section's height: 1 (hairline) + 10 + 28 + 6 + 3 + 10.
pub const COMPACT_H: f32 = 58.0;

/// The compact row's time line: "{pos} / {dur}" while playing, "{paused} \u{b7} {pos} / {dur}" while paused.
pub fn compact_time(paused_word: Option<&str>, position_s: f64, duration_s: f64) -> String {
    let times = format!("{} / {}", player_time(position_s), player_time(duration_s));
    match paused_word {
        Some(word) => format!("{word} \u{b7} {times}"),
        None => times,
    }
}

/// `m:ss`, as the prototype prints a position and a duration.
pub fn player_time(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The progress bar's fill, 0 to 1: the position clamped to the track, 0 without a duration.
pub fn progress(position_s: f64, duration_s: f64) -> f32 {
    if duration_s <= 0.0 {
        return 0.0;
    }
    (position_s.clamp(0.0, duration_s) / duration_s) as f32
}

/// The tracks queued after the one playing (the card's "Up next" count).
pub fn up_next(queue: &[QueueRow]) -> usize {
    queue.iter().filter(|q| !q.current).count()
}

#[derive(IntoElement)]
pub struct NowPlaying {
    id: ElementId,
    variant: NowPlayingVariant,
    track: Option<PlayerTrack>,
    position_s: f64,
    playing: bool,
    meta: Option<SharedString>,
    volume: Option<SharedString>,
    bot: Option<SharedString>,
    can_control: bool,
    blocked: SharedString,
    queue: Vec<QueueRow>,
    queue_open: bool,
    labels: NowPlayingLabels,
    on_toggle: Option<Action>,
    on_skip: Option<Action>,
    on_stop: Option<Action>,
    on_queue: Option<Toggle>,
    on_refused: Option<Refused>,
    /// The compact row's line while the Bot's player cannot be read ([`Self::unavailable`]).
    unavailable: Option<SharedString>,
    /// The compact section's row and bar: (opacity, offset down in px) while they rise in ([`Self::row_motion`]).
    row: (f32, f32),
}

impl NowPlaying {
    pub fn new(
        id: impl Into<ElementId>,
        variant: NowPlayingVariant,
        labels: NowPlayingLabels,
    ) -> Self {
        Self {
            id: id.into(),
            variant,
            track: None,
            position_s: 0.0,
            playing: false,
            meta: None,
            volume: None,
            bot: None,
            can_control: false,
            blocked: SharedString::default(),
            queue: Vec::new(),
            queue_open: false,
            labels,
            on_toggle: None,
            on_skip: None,
            on_stop: None,
            on_queue: None,
            on_refused: None,
            unavailable: None,
            row: (1.0, 0.0),
        }
    }

    /// The compact section's row and bar drawn at `opacity` and `offset` px below their place, while the section's fill and
    /// hairline stay put (voice panel spec, Motion, Now playing: "Its row and bar start 8px low and clear"). The voice
    /// panel's timeline gives the values; at (1, 0) nothing changes.
    pub fn row_motion(mut self, opacity: f32, offset: f32) -> Self {
        self.row = (opacity, offset);
        self
    }

    /// The Bot is in the call but its player could not be read (Jonas 2026-12-04): without a track, the compact row still
    /// draws, `line` in place of the title, with play/pause and skip (they still reach the Bot).
    pub fn unavailable(mut self, line: impl Into<SharedString>) -> Self {
        self.unavailable = Some(line.into());
        self
    }

    /// Absent: nothing plays (the idle card; the compact row is not drawn without a track).
    pub fn track(mut self, track: Option<PlayerTrack>) -> Self {
        self.track = track;
        self
    }

    pub fn position(mut self, seconds: f64) -> Self {
        self.position_s = seconds;
        self
    }

    pub fn playing(mut self, playing: bool) -> Self {
        self.playing = playing;
        self
    }

    /// The card's second line, e.g. "YouTube · requested by Ada · harbour".
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// The card's volume, already filled ("75%").
    pub fn volume(mut self, volume: impl Into<SharedString>) -> Self {
        self.volume = Some(volume.into());
        self
    }

    /// The Bot that plays (the dock row's square avatar).
    pub fn bot(mut self, name: impl Into<SharedString>) -> Self {
        self.bot = Some(name.into());
        self
    }

    /// You may control playback; without it a press says `blocked` in a toast.
    pub fn can_control(mut self, can: bool, blocked: impl Into<SharedString>) -> Self {
        self.can_control = can;
        self.blocked = blocked.into();
        self
    }

    pub fn queue(mut self, queue: Vec<QueueRow>, open: bool) -> Self {
        self.queue = queue;
        self.queue_open = open;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn on_skip(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_skip = Some(Rc::new(f));
        self
    }

    pub fn on_stop(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(f));
        self
    }

    /// A press while `can_control` is false calls this with the control that was pressed, instead of toasting `blocked`: the
    /// player's snapshot may be stale, so the caller reads it again and either runs the control or says `blocked` itself.
    pub fn on_refused(
        mut self,
        f: impl Fn(Option<Rc<dyn Fn(&mut Window, &mut App)>>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_refused = Some(Rc::new(f));
        self
    }

    pub fn on_queue_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_queue = Some(Rc::new(f));
        self
    }

    /// One control: `run` when you may control playback, else the reason as a toast.
    fn control(
        &self,
        id: ElementId,
        icon: IconName,
        glyph: f32,
        size: (f32, f32),
        run: Option<Action>,
        toggle: bool,
    ) -> AnyElement {
        let disabled = self.track.is_none() && self.unavailable.is_none();
        let (can, blocked) = (self.can_control, self.blocked.clone());
        let refused = self.on_refused.clone();
        let compact = self.variant == NowPlayingVariant::Compact;
        let (fg, bg) = match (toggle && !compact, disabled) {
            (true, _) => (color::ACCENT_INK, color::ACCENT),
            _ => (color::FG_STRONG, gpui::transparent_black()),
        };
        let fg = if toggle && compact { color::FG } else { fg };
        // Named by what it does (NowPlaying.tsx's `aria-label`s); the play button says pause while playing.
        let label = match icon {
            IconName::SkipForward => self.labels.skip.clone(),
            IconName::Square => self.labels.stop.clone(),
            IconName::Pause => self.labels.pause.clone(),
            _ => self.labels.play.clone(),
        };
        let mut button = div()
            .id(id)
            .a11y(Role::Button, label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(size.0))
            .h(px(size.1))
            .rounded(match self.variant {
                NowPlayingVariant::Compact => radius::ROW,
                NowPlayingVariant::Stage => radius::SEG,
                NowPlayingVariant::Card => radius::MD,
            })
            .bg(bg)
            .text_color(fg)
            .child(Icon::new(icon).size(px(glyph)).color(fg))
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()));
        if disabled || !can {
            button = button.opacity(if disabled { 0.4 } else { 1.0 });
        }
        if !toggle || compact {
            button = button.hover(|s| s.bg(color::SURFACE_HI).text_color(color::FG));
        }
        button
            .cursor_pointer()
            .on_click(move |_: &ClickEvent, window, cx| {
                if disabled {
                    return;
                }
                if can {
                    if let Some(run) = &run {
                        run(window, cx);
                    }
                } else if let Some(refused) = &refused {
                    refused(run.clone(), window, cx);
                } else if !blocked.is_empty() {
                    show_error_toast_in(
                        Some(window.window_handle().window_id()),
                        blocked.clone(),
                        cx,
                    );
                }
            })
            .into_any_element()
    }

    fn state_label(&self) -> SharedString {
        match (&self.track, self.playing) {
            (None, _) => self.labels.stopped.clone(),
            (Some(_), true) => self.labels.playing.clone(),
            (Some(_), false) => self.labels.paused.clone(),
        }
    }

    fn bar(&self, thickness: f32) -> AnyElement {
        let duration = self.track.as_ref().map_or(0.0, |t| t.duration_s);
        let fraction = if self.track.is_some() {
            progress(self.position_s, duration)
        } else {
            0.0
        };
        div()
            .w_full()
            .h(px(thickness))
            .rounded(px(thickness))
            .overflow_hidden()
            .bg(color::HOVER_HI)
            .child(div().h_full().w(gpui::relative(fraction)).bg(color::ACCENT))
            .into_any_element()
    }

    /// The compact section's controls: play/pause and skip, `COMPACT_BUTTON_GAP` apart.
    fn compact_controls(&self, toggle_icon: IconName) -> AnyElement {
        let toggle = self.control(
            (self.id.clone(), "toggle").into(),
            toggle_icon,
            COMPACT_GLYPH,
            (COMPACT_BUTTON, COMPACT_BUTTON),
            self.on_toggle.clone(),
            true,
        );
        let skip = self.control(
            (self.id.clone(), "skip").into(),
            IconName::SkipForward,
            COMPACT_GLYPH,
            (COMPACT_BUTTON, COMPACT_BUTTON),
            self.on_skip.clone(),
            false,
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(COMPACT_BUTTON_GAP))
            .child(
                div()
                    .debug_selector(|| "now-playing-toggle".to_owned())
                    .child(toggle),
            )
            .child(skip)
            .into_any_element()
    }

    /// The section's shell: a hairline on top, `SURFACE`, `COMPACT_PAD_Y`/`COMPACT_PAD_X` around, `COMPACT_H` tall (R6:
    /// this owns the whole section; the panel only clips its height).
    fn compact_section(&self, body: impl IntoElement) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id.clone())
            .debug_selector(|| "now-playing-section".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h(px(COMPACT_H))
            .py(px(COMPACT_PAD_Y))
            .px(px(COMPACT_PAD_X))
            .border_t_1()
            .border_color(color::HAIRLINE)
            .bg(color::SURFACE)
            .child(body)
    }

    /// The Bot's square, then `text_col`, then the controls.
    fn compact_row(&self, text_col: impl IntoElement, toggle_icon: IconName) -> gpui::Div {
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(COMPACT_ROW_GAP))
            .h(px(COMPACT_ROW_H))
            .pl(px(COMPACT_INSET))
            .min_w_0();
        if let Some(bot) = &self.bot {
            row = row.child(
                Avatar::new((self.id.clone(), "bot"), bot.clone())
                    .shape(AvatarShape::Bot)
                    .size(AvatarSize::Sug),
            );
        }
        row.child(text_col)
            .child(self.compact_controls(toggle_icon))
    }

    fn compact(self, _cx: &App) -> AnyElement {
        let Some(track) = self.track.clone() else {
            return match self.unavailable.clone() {
                Some(words) => self.compact_unavailable(words),
                None => div().into_any_element(),
            };
        };
        let duration = track.duration_s;
        let position = self.position_s.clamp(0.0, duration.max(0.0));
        let paused = (!self.playing).then(|| self.labels.paused.clone());
        let sub = compact_time(paused.as_deref(), position, duration);
        let toggle_icon = if self.playing {
            IconName::Pause
        } else {
            IconName::Play
        };
        let title_h = COMPACT_ROW_H - COMPACT_TIME_LINE;
        let text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                line(track.title.clone(), text::BTN, title_h, color::FG)
                    .ellipsis()
                    .probe("now-playing-title"),
            )
            .child(
                line(sub, text::MICRO, COMPACT_TIME_LINE, color::FG_2)
                    .ellipsis()
                    .probe("now-playing-time"),
            );
        let bar = div()
            .ml(px(COMPACT_INSET))
            .mt(px(COMPACT_BAR_GAP))
            .child(self.bar(COMPACT_BAR));
        let (opacity, offset) = self.row;
        self.compact_section(offset_style(
            div()
                .flex()
                .flex_col()
                .child(self.compact_row(text_col, toggle_icon))
                .child(bar),
            opacity,
            offset,
        ))
        .into_any_element()
    }

    /// [`Self::compact`] while the player cannot be read: the Bot, the neutral line, play/pause and skip; no time, no bar.
    /// The same `COMPACT_H` section.
    fn compact_unavailable(self, words: SharedString) -> AnyElement {
        let (toggle_icon, _) = self.toggle_icon();
        let text_col = div().flex().flex_col().flex_1().min_w_0().child(
            line(words, text::BTN, COMPACT_ROW_H, color::FG_3)
                .ellipsis()
                .probe("now-playing-title"),
        );
        let (opacity, offset) = self.row;
        self.compact_section(offset_style(
            self.compact_row(text_col, toggle_icon),
            opacity,
            offset,
        ))
        .into_any_element()
    }

    fn toggle_icon(&self) -> (IconName, &SharedString) {
        if self.playing {
            (IconName::Pause, &self.labels.pause)
        } else {
            (IconName::Play, &self.labels.play)
        }
    }

    /// The stage bar (NowPlaying.css `.d-np--stage`, NowPlaying.tsx's `stage` branch): 48px, the Bot's 28px square, the
    /// equaliser bars while playing, the title and meta over a 3px bar with `pos / dur`, play/pause, skip, stop and "n up
    /// next". Not drawn without a track. The phone's layout (no meta, no count) is not the desktop's.
    fn stage(self, cx: &App) -> AnyElement {
        let Some(track) = self.track.clone() else {
            return div().into_any_element();
        };
        let position = self.position_s.clamp(0.0, track.duration_s.max(0.0));
        let mut title_line = div().flex().items_baseline().gap(px(8.0)).min_w_0().child(
            div().min_w_0().child(
                line(
                    track.title.clone(),
                    text::UI,
                    root_line_height(text::UI),
                    color::FG,
                )
                .weight(font::WEIGHT_DISPLAY)
                .ellipsis(),
            ),
        );
        if let Some(meta) = &self.meta {
            title_line = title_line.child(
                div().min_w_0().child(
                    line(
                        meta.clone(),
                        text::META,
                        root_line_height(text::META),
                        color::FG_3,
                    )
                    .ellipsis(),
                ),
            );
        }
        let bar_line = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .child(div().flex_1().child(self.bar(3.0)))
            .child(line(
                format!(
                    "{} / {}",
                    player_time(position),
                    player_time(track.duration_s)
                ),
                text::MICRO,
                root_line_height(text::MICRO),
                color::FG_3,
            ));
        let text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .child(title_line)
            .child(bar_line);
        let mut row = div()
            .id(self.id.clone())
            .debug_selector(|| "now-playing-stage".to_owned())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .h(px(48.0))
            .pl(px(10.0))
            .pr(px(8.0))
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::HAIRLINE_2)
            .rounded(radius::XL);
        if let Some(bot) = &self.bot {
            row = row.child(
                Avatar::new((self.id.clone(), "bot"), bot.clone())
                    .shape(AvatarShape::Bot)
                    .size(AvatarSize::NpStage),
            );
        }
        if self.playing {
            row = row.child(equaliser((self.id.clone(), "bars"), 11.0, cx));
        }
        let toggle_icon = if self.playing {
            IconName::Pause
        } else {
            IconName::Play
        };
        let stage_bar = row
            .child(text_col)
            .child(self.control(
                (self.id.clone(), "toggle").into(),
                toggle_icon,
                14.0,
                (32.0, 32.0),
                self.on_toggle.clone(),
                true,
            ))
            .child(self.control(
                (self.id.clone(), "skip").into(),
                IconName::SkipForward,
                14.0,
                (32.0, 32.0),
                self.on_skip.clone(),
                false,
            ))
            .child(self.control(
                (self.id.clone(), "stop").into(),
                IconName::Square,
                13.0,
                (32.0, 32.0),
                self.on_stop.clone(),
                false,
            ))
            .child(
                div()
                    .debug_selector(|| "now-playing-stage-up-next".to_owned())
                    .flex_none()
                    .px(px(6.0))
                    .child(line(
                        self.labels.up_next.clone(),
                        text::META,
                        root_line_height(text::META),
                        color::FG_3,
                    )),
            );
        // The stage bar's entrance runs on `--ease-out`, the others' on `ease`.
        rise_in(
            stage_bar,
            (self.id.clone(), "rise"),
            motion::PLAYER_BAR,
            motion::EASE_OUT,
            cx,
        )
    }

    /// The height the card variant takes in a row (NowPlaying.css), in layout px: the 1px edge twice; the head (12px above
    /// the 52px art, 10px below); the progress block (the 4px bar, 4px, the times' micro line); the controls (6px, 30px
    /// buttons, 8px). With the queue open and rows in it: its 1px rule, 4px above, 30px a row and 6px below. The log
    /// lays its rows out from heights, so the card says its own (R21).
    pub fn card_height(queue_rows: usize, queue_open: bool) -> f32 {
        let edge = 2.0;
        let head = 12.0 + 52.0 + 10.0;
        let progress = 4.0 + 4.0 + line_height(text::MICRO, 1.4);
        let controls = 6.0 + 30.0 + 8.0;
        // `card` draws the list only for a queue with rows in it.
        let queue = if queue_open && queue_rows > 0 {
            1.0 + 4.0 + 30.0 * queue_rows as f32 + 6.0
        } else {
            0.0
        };
        edge + head + progress + controls + queue
    }

    fn card(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let focus = window.use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        });
        let handle = focus.read(cx).clone();
        let duration = self.track.as_ref().map_or(0.0, |t| t.duration_s);
        let position = self.position_s.clamp(0.0, duration.max(0.0));
        let live = self.track.is_some() && self.playing;
        let state_colour = if live { color::OK } else { color::FG_3 };
        let title = self
            .track
            .as_ref()
            .map_or_else(|| self.labels.idle.clone(), |t| t.title.clone());
        let art = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(52.0))
            .rounded(radius::SEG)
            .bg(color::HOVER)
            .child(Icon::new(IconName::Music).size(px(18.0)).color(color::FG_4));
        // The state line: the 9px equaliser (while it plays) before the label, 6px apart.
        let mut state_line = div().flex().items_center().gap(px(6.0));
        if live {
            state_line = state_line.child(equaliser((self.id.clone(), "bars"), 9.0, cx));
        }
        let mut text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.0))
            .justify_center()
            .child(
                state_line.child(
                    line(
                        self.state_label().to_uppercase(),
                        text::CHIP,
                        line_height(text::CHIP, 1.4),
                        state_colour,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .tracking(0.12),
                ),
            );
        text_col = text_col.child(
            line(title, text::INPUT, line_height(text::INPUT, 1.4), color::FG)
                .weight(font::WEIGHT_DISPLAY)
                .ellipsis(),
        );
        if let Some(meta) = &self.meta {
            text_col = text_col.child(
                line(
                    meta.clone(),
                    text::XS,
                    line_height(text::XS, 1.4),
                    color::FG_2,
                )
                .ellipsis(),
            );
        }
        let head = div()
            .flex()
            .gap(px(12.0))
            .px(px(12.0))
            .pt(px(12.0))
            .pb(px(10.0))
            .child(art)
            .child(text_col);
        let times = div()
            .flex()
            .justify_between()
            .mt(px(4.0))
            .child(line(
                player_time(position),
                text::MICRO,
                line_height(text::MICRO, 1.4),
                color::FG_3,
            ))
            .child(line(
                player_time(duration),
                text::MICRO,
                line_height(text::MICRO, 1.4),
                color::FG_3,
            ));
        let progress_row = div().px(px(12.0)).child(self.bar(4.0)).child(times);

        let toggle_icon = if self.playing {
            IconName::Pause
        } else {
            IconName::Play
        };
        let mut controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .pt(px(6.0))
            .pb(px(8.0));
        controls = controls
            .child(self.control(
                (self.id.clone(), "toggle").into(),
                toggle_icon,
                15.0,
                (34.0, 30.0),
                self.on_toggle.clone(),
                true,
            ))
            .child(self.control(
                (self.id.clone(), "skip").into(),
                IconName::SkipForward,
                15.0,
                (32.0, 30.0),
                self.on_skip.clone(),
                false,
            ))
            .child(self.control(
                (self.id.clone(), "stop").into(),
                IconName::Square,
                14.0,
                (32.0, 30.0),
                self.on_stop.clone(),
                false,
            ));
        if let Some(volume) = &self.volume {
            controls = controls.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .ml(px(6.0))
                    .child(
                        Icon::new(IconName::Volume2)
                            .size(px(13.0))
                            .color(color::FG_3),
                    )
                    .child(line(
                        volume.clone(),
                        text::META,
                        line_height(text::META, 1.4),
                        color::FG_3,
                    )),
            );
        }
        let open = self.queue_open;
        let on_queue = self.on_queue.clone();
        let toggle_fg = if open { color::ACCENT } else { color::FG_2 };
        let queue_toggle = div()
            .id((self.id.clone(), "queue-toggle"))
            .a11y(Role::Button, self.labels.queue.clone())
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(9.0))
            .rounded(radius::MD)
            .bg(if open {
                color::ACCENT_OPEN
            } else {
                gpui::transparent_black()
            })
            .tab_index(0)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(
                Icon::new(IconName::ListMusic)
                    .size(px(13.0))
                    .color(toggle_fg),
            )
            .child(line(
                self.labels.queue.clone(),
                text::XS,
                line_height(text::XS, 1.4),
                toggle_fg,
            ))
            .on_click(move |_: &ClickEvent, window, cx| {
                if let Some(f) = &on_queue {
                    f(!open, window, cx);
                }
            });
        controls = controls.child(div().flex_1()).child(queue_toggle);

        // The card is one tab stop (Space plays and pauses): named by its state and the track.
        let card_name = format!(
            "{}: {}",
            self.state_label(),
            self.track
                .as_ref()
                .map_or_else(|| self.labels.idle.clone(), |t| t.title.clone())
        );
        let mut card = div()
            .id(self.id.clone())
            .a11y(Role::Group, card_name)
            .track_focus(&handle)
            .flex()
            .flex_col()
            .max_w(px(442.0))
            .overflow_hidden()
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::CARD_EDGE)
            .rounded(radius::XL)
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(head)
            .child(progress_row)
            .child(controls);
        // Space on the card itself (not on a control inside it) plays and pauses.
        let (on_toggle, can, blocked, refused) = (
            self.on_toggle.clone(),
            self.can_control,
            self.blocked.clone(),
            self.on_refused.clone(),
        );
        let has_track = self.track.is_some();
        let own = handle.clone();
        card = card.on_key_down(move |event, window, cx| {
            if event.keystroke.key != "space" || !own.is_focused(window) || !has_track {
                return;
            }
            if can {
                if let Some(f) = &on_toggle {
                    f(window, cx);
                }
            } else if let Some(refused) = &refused {
                refused(on_toggle.clone(), window, cx);
            } else if !blocked.is_empty() {
                show_error_toast_in(
                    Some(window.window_handle().window_id()),
                    blocked.clone(),
                    cx,
                );
            }
            cx.stop_propagation();
        });
        if open && !self.queue.is_empty() {
            let rows = self.queue.iter().enumerate().map(|(i, q)| {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(30.0))
                    .px(px(6.0))
                    .rounded(radius::ROW)
                    .child(div().w(px(16.0)).flex_none().child(line(
                        (i + 1).to_string(),
                        text::MICRO,
                        line_height(text::MICRO, 1.4),
                        color::FG_3,
                    )))
                    .child(
                        div().flex_1().min_w_0().child(
                            line(
                                q.title.clone(),
                                text::UI,
                                line_height(text::UI, 1.4),
                                color::FG,
                            )
                            .ellipsis(),
                        ),
                    )
                    .child(line(
                        q.by.clone(),
                        text::MICRO,
                        line_height(text::MICRO, 1.4),
                        color::FG_3,
                    ))
                    .child(
                        div()
                            .w(px(34.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .child(line(
                                q.duration_s.map(player_time).unwrap_or_default(),
                                text::META,
                                line_height(text::META, 1.4),
                                color::FG_3,
                            )),
                    );
                if q.current {
                    row = row.bg(color::ACCENT_HOVER);
                }
                row
            });
            let list = div()
                .id((self.id.clone(), "queue"))
                .flex()
                .flex_col()
                .px(px(6.0))
                .pt(px(4.0))
                .pb(px(6.0))
                .border_t_1()
                .border_color(color::HAIRLINE)
                .children(rows);
            card = card.child(rise_in(
                list,
                (self.id.clone(), "queue-rise"),
                motion::QUEUE,
                EASE,
                cx,
            ));
        }
        rise_in(card, (self.id.clone(), "rise"), motion::PLAYER, EASE, cx)
    }
}

impl RenderOnce for NowPlaying {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.variant {
            NowPlayingVariant::Compact => self.compact(cx),
            NowPlayingVariant::Stage => self.stage(cx),
            NowPlayingVariant::Card => self.card(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_m_ss() {
        assert_eq!(player_time(0.0), "0:00");
        assert_eq!(player_time(37.9), "0:37");
        assert_eq!(player_time(214.0), "3:34");
        assert_eq!(player_time(-3.0), "0:00");
        assert_eq!(player_time(3600.0), "60:00");
    }

    #[test]
    fn the_bar_fills_the_position_of_the_track_and_never_past_it() {
        assert_eq!(progress(0.0, 200.0), 0.0);
        assert_eq!(progress(50.0, 200.0), 0.25);
        assert_eq!(progress(500.0, 200.0), 1.0);
        assert_eq!(progress(-5.0, 200.0), 0.0);
        assert_eq!(progress(10.0, 0.0), 0.0);
    }

    #[test]
    fn the_card_height_follows_the_css() {
        // 2 (edge) + 74 (head) + 4 + 4 + 14 (the micro line) + 44 (controls).
        assert_eq!(NowPlaying::card_height(0, false), 2.0 + 74.0 + 22.0 + 44.0);
        assert_eq!(
            NowPlaying::card_height(3, true) - NowPlaying::card_height(3, false),
            1.0 + 4.0 + 90.0 + 6.0
        );
        // An open queue with no rows draws no list.
        assert_eq!(
            NowPlaying::card_height(0, true),
            NowPlaying::card_height(0, false)
        );
    }

    #[test]
    fn the_compact_time_has_no_now_playing_prefix() {
        assert_eq!(compact_time(None, 41.0, 69.0), "0:41 / 1:09");
        assert_eq!(
            compact_time(Some("Paused"), 41.0, 69.0),
            "Paused \u{b7} 0:41 / 1:09"
        );
    }

    /// Voice panel, Motion, Now playing (Task 7 fix ruling 1): while the row rises, only the row and bar move; the
    /// section, and so its fill and top hairline, stays where it is (no second hairline travels with the row).
    #[gpui::test]
    fn the_rising_row_moves_without_its_section(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render};
        struct Host(f32, f32);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let w = SharedString::from("w");
                let labels = NowPlayingLabels {
                    playing: w.clone(),
                    paused: w.clone(),
                    stopped: w.clone(),
                    idle: w.clone(),
                    play: w.clone(),
                    pause: w.clone(),
                    skip: w.clone(),
                    stop: w.clone(),
                    queue: w.clone(),
                    up_next: w,
                };
                div().w(px(240.0)).child(
                    NowPlaying::new("np", NowPlayingVariant::Compact, labels)
                        .track(Some(PlayerTrack {
                            title: "Song".into(),
                            duration_s: 200.0,
                        }))
                        .row_motion(self.0, self.1),
                )
            }
        }
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut shot = |opacity: f32, offset: f32| {
            let (_, vcx) = cx.add_window_view(move |_, _| Host(opacity, offset));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            (
                vcx.debug_bounds("now-playing-section")
                    .expect("the section"),
                vcx.debug_bounds("now-playing-title").expect("the title"),
            )
        };
        let (still_section, still_title) = shot(1.0, 0.0);
        let (rising_section, rising_title) = shot(0.0, 8.0);
        assert_eq!(
            rising_section, still_section,
            "the section and its hairline stay put"
        );
        assert_eq!(
            f32::from(rising_title.top() - still_title.top()),
            8.0,
            "the row is 8px low"
        );
    }

    #[test]
    fn the_compact_section_is_58px() {
        // 1 (hairline) + 10 (pad) + 28 (row) + 6 (gap) + 3 (bar) + 10 (pad).
        assert_eq!(1.0 + 10.0 + 28.0 + 6.0 + 3.0 + 10.0, COMPACT_H);
        assert_eq!(
            1.0 + COMPACT_PAD_Y + COMPACT_ROW_H + COMPACT_BAR_GAP + COMPACT_BAR + COMPACT_PAD_Y,
            COMPACT_H
        );
    }

    #[test]
    fn up_next_counts_the_queue_without_the_track_playing() {
        let row = |current| QueueRow {
            title: "t".into(),
            by: "b".into(),
            duration_s: None,
            current,
        };
        assert_eq!(up_next(&[row(true), row(false), row(false)]), 2);
        assert_eq!(up_next(&[row(true)]), 0);
        assert_eq!(up_next(&[]), 0);
    }
}
