//! What the connection statistics show, as pure functions of the call, the 1 s read and a few facts the dock holds:
//! the limits' tints, the pill, the hint, the units, the ping graph's geometry, the sections' rows and the Copy text.
//! Nothing here draws; `Tint` maps to a colour only where it is drawn.

use std::time::{Duration, Instant};

use dilla_client::features::voice_prefs::NoisePreference;
use dilla_client::state::voice::OwnCall;
use dilla_desktop_ui::motion;
use dilla_media::room::{IceCandidateType, IceServerTransportProtocol, LinkPath, LinkProtocol};
use dilla_media::{Limitation, ShareKind};
use gpui::SharedString;

use crate::screens::voice::conn::{CONN_EVERY, ConnSnapshot, MicLine, PING_WINDOW, VideoLine};
use crate::screens::voice::panel::{PanelLabel, UNREAD};
use crate::strings::{t, tf};

/// How a value is coloured: `Normal` is the text colour, `Ok` green (encryption that holds), `Warn` amber, `Danger`
/// red.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Normal,
    Ok,
    Warn,
    Danger,
}

/// Ping: amber from 150 ms, red over 300 ms (`link_quality`'s edges).
pub fn ping_tint(ms: Option<u32>) -> Tint {
    match ms {
        Some(ms) if ms > 300 => Tint::Danger,
        Some(ms) if ms >= 150 => Tint::Warn,
        _ => Tint::Normal,
    }
}

/// Packet loss: amber from 2 %, red over 5 %.
pub fn loss_tint(pct: Option<f32>) -> Tint {
    match pct {
        Some(p) if p > 5.0 => Tint::Danger,
        Some(p) if p >= 2.0 => Tint::Warn,
        _ => Tint::Normal,
    }
}

/// Jitter: amber from 30 ms, red over 60 ms.
pub fn jitter_tint(ms: Option<u32>) -> Tint {
    match ms {
        Some(ms) if ms > 60 => Tint::Danger,
        Some(ms) if ms >= 30 => Tint::Warn,
        _ => Tint::Normal,
    }
}

fn is_relayed(p: &LinkPath) -> bool {
    p.candidate == IceCandidateType::Relay
}

/// The path: amber when relayed, never red.
pub fn path_tint(p: Option<&LinkPath>) -> Tint {
    match p {
        Some(p) if is_relayed(p) => Tint::Warn,
        _ => Tint::Normal,
    }
}

/// The microphone's rate: amber under 24 kb/s, and only while this device is speaking (DTX sends almost nothing in
/// silence).
pub fn audio_rate_tint(kbps: Option<u32>, speaking: bool) -> Tint {
    match kbps {
        Some(k) if speaking && k < 24 => Tint::Warn,
        _ => Tint::Normal,
    }
}

/// "Held back by": amber for anything but nothing.
pub fn held_tint(l: Limitation) -> Tint {
    if l == Limitation::None {
        Tint::Normal
    } else {
        Tint::Warn
    }
}

/// Reconnects: amber from one.
pub fn reconnects_tint(n: u32) -> Tint {
    if n == 0 { Tint::Normal } else { Tint::Warn }
}

/// The header's pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pill {
    Good,
    Weak,
    Bad,
    Connecting,
    Paused,
}

/// The pill follows the panel label, and says Connecting while the media connection reconnects (unless paused).
pub fn pill_of(label: PanelLabel, reconnecting: bool) -> Pill {
    match label {
        PanelLabel::Paused => Pill::Paused,
        _ if reconnecting => Pill::Connecting,
        PanelLabel::Connected => Pill::Good,
        PanelLabel::Weak => Pill::Weak,
        PanelLabel::Bad => Pill::Bad,
        PanelLabel::Connecting => Pill::Connecting,
    }
}

impl Pill {
    fn key(self) -> &'static str {
        match self {
            Pill::Good => "voice.stats.pill.good",
            Pill::Weak => "voice.stats.pill.weak",
            Pill::Bad => "voice.stats.pill.bad",
            Pill::Connecting => "voice.stats.pill.connecting",
            Pill::Paused => "voice.stats.pill.paused",
        }
    }

    /// The pill's words.
    pub fn text(self) -> &'static str {
        t(self.key())
    }
}

/// The hint sentence under the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Loss,
    Ping,
    Jitter,
    Relay,
}

impl Hint {
    /// The sentence.
    pub fn text(self) -> &'static str {
        t(match self {
            Hint::Loss => "voice.stats.hint.loss",
            Hint::Ping => "voice.stats.hint.ping",
            Hint::Jitter => "voice.stats.hint.jitter",
            Hint::Relay => "voice.stats.hint.relay",
        })
    }
}

/// The first hint that applies (loss from 2 %, ping from 150 ms, jitter from 30 ms, a relayed path), none while
/// Connecting or Paused.
pub fn hint_of(
    pill: Pill,
    ping: Option<u32>,
    loss: Option<f32>,
    jitter: Option<u32>,
    path: Option<&LinkPath>,
) -> Option<Hint> {
    if matches!(pill, Pill::Connecting | Pill::Paused) {
        return None;
    }
    if loss.is_some_and(|p| p >= 2.0) {
        Some(Hint::Loss)
    } else if ping.is_some_and(|ms| ms >= 150) {
        Some(Hint::Ping)
    } else if jitter.is_some_and(|ms| ms >= 30) {
        Some(Hint::Jitter)
    } else if path.is_some_and(is_relayed) {
        Some(Hint::Relay)
    } else {
        None
    }
}

/// "{n} kb/s" under 1000 kb/s, "{x.x} Mb/s" from it.
pub fn rate_text(kbps: u32) -> String {
    if kbps < 1_000 {
        tf("voice.stats.kbps", &[("n", &kbps.to_string())])
    } else {
        tf("voice.stats.mbps", &[("n", &mbps(kbps))])
    }
}

fn mbps(kbps: u32) -> String {
    format!("{:.1}", f64::from(kbps) / 1_000.0)
}

/// Thousands grouped with a no-break space: "14 210".
pub fn count_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * 2);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

/// "{m} min" under an hour (0 under a minute), "{h} h {m} min" from an hour.
pub fn duration_text(d: Duration) -> String {
    let (h, m) = hours_minutes(d);
    match h {
        0 => tf("voice.stats.minutes", &[("m", &m.to_string())]),
        h => tf(
            "voice.stats.hours",
            &[("h", &h.to_string()), ("m", &m.to_string())],
        ),
    }
}

fn hours_minutes(d: Duration) -> (u64, u64) {
    let minutes = d.as_secs() / 60;
    (minutes / 60, minutes % 60)
}

/// The host of the media server's URL: no scheme, port, path or query. `None` when it does not parse or names an IP
/// address (an address is never shown or copied).
pub fn host_of(url: &str) -> Option<String> {
    match url::Url::parse(url).ok()?.host()? {
        url::Host::Domain(d) if !d.is_empty() => Some(d.to_owned()),
        _ => None,
    }
}

/// A codec's name from its mime type: "audio/opus" → "Opus", "video/VP8" → "VP8".
pub fn codec_name(mime: &str) -> String {
    let name = mime.rsplit('/').next().unwrap_or(mime);
    if name.eq_ignore_ascii_case("opus") {
        "Opus".to_owned()
    } else {
        name.to_ascii_uppercase()
    }
}

/// The ping graph's size.
pub const GRAPH_W: f32 = 334.0;
pub const GRAPH_H: f32 = 40.0;
/// Samples the graph spans.
const GRAPH_N: usize = 60;

fn window(samples: &[u32]) -> &[u32] {
    &samples[samples.len().saturating_sub(GRAPH_N)..]
}

/// The graph's top: max(40 ms, the highest sample × 1.1).
pub fn graph_top(samples: &[u32]) -> f32 {
    let max = samples.iter().copied().max().unwrap_or(0) as f32;
    (max * 1.1).max(40.0)
}

/// The graph's points for the newest 60 samples, newest at the right edge, one step (W / 59) apart; y from the
/// baseline (H) for 0 up toward 0 for the top.
pub fn graph_points(samples: &[u32]) -> Vec<(f32, f32)> {
    graph_points_at(samples, 0.0, graph_scale(samples))
}

/// The newest 60 samples' lowest, average (rounded) and highest; `None` with none.
pub fn graph_range(samples: &[u32]) -> Option<(u32, u32, u32)> {
    let s = window(samples);
    let (min, max) = (s.iter().copied().min()?, s.iter().copied().max()?);
    let sum: u64 = s.iter().map(|&v| u64::from(v)).sum();
    let avg = (sum as f64 / s.len() as f64).round() as u32;
    Some((min, avg, max))
}

/// How long the graph takes to glide one step: the sample interval, so with samples arriving on time the line scrolls at
/// one steady speed. A shrinking scale eases over it too.
pub const GLIDE_RUN: Duration = CONN_EVERY;

/// How long a number takes to ease to a new reading: about 0.8 of the sample interval, so the numbers glide almost all
/// the time between readings instead of snapping and waiting.
pub const NUMBER_RUN: Duration = Duration::from_millis(800);

/// How far a run of `run` that started `elapsed` ago is, 0 to 1, on CSS `ease-in-out` ([`motion::CSS_EASE_IN_OUT`]);
/// 1 from `run` on.
pub fn eased(elapsed: Duration, run: Duration) -> f32 {
    if elapsed.is_zero() {
        0.0
    } else if elapsed >= run {
        1.0
    } else {
        motion::cubic_bezier(
            motion::CSS_EASE_IN_OUT,
            elapsed.as_secs_f32() / run.as_secs_f32(),
        )
    }
}

/// One number easing from `from` to `to` over `run`, started at `at` (`None`: it rests at `to`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tween {
    from: f32,
    to: f32,
    at: Option<Instant>,
    run: Duration,
}

impl Tween {
    fn rest(to: f32) -> Self {
        Tween {
            from: to,
            to,
            at: None,
            run: Duration::ZERO,
        }
    }

