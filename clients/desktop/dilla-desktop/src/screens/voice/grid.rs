//! The sizes of the stage's tiles and call bar. They follow from the room the stage has beside whatever is open next to
//! it, never from the window's width (`docs/design/voice-room-handoff/`, boards N-900 to N-1240). Nothing is drawn here.

use dilla_desktop_ui::text::text_advance;
use dilla_desktop_ui::tokens::text;

use super::m;

/// A tile is never narrower while the stage has room for one: a grid that needs smaller ones scrolls.
const TILE_MIN_W: f32 = 160.0;

/// How the grid lays `n` tiles out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFit {
    pub tile_w: f32,
    pub tile_h: f32,
    pub cols: usize,
    /// The rows are higher than the body.
    pub scrolls: bool,
}

/// The share of the stage's width a tile takes, and its greatest width: up to two tiles, up to four, more.
fn band(n: usize) -> (f32, f32) {
    match n {
        0..=2 => (0.46, 560.0),
        3..=4 => (0.46, 420.0),
        _ => (0.315, 340.0),
    }
}

/// The body of a stage `stage_w` wide.
pub fn body_w(stage_w: f32) -> f32 {
    (stage_w - 2.0 * m::STAGE_PAD).max(0.0)
}

fn tile_h(tile_w: f32) -> f32 {
    (tile_w * 9.0 / 16.0).round_ties_even()
}

/// How high `n` tiles in `cols` columns are.
fn rows_h(n: usize, cols: usize, tile_h: f32) -> f32 {
    let rows = n.div_ceil(cols.max(1)) as f32;
    rows * tile_h + (rows - 1.0).max(0.0) * m::TILE_GAP
}

/// The tiles of a stage `stage_w` wide with a body `body_h` high. The count's own size if its rows fit; else the widest
/// tiles whose rows do; else as many columns as [`TILE_MIN_W`] allows, and the grid scrolls.
pub fn fit_grid(stage_w: f32, body_h: f32, n: usize) -> GridFit {
    let n = n.max(1);
    let body = body_w(stage_w);
    let (share, cap) = band(n);
    let fit = |tile_w: f32, cols: usize| {
        let tile_h = tile_h(tile_w);
        GridFit {
            tile_w,
            tile_h,
            cols,
            scrolls: rows_h(n, cols, tile_h) > body_h,
        }
    };
    let own = cap.min((stage_w * share).floor()).min(body);
    if own >= TILE_MIN_W {
        let cols = ((body + m::TILE_GAP) / (own + m::TILE_GAP)).floor() as usize;
        let own = fit(own, cols.clamp(1, n));
        if !own.scrolls {
            return own;
        }
    }
    let mut last = fit(cap.min(body.floor()), 1);
    for cols in 1..=n {
        let gaps = m::TILE_GAP * (cols - 1) as f32;
        let tile_w = cap.min(((body - gaps) / cols as f32).floor());
        if tile_w < TILE_MIN_W {
            break;
        }
        last = fit(tile_w, cols);
        if !last.scrolls {
            break;
        }
    }
    last
}

/// The focused tile over its film strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusedFit {
    pub w: f32,
    pub h: f32,
    /// The room over it: it stands in the middle of what the strip leaves.
    pub top: f32,
    /// The height of the strip's tiles.
    pub strip_h: f32,
}

/// The focused tile: as wide as the body, or as the height left allows. Every height is whole pixels of a display with
/// `scale` of them to one of ours: a fraction of one moves a tile's caption against its box.
pub fn fit_focused(stage_w: f32, body_h: f32, scale: f32) -> FocusedFit {
    let whole = |v: f32| (v * scale).round_ties_even() / scale;
    let strip_h = whole(m::FILM_TILE_W * 9.0 / 16.0);
    let room = (body_h - strip_h - m::TILE_GAP).max(0.0);
    let w = body_w(stage_w).min((room * 16.0 / 9.0).floor());
    let h = whole(tile_h(w));
    FocusedFit {
        w,
        h,
        top: whole((room - h).max(0.0) / 2.0),
        strip_h,
    }
}

/// What the call bar shows, from all of it to the least. Mute and Leave are always there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum BarStep {
    /// The glyph, the word and the key.
    Keycaps,
    Words,
    /// Leave keeps its word.
    Glyphs,
    LeaveGlyph,
    /// Too narrow for every control: the sidebar has the ones that go.
    NoCamera,
    NoShare,
    MuteAndLeave,
}