    fn value(&self, now: Instant) -> f32 {
        match self.at {
            Some(at) if now.saturating_duration_since(at) < self.run => {
                self.from
                    + (self.to - self.from) * eased(now.saturating_duration_since(at), self.run)
            }
            _ => self.to,
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.at
            .is_some_and(|at| now.saturating_duration_since(at) < self.run)
    }
}

/// A value that eases between two real readings and appears at once otherwise: the first after it is made, and any
/// change to or from unread. A reading that is not a number counts as unread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Eased(Option<Tween>);

impl Eased {
    /// The newest reading, seen at `now`, eased over [`NUMBER_RUN`].
    pub fn set(&mut self, to: Option<f32>, now: Instant) {
        self.set_over(to, now, NUMBER_RUN);
    }

    /// The newest reading, seen at `now`, eased over `run`.
    pub fn set_over(&mut self, to: Option<f32>, now: Instant, run: Duration) {
        match (to.filter(|v| v.is_finite()), self.0.as_mut()) {
            (None, _) => self.0 = None,
            (Some(to), None) => self.0 = Some(Tween::rest(to)),
            (Some(to), Some(t)) if t.to == to => {}
            // From what is on screen, so a reading that arrives mid-ease does not jump.
            (Some(to), Some(t)) => {
                *t = Tween {
                    from: t.value(now),
                    to,
                    at: Some(now),
                    run,
                }
            }
        }
    }

    /// Shows `to` at once.
    pub fn jump(&mut self, to: Option<f32>) {
        self.0 = to.filter(|v| v.is_finite()).map(Tween::rest);
    }

    /// What is shown at `now`.
    pub fn value(&self, now: Instant) -> Option<f32> {
        self.0.map(|t| t.value(now))
    }

    /// Still on its way at `now`.
    pub fn moving(&self, now: Instant) -> bool {
        self.0.is_some_and(|t| t.moving(now))
    }
}

/// Whether `new` is `old` and one newer sample: appended (to a graph that had one), or appended with the oldest gone once
/// the ring is full.
pub fn one_step(old: &[u32], new: &[u32]) -> bool {
    match new.len().checked_sub(old.len()) {
        Some(1) => !old.is_empty() && new.starts_with(old),
        Some(0) => old.len() == PING_WINDOW && new[..new.len() - 1] == old[1..],
        _ => false,
    }
}

/// The most steps the line is ever drawn right of its place (a sample that lands mid-glide adds one to what is left).
const MAX_SHIFT: f32 = 2.0;

/// The graph's glide: after a new sample (only a [`one_step`] change) the line is drawn `from` steps right of its place
/// and scrolls left at one steady speed, reaching its place [`GLIDE_RUN`] later. It keeps the samples the ring dropped
/// while they are still drawn at the left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glide {
    last: Option<Vec<u32>>,
    /// The samples drawn: the read's, after up to [`MAX_SHIFT`] the ring has dropped.
    trail: Vec<u32>,
    at: Option<Instant>,
    from: f32,
}

impl Glide {
    /// The samples as read at `now`. The first list seen, an unchanged list (a held read) and a list that is not one
    /// step on (a rejoin) rest; a new sample continues from where the line is, one step further right.
    pub fn see(&mut self, pings: &[u32], now: Instant) {
        let shift = self.shift(now);
        match &mut self.last {
            Some(old) if old.as_slice() == pings => {}
            Some(old) => {
                if one_step(old, pings) {
                    self.from = (shift + 1.0).min(MAX_SHIFT);
                    self.at = Some(now);
                    if let Some(&newest) = pings.last() {
                        self.trail.push(newest);
                    }
                    let keep = pings.len() + MAX_SHIFT as usize;
                    let extra = self.trail.len().saturating_sub(keep);
                    self.trail.drain(..extra);
                } else {
                    self.at = None;
                    self.trail.clear();
                    self.trail.extend_from_slice(pings);
                }
                old.clear();
                old.extend_from_slice(pings);
            }
            None => {
                self.last = Some(pings.to_vec());
                self.trail = pings.to_vec();
            }
        }
    }

    /// How far right of its resting place the line is drawn at `now`, in steps: from `from` down to 0, linearly.
    pub fn shift(&self, now: Instant) -> f32 {
        self.at.map_or(0.0, |at| {
            let done = now.saturating_duration_since(at).as_secs_f32() / GLIDE_RUN.as_secs_f32();
            self.from * (1.0 - done.min(1.0))
        })
    }

    /// Still gliding at `now`.
    pub fn moving(&self, now: Instant) -> bool {
        self.at
            .is_some_and(|at| now.saturating_duration_since(at) < GLIDE_RUN)
    }

    /// The samples to draw: the trail when it ends with the read's (always, once seen), else the read's.
    fn drawn<'a>(&'a self, samples: &'a [u32]) -> &'a [u32] {
        if self.trail.ends_with(samples) {
            &self.trail
        } else {
            samples
        }
    }
}

/// The scale [`graph_points`] uses: [`graph_top`] of the newest 60 samples.
pub fn graph_scale(samples: &[u32]) -> f32 {
    graph_top(window(samples))
}

/// [`graph_points`] `shift` steps right of their place (0 to 2, clamped) on a scale of `top`: while `shift` is above 0
/// the samples before the newest 60 are drawn too (as many as the shift needs and `samples` has), so the oldest segment
/// slides out at the left as the newest slides in at the right. The drawing clips both.
pub fn graph_points_at(samples: &[u32], shift: f32, top: f32) -> Vec<(f32, f32)> {
    let shift = shift.clamp(0.0, MAX_SHIFT);
    let s = &samples[samples
        .len()
        .saturating_sub(GRAPH_N + shift.ceil() as usize)..];
    let step = GRAPH_W / (GRAPH_N - 1) as f32;
    let n = s.len();
    s.iter()
        .enumerate()
        .map(|(i, &v)| {
            (
                GRAPH_W - ((n - 1 - i) as f32 - shift) * step,
                GRAPH_H - v as f32 / top * GRAPH_H,
            )
        })
        .collect()
}

/// A rate a row shows, which eases on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateSlot {
    Mic,
    Receiving,
    Screen,
    Camera,
}

impl RateSlot {
    pub const ALL: [RateSlot; 4] = [
        RateSlot::Mic,
        RateSlot::Receiving,
        RateSlot::Screen,
        RateSlot::Camera,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// This rate in `snap`.
    fn of(self, snap: &ConnSnapshot) -> Option<u32> {
        let video = |kind: ShareKind| snap.videos.iter().find(|v| v.source == kind)?.kbps;
        match self {
            RateSlot::Mic => snap.mic.as_ref()?.kbps,
            RateSlot::Receiving => snap.receiving_kbps,
            RateSlot::Screen => video(ShareKind::Screen),
            RateSlot::Camera => video(ShareKind::Camera),
        }
    }
}

/// The popover's numbers on their way between readings, and the graph's glide (none of it under reduced motion). It
/// sees each new reading once ([`Smooth::see`]); a frame only reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Smooth {
    pub ping: Eased,
    pub jitter: Eased,
    pub loss: Eased,
    rates: [Eased; 4],
    top: Eased,
    glide: Glide,
}

impl Smooth {
    /// The true view and read at `now`.
    pub fn see(&mut self, view: &StatsView, snap: Option<&ConnSnapshot>, now: Instant) {
        let f = |v: Option<u32>| v.map(|v| v as f32);
        self.ping.set(f(view.ping), now);
        self.jitter.set(f(view.jitter), now);
        self.loss.set(view.loss, now);
        for slot in RateSlot::ALL {
            self.rates[slot.index()].set(f(snap.and_then(|s| slot.of(s))), now);
        }
        // The scale grows at once, so a spike is never cut at the top; it eases only as it shrinks.
        let need = graph_scale(&view.pings);
        if self.top.value(now).is_none_or(|shown| need >= shown) {
            self.top.jump(Some(need));
        } else {
            self.top.set_over(Some(need), now, GLIDE_RUN);
        }
        self.glide.see(&view.pings, now);
    }

    /// Anything still moving at `now`.
    pub fn moving(&self, now: Instant) -> bool {
        [&self.ping, &self.jitter, &self.loss, &self.top]
            .into_iter()
            .chain(&self.rates)
            .any(|e| e.moving(now))
            || self.glide.moving(now)
    }

    /// The rate in `slot` as shown at `now`, while it eases (`None`: the row shows its reading as it is).
    pub fn rate(&self, slot: RateSlot, now: Instant) -> Option<u32> {
        let e = &self.rates[slot.index()];
        e.moving(now)
            .then(|| e.value(now))
            .flatten()
            .map(|v| v.round().max(0.0) as u32)
    }

    /// The graph's points at `now`: scrolling after a new sample, on a scale never under the samples'.
    pub fn points(&self, samples: &[u32], now: Instant) -> Vec<(f32, f32)> {
        let need = graph_scale(samples);
        let top = self.top.value(now).map_or(need, |t| t.max(need));
        graph_points_at(self.glide.drawn(samples), self.glide.shift(now), top)
    }
}

/// A row whose value holds a rate: the words around it, so a frame can draw the row with the rate as it eases without
/// building the whole view again.
#[derive(Clone, Debug, PartialEq)]
pub struct RateParts {
    pub slot: RateSlot,
    before: String,
    after: String,
}

impl RateParts {
    /// The row's value with `kbps` for its rate.
    pub fn with(&self, kbps: u32) -> String {
        format!("{}{}{}", self.before, rate_text(kbps), self.after)
    }
}

/// Where the rate goes while the words around it are found.
const RATE_MARK: &str = "\u{1}";

/// The words around a read rate (`None` when unread: an unread rate shows "—" and never eases).
fn rate_parts(
    slot: RateSlot,
    kbps: Option<u32>,
    words: impl Fn(&str) -> String,
) -> Option<RateParts> {
    kbps?;
    let marked = words(RATE_MARK);
    let (before, after) = marked.split_once(RATE_MARK)?;
    Some(RateParts {
        slot,
        before: before.to_owned(),
        after: after.to_owned(),
    })
}

/// One row: label left, value right.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: SharedString,
    pub value: SharedString,
    pub tint: Tint,
    /// The words around the rate in `value`, when it holds a read one.
    pub rate: Option<RateParts>,
}

/// A micro heading and its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub heading: SharedString,
    pub rows: Vec<Row>,
}

/// What Copy prints, in English: `key: value` lines in the panel's order (between the version and time lines and the
/// ping samples line).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CopyFacts {
    pub lines: Vec<(&'static str, String)>,
    /// The 1 s reads' pings, oldest first.
    pub pings: Vec<u32>,
    /// The dock's real 2 s pings before them, oldest first (never a slot made up between two).
    pub earlier: Vec<u32>,
}

/// The panel's content.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsView {
    pub pill: Pill,
    pub ping: Option<u32>,
    pub jitter: Option<u32>,
    pub loss: Option<f32>,
    /// The graph's points: the slots filled from the dock's pings as the statistics opened, then the 1 s reads.
    pub pings: Vec<u32>,
    /// The real pings among them, oldest first: the dock's 2 s ones, then the 1 s reads. The graph's lowest, average
    /// and highest, and its name, come from these, never from a slot made up between two.
    pub real_pings: Vec<u32>,
    pub hint: Option<Hint>,
    pub sections: Vec<Section>,
    pub copy: CopyFacts,
}

/// What [`view_of`] reads.
pub struct StatsInput<'a> {
    pub call: &'a OwnCall,
    pub label: PanelLabel,
    /// The newest 1 s read; `None` before the first.
    pub snap: Option<&'a ConnSnapshot>,
    /// The media server's host ([`host_of`]).
    pub host: Option<String>,
    pub noise: NoisePreference,
    /// This device is speaking (its voice gate sends).
    pub speaking: bool,
    /// Time since the call first reached `In` on this channel.
    pub since: Option<Duration>,
}

/// The English the Copy text is made of: constants, never the string table, so a pasted report reads the same in every
/// locale.
pub mod copy {
    use super::*;

    pub const UNREAD: &str = "-";
    pub const VERSION: &str = "Dilla desktop";
    pub const TIME: &str = "Time (UTC)";
    pub const QUALITY: &str = "Quality";
    pub const PING: &str = "Ping";
    pub const JITTER: &str = "Jitter";
    pub const LOSS: &str = "Packet loss";
    pub const AUDIO_SENDING: &str = "Audio sending";
    pub const AUDIO_RECEIVING: &str = "Audio receiving";
    pub const LOST_OUT: &str = "Lost on the way out";
    pub const NOISE: &str = "Noise suppression";
    pub const SCREEN_SENDING: &str = "Screen sending";
    pub const SCREEN_CODEC: &str = "Screen codec and bitrate";
    pub const SCREEN_HELD: &str = "Screen held back by";
    pub const CAMERA_SENDING: &str = "Camera sending";
    pub const CAMERA_CODEC: &str = "Camera codec and bitrate";
    pub const CAMERA_HELD: &str = "Camera held back by";
    pub const SERVER: &str = "Media server";
    pub const PATH: &str = "Path";
    pub const ENCRYPTION: &str = "Encryption";
    pub const DECRYPT_FAILED: &str = "Frames that could not be decrypted";
    pub const SINCE: &str = "In this call for";
    pub const PINGS: &str = "Ping samples (ms, oldest first)";
    /// Before the dock's 2 s pings, which come before the 1 s reads' in the samples.
    pub const PINGS_EARLIER: &str = "(earlier: every 2 s)";

    pub fn pill(p: Pill) -> &'static str {
        match p {
            Pill::Good => "Good",
            Pill::Weak => "Weak",
            Pill::Bad => "Bad",
            Pill::Connecting => "Connecting",
            Pill::Paused => "Paused",
        }
    }

    pub fn rate(kbps: u32) -> String {
        if kbps < 1_000 {
            format!("{kbps} kb/s")
        } else {
            format!("{} Mb/s", mbps(kbps))
        }
    }

    pub fn held(l: Limitation) -> &'static str {
        match l {
            Limitation::None => "Nothing",
            Limitation::Bandwidth => "Your upload speed",
            Limitation::Cpu => "Your processor",
            Limitation::Other => "Something else",
        }
    }

    pub fn noise(n: NoisePreference) -> &'static str {
        match n {
            NoisePreference::Automatic => "Automatic",
            NoisePreference::Lightweight => "Lightweight",
            NoisePreference::Off => "Off",
        }
    }

    pub fn duration(d: Duration) -> String {
        match hours_minutes(d) {
            (0, m) => format!("{m} min"),
            (h, m) => format!("{h} h {m} min"),
        }
    }

    pub fn reconnects(n: u32) -> String {
        if n == 1 {
            "1 reconnect".to_owned()
        } else {
            format!("{n} reconnects")
        }
    }

    pub fn people(n: usize) -> String {
        if n == 1 {
            "1 person".to_owned()
        } else {
            format!("{n} people")
        }
    }
}

/// One fact twice: the panel's words and the Copy text's English.
struct Fact {
    shown: String,
    copied: String,
}

impl Fact {
    fn unread() -> Self {
        Fact {
            shown: UNREAD.to_owned(),
            copied: copy::UNREAD.to_owned(),
        }
    }

    fn rate(kbps: Option<u32>) -> Self {
        kbps.map_or_else(Fact::unread, |k| Fact {
            shown: rate_text(k),
            copied: copy::rate(k),
        })
    }
}

/// "48" for 48 000 Hz, "44.1" for 44 100.
fn khz(hz: u32) -> String {
    if hz.is_multiple_of(1_000) {
        (hz / 1_000).to_string()
    } else {
        format!("{:.1}", f64::from(hz) / 1_000.0)
    }
}

fn proto_of(p: &LinkPath) -> Option<(&'static str, &'static str)> {
    let relay = p.relay.filter(|_| is_relayed(p)).map(|r| match r {
        IceServerTransportProtocol::Udp => ("voice.stats.proto.udp", "UDP"),
        IceServerTransportProtocol::Tcp => ("voice.stats.proto.tcp", "TCP"),
        IceServerTransportProtocol::Tls => ("voice.stats.proto.tls", "TLS"),
    });
    relay.or(match p.protocol {
        LinkProtocol::Udp => Some(("voice.stats.proto.udp", "UDP")),
        LinkProtocol::Tcp => Some(("voice.stats.proto.tcp", "TCP")),
        LinkProtocol::Other => None,
    })
}

fn path_fact(p: Option<&LinkPath>) -> Fact {
    let Some(p) = p else { return Fact::unread() };
    let (shown, copied) = proto_of(p).map_or((UNREAD, copy::UNREAD), |(key, en)| (t(key), en));
    if is_relayed(p) {
        Fact {
            shown: tf("voice.stats.path.relayed", &[("proto", shown)]),
            copied: format!("Relayed · {copied}"),
        }
    } else {
        Fact {
            shown: tf("voice.stats.path.direct", &[("proto", shown)]),
            copied: format!("Direct · {copied}"),
        }
    }
}

fn mic_send(mic: Option<&MicLine>) -> (Fact, Option<RateParts>) {
    let Some(m) = mic else {
        return (Fact::unread(), None);
    };
    let (codec, khz) = (codec_name(&m.mime), khz(m.clock_hz));
    let rate = Fact::rate(m.kbps);
    let words = |rate: &str| {
        tf(
            "voice.stats.audio.send",
            &[("codec", &codec), ("khz", &khz), ("rate", rate)],
        )
    };
    let fact = Fact {
        shown: words(&rate.shown),
        copied: format!("{codec} · {khz} kHz · {}", rate.copied),
    };
    (fact, rate_parts(RateSlot::Mic, m.kbps, words))
}

fn lost_out(mic: Option<&MicLine>) -> (Fact, Tint) {
    let Some((lost, sent)) = mic.and_then(|m| Some((m.remote_lost?.max(0) as u64, m.packets_sent)))
    else {
        return (Fact::unread(), Tint::Normal);
    };
    let pct = (sent > 0).then(|| (lost as f64 / sent as f64 * 100.0) as f32);
    let fact = Fact {
        shown: tf(
            "voice.stats.lost",
            &[("lost", &count_text(lost)), ("sent", &count_text(sent))],
        ),
        copied: format!("{lost} of {sent} packets"),
    };
    (fact, loss_tint(pct))
}

/// A section built in the panel's words and the Copy text's English at once.
struct Builder<'v> {
    rows: Vec<Row>,
    copy: &'v mut Vec<(&'static str, String)>,
}

impl Builder<'_> {
    fn row(&mut self, label: &str, copy_key: &'static str, fact: Fact, tint: Tint) {
        self.rate_row(label, copy_key, fact, tint, None);
    }

    fn rate_row(
        &mut self,
        label: &str,
        copy_key: &'static str,
        fact: Fact,
        tint: Tint,
        rate: Option<RateParts>,
    ) {
        self.rows.push(Row {
            label: t(label).into(),
            value: fact.shown.into(),
            tint,
            rate,
        });
        self.copy.push((copy_key, fact.copied));
    }

    fn done(self, heading: &str) -> Section {
        Section {
            heading: t(heading).into(),
            rows: self.rows,
        }
    }
}