impl BarStep {
    const ALL: [BarStep; 7] = [
        Self::Keycaps,
        Self::Words,
        Self::Glyphs,
        Self::LeaveGlyph,
        Self::NoCamera,
        Self::NoShare,
        Self::MuteAndLeave,
    ];

    /// The least stage the design gives it.
    fn least_stage(self) -> f32 {
        match self {
            Self::Keycaps => 720.0,
            Self::Words => 600.0,
            _ => 0.0,
        }
    }

    pub fn words(self) -> bool {
        self <= Self::Words
    }
}

/// What the call bar's buttons say now.
pub struct BarSays<'a> {
    /// Mute's and Deafen's word and key.
    pub mute: (&'a str, &'a str),
    pub deafen: (&'a str, &'a str),
    pub camera: &'a str,
    /// Share's word, or while sharing its label and the arrow beside it.
    pub share: &'a str,
    pub sharing: bool,
    pub leave: &'a str,
}

/// How wide the bar is at `step`, without its left block, which gives way.
fn bar_w(says: &BarSays, step: BarStep) -> f32 {
    let word = |w: &str, shown: bool| {
        if shown {
            m::BAR_BUTTON_GAP + text_advance(w, text::BTN.into())
        } else {
            0.0
        }
    };
    let button = |(w, key): (&str, &str)| {
        // The key's ⇧ is drawn in a wider face than the mono: as wide as it is high, at the most.
        let shift = key.matches('⇧').count() as f32 * f32::from(text::MICRO);
        let key = if step == BarStep::Keycaps && !key.is_empty() {
            m::BAR_BUTTON_GAP + text_advance(key, text::MICRO.into()) + shift
        } else {
            0.0
        };
        let edges = 2.0 * (m::BAR_BUTTON_PAD_X + 1.0);
        (edges + m::BAR_GLYPH + word(w, step.words()) + key).max(m::BAR_BUTTON_MIN_W)
    };
    let share = if says.sharing {
        let label = if step.words() {
            let w = 2.0 * m::BAR_BUTTON_PAD_X + m::BAR_GLYPH + word(says.share, true);
            w.clamp(m::SHARE_LABEL_MIN_W, m::SHARE_LABEL_MAX_W)
        } else {
            m::BAR_BUTTON_MIN_W
        };
        label + m::QUALITY_SEAM + m::QUALITY_W
    } else {
        button((says.share, ""))
    };
    let leave = 2.0 * m::BAR_LEAVE_PAD_X + m::BAR_GLYPH;
    let leave = leave + word(says.leave, step < BarStep::LeaveGlyph);
    let leave = m::BAR_LEAVE_GAP + leave.max(m::BAR_BUTTON_MIN_W);
    let shown = [
        (true, button(says.mute)),
        (step < BarStep::MuteAndLeave, button(says.deafen)),
        (step < BarStep::NoCamera, button((says.camera, ""))),
        (step < BarStep::NoShare, share),
    ];
    let shown = shown.into_iter().filter(|(on, _)| *on);
    let before_leave: f32 = shown.map(|(_, w)| w + m::CONTROLS_GAP).sum();
    // The left block may shrink to nothing; its gap stays.
    2.0 * m::BAR_PAD_X + m::CONTROLS_GAP + before_leave + leave
}

/// The fullest step that the design allows a stage `stage_w` wide and that fits it with what the buttons say now.
pub fn bar_step(stage_w: f32, says: &BarSays) -> BarStep {
    BarStep::ALL
        .into_iter()
        .find(|step| stage_w >= step.least_stage() && stage_w >= bar_w(says, *step))
        .unwrap_or(BarStep::MuteAndLeave)
}

/// Whether the call bar has room for its left block, the call's name and state.
pub fn bar_shows_place(stage_w: f32) -> bool {
    stage_w >= 440.0
}

/// The scroll that shows tile `at` whole with the grid moved as little as may be from `scroll_y`.
pub fn reveal(fit: &GridFit, n: usize, at: usize, scroll_y: f32, body_h: f32) -> f32 {
    let top = (at / fit.cols) as f32 * (fit.tile_h + m::TILE_GAP);
    let most = (rows_h(n, fit.cols, fit.tile_h) - body_h).max(0.0);
    let y = scroll_y.max(top + fit.tile_h - body_h).min(top);
    y.clamp(0.0, most)
}