fn video_section(
    v: &VideoLine,
    slot: RateSlot,
    keys: (&'static str, &'static str, &'static str),
    copy: &mut Vec<(&'static str, String)>,
) -> Vec<Row> {
    let fps = (v.fps.max(0.0).round() as u64).to_string();
    let (w, h) = (v.width.to_string(), v.height.to_string());
    let codec = codec_name(&v.mime);
    let rate = Fact::rate(v.kbps);
    let mut b = Builder {
        rows: Vec::new(),
        copy,
    };
    b.row(
        "voice.stats.row.sending",
        keys.0,
        Fact {
            shown: tf(
                "voice.stats.video.size",
                &[("w", &w), ("h", &h), ("fps", &fps)],
            ),
            copied: format!("{w} × {h} · {fps} fps"),
        },
        Tint::Normal,
    );
    let words = |rate: &str| {
        tf(
            "voice.stats.video.codec",
            &[("codec", &codec), ("rate", rate)],
        )
    };
    b.rate_row(
        "voice.stats.row.codec",
        keys.1,
        Fact {
            shown: words(&rate.shown),
            copied: format!("{codec} · {}", rate.copied),
        },
        Tint::Normal,
        rate_parts(slot, v.kbps, words),
    );
    let held_key = match v.limit {
        Limitation::None => "voice.stats.held.none",
        Limitation::Bandwidth => "voice.stats.held.bandwidth",
        Limitation::Cpu => "voice.stats.held.cpu",
        Limitation::Other => "voice.stats.held.other",
    };
    b.row(
        "voice.stats.row.heldBack",
        keys.2,
        Fact {
            shown: t(held_key).to_owned(),
            copied: copy::held(v.limit).to_owned(),
        },
        held_tint(v.limit),
    );
    b.rows
}

/// The panel's content for `input`.
pub fn view_of(input: &StatsInput) -> StatsView {
    let snap = input.snap;
    let call = input.call;
    let pill = pill_of(input.label, snap.is_some_and(|s| s.reconnecting));
    let (ping, loss) = (call.ping_ms, call.loss_pct);
    let jitter = snap.and_then(|s| s.jitter_ms);
    let path = snap.and_then(|s| s.path.as_ref());
    let mic = snap.and_then(|s| s.mic.as_ref());
    let reconnects = snap.map(|s| s.reconnects);
    let decrypt_failed = snap.map_or(0, |s| s.decrypt_failed);
    let ms = |v: Option<u32>| v.map_or_else(|| copy::UNREAD.to_owned(), |v| format!("{v} ms"));

    let mut lines = vec![
        (copy::QUALITY, copy::pill(pill).to_owned()),
        (copy::PING, ms(ping)),
        (copy::JITTER, ms(jitter)),
        (
            copy::LOSS,
            loss.map_or_else(|| copy::UNREAD.to_owned(), |p| format!("{p:.1} %")),
        ),
    ];
    let mut sections = Vec::new();

    let mut audio = Builder {
        rows: Vec::new(),
        copy: &mut lines,
    };
    let (sending, sending_rate) = mic_send(mic);
    audio.rate_row(
        "voice.stats.row.sending",
        copy::AUDIO_SENDING,
        sending,
        audio_rate_tint(mic.and_then(|m| m.kbps), input.speaking),
        sending_rate,
    );
    let (receiving, receiving_rate) = snap.map_or_else(
        || (Fact::unread(), None),
        |s| {
            let rate = Fact::rate(s.receiving_kbps);
            let n = s.people.to_string();
            let words = |rate: &str| {
                if s.people == 1 {
                    tf("voice.stats.people.one", &[("rate", rate)])
                } else {
                    tf("voice.stats.people.other", &[("n", &n), ("rate", rate)])
                }
            };
            let fact = Fact {
                shown: words(&rate.shown),
                copied: format!("{} · {}", copy::people(s.people), rate.copied),
            };
            (
                fact,
                rate_parts(RateSlot::Receiving, s.receiving_kbps, words),
            )
        },
    );
    audio.rate_row(
        "voice.stats.row.receiving",
        copy::AUDIO_RECEIVING,
        receiving,
        Tint::Normal,
        receiving_rate,
    );
    let (lost, lost_tint) = lost_out(mic);
    audio.row("voice.stats.row.lostOut", copy::LOST_OUT, lost, lost_tint);
    let noise_key = match input.noise {
        NoisePreference::Automatic => "settings.voice.automatic",
        NoisePreference::Lightweight => "settings.voice.lightweight",
        NoisePreference::Off => "settings.voice.off",
    };
    audio.row(
        "voice.stats.row.noise",
        copy::NOISE,
        Fact {
            shown: t(noise_key).to_owned(),
            copied: copy::noise(input.noise).to_owned(),
        },
        Tint::Normal,
    );
    sections.push(audio.done("voice.stats.section.audio"));

    let videos = snap.map_or(&[][..], |s| &s.videos[..]);
    for (kind, slot, heading, keys) in [
        (
            ShareKind::Screen,
            RateSlot::Screen,
            "voice.stats.section.share",
            (copy::SCREEN_SENDING, copy::SCREEN_CODEC, copy::SCREEN_HELD),
        ),
        (
            ShareKind::Camera,
            RateSlot::Camera,
            "voice.stats.section.camera",
            (copy::CAMERA_SENDING, copy::CAMERA_CODEC, copy::CAMERA_HELD),
        ),
    ] {
        if let Some(v) = videos.iter().find(|v| v.source == kind) {
            let rows = video_section(v, slot, keys, &mut lines);
            sections.push(Section {
                heading: t(heading).into(),
                rows,
            });
        }
    }

    let mut route = Builder {
        rows: Vec::new(),
        copy: &mut lines,
    };
    let server = input.host.clone().map_or_else(Fact::unread, |h| Fact {
        shown: h.clone(),
        copied: h,
    });
    route.row("voice.stats.row.server", copy::SERVER, server, Tint::Normal);
    route.row(
        "voice.stats.row.path",
        copy::PATH,
        path_fact(path),
        path_tint(path),
    );
    let (encryption, encryption_tint) = if call.paused() {
        (
            Fact {
                shown: t("voice.stats.paused").to_owned(),
                copied: "Paused".to_owned(),
            },
            Tint::Warn,
        )
    } else {
        (
            Fact {
                shown: t("voice.stats.e2ee").to_owned(),
                copied: "End to end".to_owned(),
            },
            Tint::Ok,
        )
    };
    route.row(
        "voice.stats.row.encryption",
        copy::ENCRYPTION,
        encryption,
        encryption_tint,
    );
    if decrypt_failed > 0 {
        route.row(
            "voice.stats.row.decryptFailed",
            copy::DECRYPT_FAILED,
            Fact {
                shown: count_text(decrypt_failed),
                copied: decrypt_failed.to_string(),
            },
            Tint::Warn,
        );
    }
    let (since, since_tint) = match input.since {
        Some(d) => {
            // Before the first read the reconnects are unread: never a made-up "0 reconnects".
            let (shown_reconnects, copied_reconnects) = match reconnects {
                None => (UNREAD.to_owned(), copy::UNREAD.to_owned()),
                Some(1) => (
                    t("voice.stats.reconnects.one").to_owned(),
                    copy::reconnects(1),
                ),
                Some(n) => (
                    tf("voice.stats.reconnects.other", &[("n", &n.to_string())]),
                    copy::reconnects(n),
                ),
            };
            let shown = tf(
                "voice.stats.since",
                &[
                    ("time", &duration_text(d)),
                    ("reconnects", &shown_reconnects),
                ],
            );
            let copied = format!("{} · {}", copy::duration(d), copied_reconnects);
            (
                Fact { shown, copied },
                reconnects_tint(reconnects.unwrap_or(0)),
            )
        }
        None => (Fact::unread(), Tint::Normal),
    };
    route.row("voice.stats.row.since", copy::SINCE, since, since_tint);
    sections.push(route.done("voice.stats.section.route"));

    let pings = snap.map_or_else(Vec::new, |s| s.pings.clone());
    // The slots filled from the dock's pings are drawn only: the real pings are the dock's 2 s ones, then the 1 s reads.
    let seeded = snap.map_or(0, |s| s.seeded.min(pings.len()));
    let earlier = snap.map_or_else(Vec::new, |s| s.earlier.clone());
    let read = pings[seeded..].to_vec();
    let real_pings = earlier.iter().chain(&read).copied().collect();
    StatsView {
        pill,
        ping,
        jitter,
        loss,
        hint: hint_of(pill, ping, loss, jitter, path),
        sections,
        copy: CopyFacts {
            lines,
            pings: read,
            earlier,
        },
        real_pings,
        pings,
    }
}

/// The Copy text: the version and the time in UTC, the facts in the panel's order, then the ping samples, oldest first.
pub fn copy_text(view: &StatsView, version: &str, utc: &str) -> String {
    let mut out = format!("{}: {version}\n{}: {utc}\n", copy::VERSION, copy::TIME);
    for (key, value) in &view.copy.lines {
        out.push_str(&format!("{key}: {value}\n"));
    }
    let list = |p: &[u32]| p.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let (earlier, pings) = (&view.copy.earlier, &view.copy.pings);
    if earlier.is_empty() {
        let pings = if pings.is_empty() {
            copy::UNREAD.to_owned()
        } else {
            list(pings)
        };
        out.push_str(&format!("{}: {pings}", copy::PINGS));
    } else {
        // The dock's 2 s pings on their own marked line under the key, oldest first; the 1 s reads follow on the next.
        out.push_str(&format!(
            "{}:\n{} {}",
            copy::PINGS,
            copy::PINGS_EARLIER,
            list(earlier)
        ));
        if !pings.is_empty() {
            out.push_str(&format!("\n{}", list(pings)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::calls::CallPhase;
    use dilla_client::state::voice::OwnCall;
    use dilla_client::state::{ChannelId, CommunityId, DeviceId, UserId};
    use dilla_media::room::{IceCandidateType, IceServerTransportProtocol, LinkProtocol};

    use crate::screens::voice::conn::{ConnSnapshot, MicLine, VideoLine};

    fn relayed(relay: IceServerTransportProtocol) -> LinkPath {
        LinkPath {
            candidate: IceCandidateType::Relay,
            protocol: LinkProtocol::Udp,
            relay: Some(relay),
        }
    }

    fn direct() -> LinkPath {
        LinkPath {
            candidate: IceCandidateType::Host,
            protocol: LinkProtocol::Udp,
            relay: None,
        }
    }

    fn video(source: ShareKind, limit: Limitation) -> VideoLine {
        VideoLine {
            source,
            width: 1920,
            height: 1080,
            fps: 30.0,
            limit,
            mime: "video/VP8".into(),
            kbps: Some(2_400),
        }
    }

    /// The plan's "weak" fixture.
    fn weak_call() -> OwnCall {
        OwnCall {
            phase: CallPhase::In,
            ping_ms: Some(248),
            loss_pct: Some(3.1),
            ..OwnCall::default()
        }
    }

    fn weak_snap() -> ConnSnapshot {
        ConnSnapshot {
            jitter_ms: Some(41),
            pings: vec![44, 120, 248, 302],
            seeded: 0,
            earlier: Vec::new(),
            mic: Some(MicLine {
                mime: "audio/opus".into(),
                clock_hz: 48_000,
                kbps: Some(18),
                packets_sent: 14_210,
                remote_lost: Some(441),
            }),
            receiving_kbps: Some(51),
            people: 2,
            videos: Vec::new(),
            path: Some(relayed(IceServerTransportProtocol::Tcp)),
            reconnects: 3,
            reconnecting: false,
            decrypt_failed: 0,
        }
    }

    fn input<'a>(call: &'a OwnCall, snap: Option<&'a ConnSnapshot>) -> StatsInput<'a> {
        StatsInput {
            call,
            label: PanelLabel::Weak,
            snap,
            host: Some("voice.midgard.example".into()),
            noise: NoisePreference::Lightweight,
            speaking: false,
            since: Some(Duration::from_secs(41 * 60 + 5)),
        }
    }

    fn row<'a>(view: &'a StatsView, heading: &str, label: &str) -> &'a Row {
        let section = view
            .sections
            .iter()
            .find(|s| s.heading.as_ref() == heading)
            .unwrap_or_else(|| panic!("no section {heading}"));
        section
            .rows
            .iter()
            .find(|r| r.label.as_ref() == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    }

    #[test]
    fn ping_tint_149_150_300_301() {
        let t: Vec<Tint> = [149, 150, 300, 301].map(|ms| ping_tint(Some(ms))).into();
        assert_eq!(t, [Tint::Normal, Tint::Warn, Tint::Warn, Tint::Danger]);
        assert_eq!(ping_tint(None), Tint::Normal);
    }

    #[test]
    fn loss_tint_1_9_2_0_5_0_5_1() {
        let t: Vec<Tint> = [1.9, 2.0, 5.0, 5.1].map(|p| loss_tint(Some(p))).into();
        assert_eq!(t, [Tint::Normal, Tint::Warn, Tint::Warn, Tint::Danger]);
        assert_eq!(loss_tint(None), Tint::Normal);
    }

    #[test]
    fn jitter_tint_29_30_60_61() {
        let t: Vec<Tint> = [29, 30, 60, 61].map(|ms| jitter_tint(Some(ms))).into();
        assert_eq!(t, [Tint::Normal, Tint::Warn, Tint::Warn, Tint::Danger]);
    }

    #[test]
    fn path_tint_direct_normal_relayed_warn() {
        assert_eq!(path_tint(Some(&direct())), Tint::Normal);
        assert_eq!(
            path_tint(Some(&relayed(IceServerTransportProtocol::Udp))),
            Tint::Warn
        );
        assert_eq!(path_tint(None), Tint::Normal);
    }

    #[test]
    fn audio_rate_tint_only_while_speaking() {
        assert_eq!(audio_rate_tint(Some(23), true), Tint::Warn);
        assert_eq!(audio_rate_tint(Some(24), true), Tint::Normal);
        assert_eq!(audio_rate_tint(Some(0), false), Tint::Normal);
        assert_eq!(audio_rate_tint(None, true), Tint::Normal);
    }

    #[test]
    fn held_tint_warns_for_anything_but_none() {
        assert_eq!(held_tint(Limitation::None), Tint::Normal);
        for l in [Limitation::Bandwidth, Limitation::Cpu, Limitation::Other] {
            assert_eq!(held_tint(l), Tint::Warn);
        }
    }

    #[test]
    fn reconnects_tint_0_1() {
        assert_eq!(
            (reconnects_tint(0), reconnects_tint(1)),
            (Tint::Normal, Tint::Warn)
        );
    }

    #[test]
    fn pill_follows_label_for_and_reconnecting_says_connecting() {
        let pills: Vec<Pill> = [
            PanelLabel::Connected,
            PanelLabel::Weak,
            PanelLabel::Bad,
            PanelLabel::Connecting,
            PanelLabel::Paused,
        ]
        .map(|l| pill_of(l, false))
        .into();
        assert_eq!(
            pills,
            [
                Pill::Good,
                Pill::Weak,
                Pill::Bad,
                Pill::Connecting,
                Pill::Paused
            ]
        );
        assert_eq!(pill_of(PanelLabel::Connected, true), Pill::Connecting);
        assert_eq!(pill_of(PanelLabel::Paused, true), Pill::Paused);
    }

    #[test]
    fn hint_picks_the_first_that_applies() {
        let relay = relayed(IceServerTransportProtocol::Udp);
        assert_eq!(
            hint_of(Pill::Weak, Some(200), Some(3.0), None, Some(&relay)),
            Some(Hint::Loss)
        );
        assert_eq!(
            hint_of(Pill::Weak, Some(200), None, Some(40), None),
            Some(Hint::Ping)
        );
        assert_eq!(
            hint_of(Pill::Good, None, None, Some(40), Some(&relay)),
            Some(Hint::Jitter)
        );
        assert_eq!(
            hint_of(Pill::Good, None, None, None, Some(&relay)),
            Some(Hint::Relay)
        );
        assert_eq!(
            hint_of(Pill::Good, Some(3), Some(0.0), Some(2), Some(&direct())),
            None
        );
    }

    #[test]
    fn hint_is_none_while_connecting_or_paused() {
        for pill in [Pill::Connecting, Pill::Paused] {
            assert_eq!(hint_of(pill, Some(400), Some(9.0), Some(90), None), None);
        }
    }

    #[test]
    fn hint_shows_while_the_pill_is_good() {
        assert_eq!(
            hint_of(Pill::Good, Some(3), Some(3.0), None, None),
            Some(Hint::Loss)
        );
    }

    #[test]
    fn unread_values_draw_a_dash() {
        let call = OwnCall {
            phase: CallPhase::In,
            ..OwnCall::default()
        };
        let mut i = input(&call, None);
        i.host = None;
        i.since = None;
        let view = view_of(&i);
        assert_eq!((view.ping, view.jitter, view.loss), (None, None, None));
        assert!(view.pings.is_empty());
        let audio = t("voice.stats.section.audio");
        for label in [
            "voice.stats.row.sending",
            "voice.stats.row.receiving",
            "voice.stats.row.lostOut",
        ] {
            assert_eq!(
                row(&view, audio, t(label)).value.as_ref(),
                UNREAD,
                "{label}"
            );
        }
        let route = t("voice.stats.section.route");
        for label in [
            "voice.stats.row.server",
            "voice.stats.row.path",
            "voice.stats.row.since",
        ] {
            assert_eq!(
                row(&view, route, t(label)).value.as_ref(),
                UNREAD,
                "{label}"
            );
        }
    }

    #[test]
    fn rate_text_999_1000_2400() {
        assert_eq!(rate_text(999), "999 kb/s");
        assert_eq!(rate_text(1_000), "1.0 Mb/s");
        assert_eq!(rate_text(2_400), "2.4 Mb/s");
    }

    #[test]
    fn count_text_groups_thousands() {
        assert_eq!(count_text(0), "0");
        assert_eq!(count_text(999), "999");
        assert_eq!(count_text(14_210), "14\u{a0}210");
        assert_eq!(count_text(1_234_567), "1\u{a0}234\u{a0}567");
    }

    #[test]
    fn duration_text_0_59s_41min_60min_61min() {
        let d = |s: u64| duration_text(Duration::from_secs(s));
        assert_eq!(d(0), "0 min");
        assert_eq!(d(59), "0 min");
        assert_eq!(d(41 * 60), "41 min");
        assert_eq!(d(60 * 60), "1 h 0 min");
        assert_eq!(d(61 * 60), "1 h 1 min");
    }

    #[test]
    fn host_of_strips_scheme_port_path_query() {
        assert_eq!(
            host_of("wss://voice.midgard.example:7880/rtc?x=1").as_deref(),
            Some("voice.midgard.example")
        );
        assert_eq!(host_of("not a url"), None);
    }

    #[test]
    fn codec_name_opus_vp8() {
        assert_eq!(codec_name("audio/opus"), "Opus");
        assert_eq!(codec_name("video/VP8"), "VP8");
        assert_eq!(codec_name("video/vp8"), "VP8");
    }

    #[test]
    fn graph_top_is_40_until_the_max_passes_36_4() {
        assert_eq!(graph_top(&[10]), 40.0);
        assert!((graph_top(&[40]) - 44.0).abs() < 1e-4);
        assert_eq!(graph_top(&[]), 40.0);
    }

    #[test]
    fn graph_points_0_1_59_60_61() {
        let step = GRAPH_W / 59.0;
        assert!(graph_points(&[]).is_empty());
        let one = graph_points(&[10]);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0, GRAPH_W);
        let p59 = graph_points(&[10; 59]);
        assert!((p59[0].0 - (GRAPH_W - 58.0 * step)).abs() < 1e-3);
        assert_eq!(p59[58].0, GRAPH_W);
        let p60 = graph_points(&[10; 60]);
        assert!(p60[0].0.abs() < 1e-3);
        let mut s61 = vec![99];
        s61.extend([10; 60]);
        let p61 = graph_points(&s61);
        assert_eq!(p61.len(), 60);
        assert!(p61[0].0.abs() < 1e-3);
        assert_eq!(
            graph_top(&s61[1..]),
            40.0,
            "the dropped sample no longer scales the graph"
        );
        assert!(
            p61.iter()
                .all(|(_, y)| (*y - (GRAPH_H - 10.0 / 40.0 * GRAPH_H)).abs() < 1e-3)
        );
    }

    #[test]
    fn graph_points_y_maps_0_to_the_baseline_and_top_to_0() {
        let p = graph_points(&[0, 50]);
        let top = graph_top(&[0, 50]);
        assert_eq!(p[0].1, GRAPH_H);
        assert!((p[1].1 - (GRAPH_H - 50.0 / top * GRAPH_H)).abs() < 1e-3);
        let full = graph_points(&[0, 40]);
        assert!(
            full[1].1 > 0.0,
            "the max sits under the top (the scale adds 10 %)"
        );
    }

    #[test]
    fn graph_range_rounds_the_average() {
        assert_eq!(graph_range(&[2, 3, 5]), Some((2, 3, 5)));
        assert_eq!(graph_range(&[2, 3]), Some((2, 3, 3)));
        assert_eq!(graph_range(&[]), None);
    }

    #[test]
    fn share_section_only_while_sending_video() {
        let call = weak_call();
        let headings = |videos: Vec<VideoLine>| {
            let snap = ConnSnapshot {
                videos,
                ..weak_snap()
            };
            view_of(&input(&call, Some(&snap)))
                .sections
                .iter()
                .map(|s| s.heading.to_string())
                .collect::<Vec<_>>()
        };
        let (audio, share, camera, route) = (
            t("voice.stats.section.audio"),
            t("voice.stats.section.share"),
            t("voice.stats.section.camera"),
            t("voice.stats.section.route"),
        );
        assert_eq!(headings(vec![]), [audio, route]);
        assert_eq!(
            headings(vec![video(ShareKind::Screen, Limitation::None)]),
            [audio, share, route]
        );
        assert_eq!(
            headings(vec![video(ShareKind::Camera, Limitation::None)]),
            [audio, camera, route]
        );
        assert_eq!(
            headings(vec![
                video(ShareKind::Camera, Limitation::None),
                video(ShareKind::Screen, Limitation::Bandwidth)
            ]),
            [audio, share, camera, route]
        );
        let snap = ConnSnapshot {
            videos: vec![video(ShareKind::Screen, Limitation::Cpu)],
            ..weak_snap()
        };
        let view = view_of(&input(&call, Some(&snap)));
        assert_eq!(
            row(&view, share, t("voice.stats.row.sending"))
                .value
                .as_ref(),
            "1920 × 1080 · 30 fps"
        );
        assert_eq!(
            row(&view, share, t("voice.stats.row.codec")).value.as_ref(),
            "VP8 · 2.4 Mb/s"
        );
        let held = row(&view, share, t("voice.stats.row.heldBack"));
        assert_eq!(
            (held.value.as_ref(), held.tint),
            (t("voice.stats.held.cpu"), Tint::Warn)
        );
    }

    #[test]
    fn decrypt_row_only_above_zero() {
        let call = weak_call();
        let route = t("voice.stats.section.route");
        let label = t("voice.stats.row.decryptFailed");
        let view = view_of(&input(&call, Some(&weak_snap())));
        let section = view
            .sections
            .iter()
            .find(|s| s.heading.as_ref() == route)
            .unwrap();
        assert!(section.rows.iter().all(|r| r.label.as_ref() != label));
        let snap = ConnSnapshot {
            decrypt_failed: 7,
            ..weak_snap()
        };
        let view = view_of(&input(&call, Some(&snap)));
        let r = row(&view, route, label);
        assert_eq!((r.value.as_ref(), r.tint), ("7", Tint::Warn));
    }

    #[test]
    fn encryption_says_paused_in_warn_while_paused() {
        let route = t("voice.stats.section.route");
        let label = t("voice.stats.row.encryption");
        let call = weak_call();
        let view = view_of(&input(&call, Some(&weak_snap())));
        let r = row(&view, route, label);
        assert_eq!(
            (r.value.as_ref(), r.tint),
            (t("voice.stats.e2ee"), Tint::Ok)
        );
        let paused = OwnCall {
            error: Some("E_PAUSED".into()),
            ..weak_call()
        };
        let snap = weak_snap();
        let mut i = input(&paused, Some(&snap));
        i.label = PanelLabel::Paused;
        let view = view_of(&i);
        let r = row(&view, route, label);
        assert_eq!(
            (r.value.as_ref(), r.tint),
            (t("voice.stats.paused"), Tint::Warn)
        );
    }

    #[test]
    fn lost_out_is_tinted_by_its_share_and_a_dash_before_a_remote_report() {
        let call = weak_call();
        let audio = t("voice.stats.section.audio");
        let label = t("voice.stats.row.lostOut");
        let view = view_of(&input(&call, Some(&weak_snap())));
        let r = row(&view, audio, label);
        assert_eq!(
            (r.value.as_ref(), r.tint),
            ("441 of 14\u{a0}210 packets", Tint::Warn),
            "3.1 %"
        );
        let mut snap = weak_snap();
        snap.mic.as_mut().unwrap().remote_lost = None;
        let view = view_of(&input(&call, Some(&snap)));
        let r = row(&view, audio, label);
        assert_eq!((r.value.as_ref(), r.tint), (UNREAD, Tint::Normal));
    }

    #[test]
    fn audio_sending_before_the_second_read_and_at_44_1_khz() {
        let call = weak_call();
        let audio = t("voice.stats.section.audio");
        let label = t("voice.stats.row.sending");
        let mut snap = weak_snap();
        snap.mic.as_mut().unwrap().kbps = None;
        let view = view_of(&input(&call, Some(&snap)));
        assert_eq!(row(&view, audio, label).value.as_ref(), "Opus · 48 kHz · —");
        assert!(copy_text(&view, "v", "t").contains("Audio sending: Opus · 48 kHz · -\n"));
        snap.mic.as_mut().unwrap().clock_hz = 44_100;
        let view = view_of(&input(&call, Some(&snap)));
        assert_eq!(
            row(&view, audio, label).value.as_ref(),
            "Opus · 44.1 kHz · —"
        );
    }

    #[test]
    fn receiving_counts_people_one_and_many() {
        let call = weak_call();
        let audio = t("voice.stats.section.audio");
        let label = t("voice.stats.row.receiving");
        let one = ConnSnapshot {
            people: 1,
            ..weak_snap()
        };
        assert_eq!(
            row(&view_of(&input(&call, Some(&one))), audio, label)
                .value
                .as_ref(),
            "1 person · 51 kb/s"
        );
        let view = view_of(&input(&call, Some(&weak_snap())));
        assert_eq!(
            row(&view, audio, label).value.as_ref(),
            "2 people · 51 kb/s"
        );
    }

    #[test]
    fn in_this_call_for_is_a_dash_when_unknown() {
        let call = weak_call();
        let route = t("voice.stats.section.route");
        let label = t("voice.stats.row.since");
        let view = view_of(&input(&call, Some(&weak_snap())));
        let r = row(&view, route, label);
        assert_eq!(
            (r.value.as_ref(), r.tint),
            ("41 min · 3 reconnects", Tint::Warn)
        );
        let snap = weak_snap();
        let mut i = input(&call, Some(&snap));
        i.since = None;
        assert_eq!(row(&view_of(&i), route, label).value.as_ref(), UNREAD);
    }

    #[test]
    fn before_the_first_read_the_reconnects_are_unread_not_zero() {
        let call = weak_call();
        let route = t("voice.stats.section.route");
        let label = t("voice.stats.row.since");
        let view = view_of(&input(&call, None));
        let shown = row(&view, route, label).value.to_string();
        assert!(shown.contains(UNREAD), "{shown}");
        assert!(!shown.contains("reconnect"), "{shown}");
        let text = copy_text(&view, "v", "t");
        assert!(!text.contains("0 reconnects"), "{text}");
        assert!(
            text.lines()
                .any(|l| l.starts_with("In this call for: ") && l.ends_with(" · -")),
            "{text}"
        );
    }

    #[test]
    fn copy_text_for_the_weak_fixture() {
        let call = weak_call();
        let view = view_of(&input(&call, Some(&weak_snap())));
        let want = "Dilla desktop: 0.2.0-alpha.45
Time (UTC): 2026-12-18 14:03:22
Quality: Weak
Ping: 248 ms
Jitter: 41 ms
Packet loss: 3.1 %
Audio sending: Opus · 48 kHz · 18 kb/s
Audio receiving: 2 people · 51 kb/s
Lost on the way out: 441 of 14210 packets
Noise suppression: Lightweight
Media server: voice.midgard.example
Path: Relayed · TCP
Encryption: End to end
In this call for: 41 min · 3 reconnects
Ping samples (ms, oldest first): 44 120 248 302";
        assert_eq!(
            copy_text(&view, "0.2.0-alpha.45", "2026-12-18 14:03:22"),
            want
        );
    }

    #[test]
    fn copy_text_adds_shares_and_decrypt_failures_and_dashes() {
        let call = weak_call();
        let snap = ConnSnapshot {
            videos: vec![
                video(ShareKind::Screen, Limitation::Bandwidth),
                video(ShareKind::Camera, Limitation::None),
            ],
            decrypt_failed: 12_345,
            ..weak_snap()
        };
        let text = copy_text(&view_of(&input(&call, Some(&snap))), "v", "t");
        for line in [
            "Noise suppression: Lightweight\nScreen sending: 1920 × 1080 · 30 fps\nScreen codec and bitrate: VP8 · 2.4 Mb/s\nScreen held back by: Your upload speed\nCamera sending: 1920 × 1080 · 30 fps\nCamera codec and bitrate: VP8 · 2.4 Mb/s\nCamera held back by: Nothing\nMedia server:",
            "Encryption: End to end\nFrames that could not be decrypted: 12345\nIn this call for:",
        ] {
            assert!(text.contains(line), "{line}\n--- in ---\n{text}");
        }
        let empty = copy_text(&view_of(&input(&OwnCall::default(), None)), "v", "t");
        assert!(empty.contains("\nPing: -\n"), "{empty}");
        assert!(
            empty.ends_with("Ping samples (ms, oldest first): -"),
            "{empty}"
        );
    }

    /// Spec "Copy": no user names, no user or device ids, no IP addresses, no channel or server names.
    #[test]
    fn copy_text_has_no_name_or_id_from_the_state() {
        let (user, device) = (UserId([0xab; 16]), DeviceId([0xcd; 16]));
        let call = OwnCall {
            channel: Some(ChannelId([0x11; 16])),
            community: Some(CommunityId([0x22; 16])),
            changed_user: Some(user),
            roster: vec![(user, device, 1)],
            code: Some("12345 67890 12345 67890 12345 67890".into()),
            error: None,
            ..weak_call()
        };
        let view = view_of(&input(&call, Some(&weak_snap())));
        let text = copy_text(&view, "0.2.0", "2026-12-18 14:03:22");
        for secret in [
            user.hex(),
            device.hex(),
            ChannelId([0x11; 16]).hex(),
            CommunityId([0x22; 16]).hex(),
            "12345 67890".into(),
        ] {
            assert!(!text.contains(&secret), "{secret}");
        }
        let ipv4 = text
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .any(|w| {
                let parts: Vec<&str> = w.split('.').collect();
                parts.len() == 4
                    && parts
                        .iter()
                        .all(|p| !p.is_empty() && p.parse::<u8>().is_ok())
            });
        assert!(!ipv4, "no IPv4 address");
        let ipv6 = text
            .split_whitespace()
            .any(|w| w.contains("::") || w.matches(':').count() >= 3);
        assert!(!ipv6, "no IPv6 address");
    }

    #[test]
    fn copy_uses_the_host_only() {
        let call = weak_call();
        let snap = weak_snap();
        let mut i = input(&call, Some(&snap));
        i.host = host_of("wss://voice.midgard.example:7880/rtc?access_token=secret");
        let text = copy_text(&view_of(&i), "v", "t");
        assert!(text.contains("Media server: voice.midgard.example\n"));
        for part in ["wss", "7880", "/rtc", "access_token", "secret"] {
            assert!(!text.contains(part), "{part}");
        }
        i.host = host_of("wss://203.0.113.9:7880");
        let text = copy_text(&view_of(&i), "v", "t");
        assert!(
            text.contains("Media server: -\n"),
            "an address is never copied: {text}"
        );
    }

    /// The Copy text's words are English constants, never `t()` lookups, so a pasted report reads the same in every
    /// locale (this build has one string table, so there is no other locale to switch to).
    #[test]
    fn copy_constants_are_english() {
        assert_eq!(copy::QUALITY, "Quality");
        assert_eq!(copy::LOST_OUT, "Lost on the way out");
        assert_eq!(copy::UNREAD, "-");
        assert_eq!(copy::pill(Pill::Weak), "Weak");
        assert_eq!(copy::rate(2_400), "2.4 Mb/s");
    }

    // ---- smoothing (Jonas: "the connection stat seems laggy") --------------------------------------------------------

    fn close_to(a: &[(f32, f32)], b: &[(f32, f32)]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(p, q)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3)
    }

    #[test]
    fn graph_points_at_rest_are_graph_points() {
        for s in [
            vec![],
            vec![10],
            vec![20, 23, 25],
            vec![10; 60],
            (0..61).collect(),
        ] {
            let top = graph_scale(&s);
            assert!(
                close_to(&graph_points_at(&s, 0.0, top), &graph_points(&s)),
                "{s:?}"
            );
        }
    }

    #[test]
    fn graph_points_at_a_full_shift_are_the_last_rest_with_the_new_point_right_of_the_edge() {
        let step = GRAPH_W / 59.0;
        for old in [
            vec![20u32],
            vec![20, 23, 25],
            (0..59).collect(),
            (0..60).collect::<Vec<_>>(),
        ] {
            let mut new = old.clone();
            new.push(44);
            let top = graph_scale(&old);
            let before = graph_points_at(&old, 0.0, top);
            let during = graph_points_at(&new, 1.0, top);
            assert_eq!(during.len(), before.len() + 1, "{}", old.len());
            assert!(close_to(&during[..before.len()], &before), "{}", old.len());
            let newest = during.last().unwrap();
            assert!(
                (newest.0 - (GRAPH_W + step)).abs() < 1e-3,
                "the new point waits one step right"
            );
        }
    }

    #[test]
    fn graph_points_at_halfway_are_half_a_step_right_and_the_shift_is_clamped() {
        let step = GRAPH_W / 59.0;
        let s = [20, 23, 25];
        let top = graph_scale(&s);
        let rest = graph_points_at(&s, 0.0, top);
        let half = graph_points_at(&s, 0.5, top);
        for (r, h) in rest.iter().zip(&half) {
            assert!((h.0 - (r.0 + step / 2.0)).abs() < 1e-3);
            assert_eq!(h.1, r.1);
        }
        assert!(close_to(&graph_points_at(&s, -1.0, top), &rest), "below 0");
        assert!(
            close_to(
                &graph_points_at(&s, 3.0, top),
                &graph_points_at(&s, 2.0, top)
            ),
            "above 2 (a sample that lands mid-glide adds a step)"
        );
    }

    #[test]
    fn graph_points_at_one_sample_and_none() {
        let step = GRAPH_W / 59.0;
        assert!(graph_points_at(&[], 0.5, 40.0).is_empty());
        let one = graph_points_at(&[10], 0.25, 40.0);
        assert_eq!(one.len(), 1);
        assert!((one[0].0 - (GRAPH_W + step / 4.0)).abs() < 1e-3);
        assert!(
            (one[0].1 - (GRAPH_H - 10.0 / 40.0 * GRAPH_H)).abs() < 1e-3,
            "the scale given"
        );
    }

    #[test]
    fn eased_runs_0_to_1_in_and_out() {
        let run = NUMBER_RUN;
        assert_eq!(eased(Duration::ZERO, run), 0.0);
        assert!(
            (eased(run / 2, run) - 0.5).abs() < 1e-3,
            "ease-in-out is halfway at half time"
        );
        assert!(eased(run / 10, run) < 0.1, "it starts slowly");
        assert_eq!(eased(run, run), 1.0);
        assert_eq!(eased(run * 3, run), 1.0);
        assert_eq!(NUMBER_RUN, Duration::from_millis(800));
        assert_eq!(
            GLIDE_RUN, CONN_EVERY,
            "the graph glides over the sample interval"
        );
    }

    #[test]
    fn eased_values_appear_at_once_first_and_to_or_from_unread() {
        let t0 = Instant::now();
        let mut e = Eased::default();
        e.set(Some(23.0), t0);
        assert_eq!(e.value(t0), Some(23.0), "the first reading appears at once");
        assert!(!e.moving(t0));
        e.set(None, t0);
        assert_eq!(e.value(t0), None, "unread at once");
        e.set(Some(80.0), t0);
        assert_eq!(
            e.value(t0),
            Some(80.0),
            "back from unread at once, no tween from 0"
        );
    }

    #[test]
    fn eased_values_tween_between_readings_and_retarget_from_what_is_shown() {
        let t0 = Instant::now();
        let mut e = Eased::default();
        e.set(Some(20.0), t0);
        e.set(Some(120.0), t0);
        assert_eq!(e.value(t0), Some(20.0), "starts from the old reading");
        assert!(e.moving(t0));
        let mid = e.value(t0 + NUMBER_RUN / 4).unwrap();
        assert!(mid > 20.0 && mid < 120.0, "{mid}");
        // A reading mid-ease starts from what is on screen, not from either end.
        let t1 = t0 + NUMBER_RUN / 4;
        e.set(Some(60.0), t1);
        assert_eq!(e.value(t1), Some(mid));
        assert_eq!(
            e.value(t1 + NUMBER_RUN),
            Some(60.0),
            "settles on the reading"
        );
        assert!(!e.moving(t1 + NUMBER_RUN));
        // The same reading again does not restart it.
        e.set(Some(60.0), t1 + NUMBER_RUN * 2);
        assert!(!e.moving(t1 + NUMBER_RUN * 2));
    }

    #[test]
    fn one_step_is_one_sample_appended_or_shifted_through_a_full_ring() {
        assert!(!one_step(&[], &[5]), "from nothing: a new list, no glide");
        assert!(one_step(&[1, 2], &[1, 2, 3]));
        let full: Vec<u32> = (0..60).collect();
        let next: Vec<u32> = (1..61).collect();
        assert!(one_step(&full, &next));
        assert!(!one_step(&[1, 2], &[1, 2]), "unchanged");
        assert!(!one_step(&[1, 2], &[1, 2, 3, 4]), "two at once");
        assert!(!one_step(&[1, 2, 3], &[7]), "a new list (a rejoin)");
        assert!(!one_step(&[1, 2], &[2, 3]), "shifted below a full ring");
    }

    #[test]
    fn the_glide_starts_on_a_new_sample_only() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        g.see(&[20, 23], t0);
        assert_eq!(g.shift(t0), 0.0, "the first list seen rests");
        assert!(!g.moving(t0));
        let t1 = t0 + Duration::from_secs(1);
        g.see(&[20, 23, 25], t1);
        assert_eq!(g.shift(t1), 1.0, "a new sample starts a step right");
        assert!(g.moving(t1));
        assert!((g.shift(t1 + GLIDE_RUN / 4) - 0.75).abs() < 1e-4, "linear");
        assert!((g.shift(t1 + GLIDE_RUN / 2) - 0.5).abs() < 1e-4, "linear");
        assert!(g.moving(t1 + GLIDE_RUN / 2));
        assert_eq!(g.shift(t1 + GLIDE_RUN), 0.0);
        assert!(!g.moving(t1 + GLIDE_RUN), "a late sample: it rests");
        // A held read (a failed one) is the same list: no glide.
        let t2 = t1 + GLIDE_RUN * 2;
        g.see(&[20, 23, 25], t2);
        assert_eq!(g.shift(t2), 0.0);
        // A list that is not one step on (a rejoin) rests at once.
        g.see(&[90], t2);
        assert_eq!(g.shift(t2), 0.0);
        assert!(!g.moving(t2));
    }

    #[test]
    fn smooth_rates_ease_and_rows_redraw_from_their_parts() {
        let t0 = Instant::now();
        let call = weak_call();
        let mut snap = weak_snap();
        let mut sm = Smooth::default();
        let view = view_of(&input(&call, Some(&snap)));
        sm.see(&view, Some(&snap), t0);
        assert_eq!(
            sm.rate(RateSlot::Mic, t0),
            None,
            "the first read shows as it is"
        );
        assert!(!sm.moving(t0));
        snap.mic.as_mut().unwrap().kbps = Some(118);
        snap.receiving_kbps = Some(151);
        let t1 = t0 + Duration::from_secs(1);
        let view = view_of(&input(&call, Some(&snap)));
        sm.see(&view, Some(&snap), t1);
        assert!(sm.moving(t1));
        let mid = t1 + NUMBER_RUN / 2;
        let mic = sm.rate(RateSlot::Mic, mid).expect("on its way");
        assert!(mic > 18 && mic < 118, "{mic}");
        let rec = sm.rate(RateSlot::Receiving, mid).unwrap();
        assert!(rec > 51 && rec < 151, "{rec}");
        assert_eq!(sm.rate(RateSlot::Screen, mid), None, "no screen share");
        assert_eq!(sm.rate(RateSlot::Mic, t1 + NUMBER_RUN), None, "settled");
        // A row with a rate draws from its parts: with the read rate, exactly its value.
        let audio = t("voice.stats.section.audio");
        for label in ["voice.stats.row.sending", "voice.stats.row.receiving"] {
            let r = row(&view, audio, t(label));
            let parts = r.rate.as_ref().expect("a rate row");
            let read = if parts.slot == RateSlot::Mic {
                118
            } else {
                151
            };
            assert_eq!(parts.with(read), r.value.as_ref(), "{label}");
        }
        let shared = ConnSnapshot {
            videos: vec![video(ShareKind::Screen, Limitation::None)],
            ..snap.clone()
        };
        let view = view_of(&input(&call, Some(&shared)));
        let codec = row(
            &view,
            t("voice.stats.section.share"),
            t("voice.stats.row.codec"),
        );
        let parts = codec.rate.as_ref().unwrap();
        assert_eq!(parts.slot, RateSlot::Screen);
        assert_eq!(parts.with(2_400), codec.value.as_ref());
        assert_eq!(parts.with(800), "VP8 · 800 kb/s");
        // An unread rate has no parts: it shows "—" and never eases.
        snap.mic.as_mut().unwrap().kbps = None;
        let view = view_of(&input(&call, Some(&snap)));
        assert!(
            row(&view, audio, t("voice.stats.row.sending"))
                .rate
                .is_none()
        );
    }

    #[test]
    fn smooth_points_glide_and_rest_on_graph_points() {
        let t0 = Instant::now();
        let call = weak_call();
        let mut snap = weak_snap();
        let mut sm = Smooth::default();
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t0);
        assert!(close_to(
            &sm.points(&snap.pings, t0),
            &graph_points(&snap.pings)
        ));
        snap.pings.push(100);
        let t1 = t0 + Duration::from_secs(1);
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t1);
        let a = sm.points(&snap.pings, t1 + GLIDE_RUN / 8);
        let b = sm.points(&snap.pings, t1 + GLIDE_RUN / 2);
        let rest = graph_points(&snap.pings);
        let n = rest.len();
        assert!(
            a[n - 2].0 > b[n - 2].0 && b[n - 2].0 > rest[n - 2].0,
            "moving left"
        );
        assert!(
            close_to(&sm.points(&snap.pings, t1 + GLIDE_RUN), &rest),
            "rests on today's geometry"
        );
    }

    // ---- fix round 1 --------------------------------------------------------------------------------------------------

    /// A spike never draws above the box: the scale grows at once and eases only when it shrinks.
    #[test]
    fn a_spike_is_never_cut_at_the_top() {
        let t0 = Instant::now();
        let call = weak_call();
        let mut snap = ConnSnapshot {
            pings: vec![20; 10],
            ..weak_snap()
        };
        let mut sm = Smooth::default();
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t0);
        snap.pings.push(400);
        let t1 = t0 + Duration::from_secs(1);
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t1);
        assert_eq!(
            sm.top.value(t1),
            Some(graph_scale(&snap.pings)),
            "the scale grew at once, not eased up"
        );
        assert!(!sm.top.moving(t1));
        for k in 0..=12 {
            let at = t1 + GLIDE_RUN * k / 10;
            for (x, y) in sm.points(&snap.pings, at) {
                assert!(x < 0.0 || y >= 0.0, "({x}, {y}) at {k}/10");
            }
        }
        // The spike leaves (a rejoin's fresh list rests at once): the scale eases back down, never under the samples.
        snap.pings = vec![20; 10];
        let t2 = t1 + Duration::from_secs(1);
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t2);
        assert!(sm.moving(t2), "a shrinking scale eases");
        for k in 0..=12 {
            for (_, y) in sm.points(&snap.pings, t2 + GLIDE_RUN * k / 10) {
                assert!(y >= 0.0);
            }
        }
    }

    /// A sample that lands mid-glide continues the glide one step further right: nothing jumps.
    #[test]
    fn a_sample_mid_glide_does_not_jump_the_line() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        g.see(&[20, 23], t0);
        let t1 = t0 + Duration::from_secs(1);
        g.see(&[20, 23, 25], t1);
        let t2 = t1 + GLIDE_RUN / 3;
        let before = g.shift(t2);
        assert!(before > 0.0 && before < 1.0);
        g.see(&[20, 23, 25, 30], t2);
        assert!(
            (g.shift(t2) - (before + 1.0)).abs() < 1e-5,
            "one more step to go"
        );
        assert!(g.moving(t2));
        assert_eq!(g.shift(t2 + GLIDE_RUN), 0.0);
        // Drawn: the sample that was newest stays where it was.
        let top = 40.0;
        let a = graph_points_at(&[20, 23, 25], before, top);
        let b = graph_points_at(&[20, 23, 25, 30], g.shift(t2), top);
        assert!((a[2].0 - b[2].0).abs() < 1e-3, "{} vs {}", a[2].0, b[2].0);
    }

    /// With the ring full the oldest sample is gone from the read: the glide keeps it, so the left edge has no gap.
    #[test]
    fn a_full_ring_glides_without_a_gap_at_the_left() {
        let t0 = Instant::now();
        let call = weak_call();
        let full: Vec<u32> = (0..60).map(|i| 20 + i % 7).collect();
        let mut snap = ConnSnapshot {
            pings: full.clone(),
            ..weak_snap()
        };
        let mut sm = Smooth::default();
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t0);
        snap.pings = full[1..].iter().copied().chain([30]).collect();
        let t1 = t0 + Duration::from_secs(1);
        sm.see(&view_of(&input(&call, Some(&snap))), Some(&snap), t1);
        for k in 0..10 {
            let p = sm.points(&snap.pings, t1 + GLIDE_RUN * k / 10);
            assert!(
                p[0].0 <= 1e-3,
                "the line starts at the left edge: {} at {k}/10",
                p[0].0
            );
        }
        let rest = sm.points(&snap.pings, t1 + GLIDE_RUN);
        assert!(close_to(&rest, &graph_points(&snap.pings)));
    }

    #[test]
    fn a_nan_reading_is_unread() {
        let t0 = Instant::now();
        let mut e = Eased::default();
        e.set(Some(10.0), t0);
        e.set(Some(f32::NAN), t0);
        assert_eq!(e.value(t0), None);
        assert!(!e.moving(t0));
    }

    /// Samples on time keep the line scrolling at one speed: it never rests between them.
    #[test]
    fn samples_on_time_scroll_at_one_speed() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        let mut pings = vec![20u32];
        g.see(&pings, t0);
        let step_speed = |g: &Glide, at: Instant| g.shift(at) - g.shift(at + GLIDE_RUN / 10);
        for k in 1..=5u32 {
            let at = t0 + GLIDE_RUN * k;
            pings.push(20 + k);
            g.see(&pings, at);
            assert!((g.shift(at) - 1.0).abs() < 1e-4, "arrival {k}");
            assert!(
                (step_speed(&g, at) - 0.1).abs() < 1e-4,
                "a tenth of a step each tenth"
            );
            assert!(
                g.moving(at + GLIDE_RUN * 99 / 100),
                "still moving just before the next"
            );
        }
    }

    // ---- the graph's history (Jonas: "open/close resets the graph?") ---------------------------------------------

    /// 20 and 40 two seconds apart filled three slots (20, 30, 40) as the statistics opened; then one 1 s read of 50.
    fn seeded_snap() -> ConnSnapshot {
        ConnSnapshot {
            pings: vec![20, 30, 40, 50],
            seeded: 3,
            earlier: vec![20, 40],
            ..weak_snap()
        }
    }

    #[test]
    fn the_range_and_the_name_count_real_pings_only() {
        let call = weak_call();
        let view = view_of(&input(&call, Some(&seeded_snap())));
        assert_eq!(view.pings, [20, 30, 40, 50], "the line draws every slot");
        assert_eq!(
            view.real_pings,
            [20, 40, 50],
            "the made-up 30 is not counted"
        );
        assert_eq!(graph_range(&view.real_pings), Some((20, 37, 50)));
        assert_ne!(graph_range(&view.pings), graph_range(&view.real_pings));
    }

    #[test]
    fn copy_lists_the_real_pings_with_the_2_s_ones_marked() {
        let call = weak_call();
        let view = view_of(&input(&call, Some(&seeded_snap())));
        let text = copy_text(&view, "v", "t");
        assert!(
            text.ends_with("Ping samples (ms, oldest first):\n(earlier: every 2 s) 20 40\n50"),
            "{text}"
        );
        assert!(!text.contains(" 30"), "no made-up value: {text}");
        assert_eq!(text.matches(copy::PINGS_EARLIER).count(), 1, "one marker");
        // Before the first 1 s read: the 2 s pings only.
        let early = ConnSnapshot {
            pings: vec![20, 30, 40],
            seeded: 3,
            earlier: vec![20, 40],
            ..weak_snap()
        };
        let text = copy_text(&view_of(&input(&call, Some(&early))), "v", "t");
        assert!(
            text.ends_with("Ping samples (ms, oldest first):\n(earlier: every 2 s) 20 40"),
            "{text}"
        );
    }

    #[test]
    fn the_smoothing_rests_on_a_filled_graph() {
        let t0 = Instant::now();
        let call = weak_call();
        let mut sm = Smooth::default();
        let empty = ConnSnapshot {
            pings: Vec::new(),
            ..weak_snap()
        };
        sm.see(&view_of(&input(&call, Some(&empty))), Some(&empty), t0);
        let filled = ConnSnapshot {
            pings: (0..60).map(|i| 20 + i % 9).collect(),
            seeded: 59,
            ..weak_snap()
        };
        let t1 = t0 + Duration::from_secs(1);
        sm.see(&view_of(&input(&call, Some(&filled))), Some(&filled), t1);
        let one = ConnSnapshot {
            pings: vec![20],
            ..weak_snap()
        };
        assert!(!sm.moving(t1), "a filled graph rests at once");
        assert!(close_to(
            &sm.points(&filled.pings, t1),
            &graph_points(&filled.pings)
        ));
        // Nor does a first ping glide in from an empty graph.
        let mut sm = Smooth::default();
        sm.see(&view_of(&input(&call, Some(&empty))), Some(&empty), t0);
        sm.see(&view_of(&input(&call, Some(&one))), Some(&one), t1);
        assert!(!sm.moving(t1));
    }
}