/// The scroll thumb of a grid that scrolls: how far down it starts and how high it is.
pub fn thumb(fit: &GridFit, n: usize, scroll_y: f32, body_h: f32) -> (f32, f32) {
    let all = rows_h(n, fit.cols, fit.tile_h).max(body_h);
    (scroll_y / all * body_h, body_h / all * body_h)
}

/// How many of the `n` tiles lie wholly or partly under the body's lower edge, with the grid scrolled down by `scroll_y`.
pub fn below(fit: &GridFit, n: usize, scroll_y: f32, body_h: f32) -> usize {
    let edge = scroll_y + body_h + 0.5;
    let under = |i: &usize| {
        let row = (i / fit.cols) as f32;
        row * (fit.tile_h + m::TILE_GAP) + fit.tile_h > edge
    };
    (0..n).filter(under).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each board's stage, body and people, and the tiles it draws.
    #[test]
    fn the_boards_sizes() {
        for (board, stage_w, body_h, n, (w, h), cols, scrolls) in [
            ("Main", 907.0, 720.0, 2, (417.0, 235.0), 2, false),
            ("S-Eight", 907.0, 720.0, 8, (285.0, 160.0), 3, false),
            ("S-Paused", 799.0, 720.0, 5, (251.0, 141.0), 2, false),
            ("N-1239", 939.0, 620.0, 5, (295.0, 166.0), 3, false),
            ("N-1240-Members", 707.0, 620.0, 5, (222.0, 125.0), 2, false),
            ("N-1240-Chat", 599.0, 620.0, 5, (188.0, 106.0), 2, false),
            ("N-1024", 491.0, 460.0, 5, (226.0, 127.0), 2, false),
            ("N-900-Members", 375.0, 420.0, 8, (168.0, 94.0), 2, false),
            ("N-900-Closed", 600.0, 420.0, 8, (184.0, 104.0), 3, false),
            ("N-900-Twelve", 375.0, 420.0, 12, (168.0, 94.0), 2, true),
        ] {
            let drawn = GridFit {
                tile_w: w,
                tile_h: h,
                cols,
                scrolls,
            };
            assert_eq!(fit_grid(stage_w, body_h, n), drawn, "{board}");
        }
    }

    #[test]
    fn no_layout_overflows() {
        for stage_w in (300..2600).step_by(7).map(|w| w as f32) {
            for body_h in [200.0, 420.0, 640.0, 1000.0] {
                for n in 1..=30 {
                    let f = fit_grid(stage_w, body_h, n);
                    let gaps = |k: usize| (k - 1) as f32 * m::TILE_GAP;
                    let w = f.cols as f32 * f.tile_w + gaps(f.cols);
                    assert!(w <= stage_w - 28.0, "{stage_w} {body_h} {n}: {f:?}");
                    let rows = n.div_ceil(f.cols);
                    let h = rows as f32 * f.tile_h + gaps(rows);
                    assert!(f.scrolls || h <= body_h, "{stage_w} {body_h} {n}: {f:?}");
                }
            }
        }
    }

    #[test]
    fn the_focused_tile() {
        let size = |stage_w, body_h| {
            let f = fit_focused(stage_w, body_h, 2.0);
            (f.w, f.h)
        };
        assert_eq!(size(799.0, 720.0), (771.0, 434.0));
        assert_eq!(size(375.0, 420.0), (347.0, 195.0));
        assert_eq!(size(375.0, 100.0), (0.0, 0.0), "no room at all");
    }

    /// Three quarters of a pixel of the strip's height once moved the caption of the tile over it.
    #[test]
    fn a_focused_tile_and_its_strip_stand_on_whole_device_pixels() {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            for stage_w in [600.0, 908.0, 980.0, 1140.0] {
                for body_h in 300..900 {
                    // The body itself does: the window lays it out so.
                    let body_h = (body_h as f32 * scale).round() / scale;
                    let f = fit_focused(stage_w, body_h, scale);
                    for v in [f.h, f.top, f.strip_h] {
                        let device = v * scale;
                        let off = (device - device.round()).abs();
                        assert!(off < 0.001, "{scale} {stage_w} {body_h}: {f:?}");
                    }
                    let room = body_h - f.strip_h - m::TILE_GAP;
                    let under = room - f.top - f.h;
                    assert!(under > -1.0, "{scale} {stage_w} {body_h}: {f:?}");
                    assert!(
                        (under - f.top).abs() <= 1.0,
                        "in the middle: {scale} {stage_w} {body_h}: {f:?}"
                    );
                }
            }
        }
        assert_eq!(fit_focused(980.0, 620.0, 2.0).strip_h, 106.0);
    }

    const KEYS: (&str, &str) = ("Ctrl⇧M", "Ctrl⇧D");

    fn says<'a>(mute: &'a str, deafen: &'a str, live: Option<&'a str>) -> BarSays<'a> {
        BarSays {
            mute: (mute, KEYS.0),
            deafen: (deafen, KEYS.1),
            camera: "Camera",
            share: live.unwrap_or("Share"),
            sharing: live.is_some(),
            leave: "Leave",
        }
    }

    #[test]
    fn the_bar_s_steps() {
        let quiet = says("Mute", "Deafen", None);
        for (w, step) in [
            (720.0, BarStep::Keycaps),
            (719.0, BarStep::Words),
            (600.0, BarStep::Words),
            (599.0, BarStep::Glyphs),
        ] {
            assert_eq!(bar_step(w, &quiet), step, "{w}");
        }
        assert!(bar_shows_place(440.0) && !bar_shows_place(439.0));
        // What the buttons say decides too: the least window while sharing, and a moderator's words.
        let live = says("Mute", "Deafen", Some("Sharing your screen"));
        assert_eq!(bar_step(600.0, &live), BarStep::Glyphs);
        assert_eq!(bar_step(719.0, &live), BarStep::Words);
        let held = says("Muted by a moderator", "Deafened by a moderator", None);
        assert_eq!(bar_step(720.0, &held), BarStep::Glyphs);
        assert_eq!(bar_step(760.0, &held), BarStep::Words);
    }

    /// Whatever stands in it, the bar fits a stage of any width; the controls go one by one, Mute and Leave never.
    #[test]
    fn the_bar_always_fits() {
        let long = "Sharing a window with a very long name";
        let mut last = BarStep::Keycaps;
        for w in (200..=1200).rev() {
            let w = w as f32;
            for (mute, deafen) in [
                ("Mute", "Deafen"),
                ("Unmute", "Undeafen"),
                ("Muted by a moderator", "Deafened by a moderator"),
            ] {
                for live in [None, Some(long)] {
                    let says = says(mute, deafen, live);
                    let step = bar_step(w, &says);
                    assert!(bar_w(&says, step) <= w, "{w} {mute} {live:?} {step:?}");
                }
            }
            let step = bar_step(w, &says("Mute", "Deafen", None));
            assert!(step >= last, "{w}: narrower shows no more");
            last = step;
        }
        assert!(last >= BarStep::NoCamera);
    }

    #[test]
    fn a_tile_is_revealed_with_the_least_scroll() {
        let fit = fit_grid(375.0, 420.0, 12);
        assert_eq!(reveal(&fit, 12, 0, 0.0, 420.0), 0.0);
        assert_eq!(reveal(&fit, 12, 11, 0.0, 420.0), 194.0, "the end");
        assert_eq!(reveal(&fit, 12, 9, 194.0, 420.0), 194.0, "in sight");
        assert_eq!(reveal(&fit, 12, 2, 194.0, 420.0), 104.0, "at the top");
        assert_eq!(
            thumb(&fit, 12, 194.0, 420.0).1.round(),
            287.0,
            "the board's"
        );
        let (top, h) = thumb(&fit, 12, 194.0, 420.0);
        assert!((top + h - 420.0).abs() < 0.01);
    }

    #[test]
    fn below_counts_the_hidden() {
        let twelve = fit_grid(375.0, 420.0, 12);
        assert_eq!(below(&twelve, 12, 0.0, 420.0), 4);
        let end = rows_h(12, twelve.cols, twelve.tile_h) - 420.0;
        assert_eq!(below(&twelve, 12, end, 420.0), 0);
    }
}
