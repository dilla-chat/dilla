//! Who is watching a screen share (share quality badge plan, Task 3: Jonas 2026-12-16, "show how many is watching the
//! stream like discord"; everyone in the call sees it; a count, and the names on hover or focus; "watching" means the
//! share is on their screen).
//!
//! **What this device watches.** A screen share is watched while the window's video layer paints its picture (on the
//! stage, in the grid, full screen, in the DM call box, or "Your share"'s preview) and the window is presented: not
//! minimised, not hidden (gpui's [`gpui::Window::is_visible`]: macOS's occlusion state; on Windows shown and not
//! iconic; Wayland's `suspended` toplevel state; X11's map state and `VisibilityNotify`). The layer notes the streams it
//! painted at each draw ([`painted`]) and hands them over once all of a frame's passes ran ([`observe`], from its paint);
//! a visibility change hands over the empty set ([`hidden`]). Reading what was drawn adds no render; only a tell that
//! starts watching a share draws its tile's view once, since you count too (fix round 2). The set must hold [`STEADY`] before the call is told ([`Steady`]), so scrolling past a share or a quick
//! switch of the screen says nothing; the client's pacer sends it ([`dilla_client::features::share_quality`]).
//!
//! **Who watches here.** Every device in the call counts each share's watchers from the sets the others sent
//! ([`dilla_client::features::watching::watchers`]): distinct people, never the sharer, and you with them while this window told it watches ([`watchers_with_you`]). A share tile shows an eye and the
//! count beside its quality badge, and its list of watchers on hover or keyboard focus ([`MAX_ROWS`], then "+N more").
//!
//! Nothing here logs who watches, an id or a name.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use dilla_client::state::{AppState, DeviceId, UserId};
use gpui::{App, Task, WindowId};

/// How long what is drawn must stay the same before the call is told.
pub const STEADY: Duration = Duration::from_secs(2);
/// The most watchers the list names; the rest are "+N more".
pub const MAX_ROWS: usize = 8;

/// The debounce of what this device watches: a set is told once it has held [`STEADY`], and only when it differs from the
/// last one told.
#[derive(Debug, Default)]
pub struct Steady {
    /// What is drawn now (empty while the window is hidden).
    seen: BTreeSet<DeviceId>,
    /// When `seen` last changed.
    since: Option<Instant>,
    /// What the call was last told.
    told: BTreeSet<DeviceId>,
}

/// What to do after a look at [`Steady`].
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Tell the call this set.
    Tell(BTreeSet<DeviceId>),
    /// Look again then.
    At(Instant),
    /// Nothing until what is drawn changes.
    Idle,
}

impl Steady {
    /// What is drawn at `now`. Whether it changed (a look is then due [`STEADY`] later).
    pub fn observe(&mut self, drawn: BTreeSet<DeviceId>, now: Instant) -> bool {
        if drawn == self.seen {
            return false;
        }
        self.seen = drawn;
        self.since = Some(now);
        true
    }

    /// A look at `now`.
    pub fn step(&mut self, now: Instant) -> Step {
        let Some(since) = self.since else {
            return Step::Idle;
        };
        if self.seen == self.told {
            self.since = None;
            return Step::Idle;
        }
        let at = since + STEADY;
        if now < at {
            return Step::At(at);
        }
        self.since = None;
        self.told = self.seen.clone();
        Step::Tell(self.told.clone())
    }

    /// What the call was last told.
    pub fn told(&self) -> &BTreeSet<DeviceId> {
        &self.told
    }
}

/// A window's watching: its debounce, and the look it has scheduled.
#[derive(Default)]
struct Watch {
    steady: Steady,
    look: Option<Task<()>>,
    /// How many times the call was told (tests).
    tells: u64,
    /// The call the debounce is for.
    call: Option<[u8; 16]>,
}

/// The device of a stream key's hex.
pub(super) fn device_of(hex: &str) -> Option<DeviceId> {
    if hex.len() != 32 {
        return None;
    }
    let mut d = [0u8; 16];
    for (i, b) in d.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(DeviceId(d))
}

/// `window`'s video layer painted the screen shares `painted` in its last draw, every pass of it done (`visible`: the
/// window is presented). The debounce takes it; a change schedules a look [`STEADY`] later. No draw is asked for.
pub(super) fn observe(window: WindowId, painted: BTreeSet<DeviceId>, visible: bool, cx: &mut App) {
    let drawn = if visible { painted } else { BTreeSet::new() };
    let now = cx.background_executor().now();
    let call = super::ui_of(window, cx).and_then(|u| u.state.voice.call.call_id);
    let watch = crate::per_window::get_mut::<Watch>(window, cx);
    // Fix round 1: the client forgets the set when its call ends; another call starts from nothing, so what is drawn
    // there is told, the same set too.
    if watch.call != call {
        watch.call = call;
        watch.steady = Steady::default();
    }
    if watch.steady.observe(drawn, now) {
        schedule(window, now + STEADY, cx);
    }
}

/// `window` is no longer presented (minimised, hidden, covered where the platform says so): it watches nothing.
pub(super) fn hidden(window: WindowId, cx: &mut App) {
    observe(window, BTreeSet::new(), false, cx);
}

/// A look at `window`'s watching at `at` (the one before it is dropped).
fn schedule(window: WindowId, at: Instant, cx: &mut App) {
    let wait = at.saturating_duration_since(cx.background_executor().now());
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| look(window, cx));
    });
    crate::per_window::get_mut::<Watch>(window, cx).look = Some(task);
}

/// What `window` has drawn has held: the call is told (the own stream left out: a sharer never watches their own).
fn look(window: WindowId, cx: &mut App) {
    let now = cx.background_executor().now();
    let watch = crate::per_window::get_mut::<Watch>(window, cx);
    let before = watch.steady.told().clone();
    let step = watch.steady.step(now);
    match step {
        Step::Tell(mut set) => {
            crate::per_window::get_mut::<Watch>(window, cx).tells += 1;
            let started = set.difference(&before).next().is_some();
            if let Some(own) = super::ui_of(window, cx).and_then(|ui| super::own_device(&ui.state))
            {
                set.remove(&own);
            }
            if let Some(voice) = super::voice(window, cx) {
                voice.set_watching(&set);
            }
            // Fix round 2: you count on what you watch, here too: a share you started watching has its tile's view
            // draw again, once. One you stopped watching is no longer drawn (or the window is hidden): its count moves
            // at its next draw, and nothing is drawn for it now.
            if started && !super::layer::notify_share_owners(window, cx) {
                cx.refresh_windows();
            }
        }
        Step::At(at) => schedule(window, at, cx),
        Step::Idle => {}
    }
}

/// Test hook: `window` told the call it watches `set` (as a steady draw would have).
#[cfg(any(test, feature = "test-hooks"))]
pub fn set_told_for_tests(window: WindowId, set: BTreeSet<DeviceId>, cx: &mut App) {
    let watch = crate::per_window::get_mut::<Watch>(window, cx);
    watch.steady.seen = set.clone();
    watch.steady.told = set;
}

/// How many times `window` told the call what it watches (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn tells(window: WindowId, cx: &App) -> u64 {
    crate::per_window::get::<Watch>(window, cx).map_or(0, |w| w.tells)
}

/// What `window` last told the call it watches (tests).
#[cfg(any(test, feature = "test-hooks"))]
pub fn told(window: WindowId, cx: &App) -> BTreeSet<DeviceId> {
    crate::per_window::get::<Watch>(window, cx)
        .map(|w| w.steady.told().clone())
        .unwrap_or_default()
}

/// The people watching the screen share of `device` in the own call (`state`), in the roster's order.
pub fn watchers(state: &AppState, device: DeviceId) -> Vec<UserId> {
    dilla_client::features::watching::watchers(&state.voice, device)
}

/// What `window` last told the call it watches (the own set never comes back from the call).
pub(super) fn told_set(window: WindowId, cx: &App) -> BTreeSet<DeviceId> {
    crate::per_window::get::<Watch>(window, cx)
        .map(|w| w.steady.told().clone())
        .unwrap_or_default()
}

/// Fix round 2 (Jonas: everyone watching counts, you included): [`watchers`] with you, first, while this window told
/// the call it watches the share of `device` (`told`): once, and never on your own share (nor one of your other
/// devices').
pub fn watchers_with_you(
    state: &AppState,
    device: DeviceId,
    told: &BTreeSet<DeviceId>,
) -> Vec<UserId> {
    let mut list = watchers(state, device);
    let Some(me) = state.account.user_id else {
        return list;
    };
    let sharer = state
        .voice
        .calls
        .values()
        .flat_map(|c| c.participants.iter())
        .find(|p| p.device_id == device)
        .map(|p| p.user_id);
    if told.contains(&device) && sharer != Some(me) && !list.contains(&me) {
        list.insert(0, me);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ds: &[u8]) -> BTreeSet<DeviceId> {
        ds.iter().map(|d| DeviceId([*d; 16])).collect()
    }

    /// What is drawn is told once it held 2 s; a change inside the 2 s starts them again; the same set twice is told once.
    #[test]
    fn the_set_is_told_after_two_steady_seconds() {
        let t = Instant::now();
        let mut s = Steady::default();
        assert_eq!(s.step(t), Step::Idle);
        assert!(s.observe(set(&[1]), t));
        assert_eq!(
            s.step(t + Duration::from_millis(1999)),
            Step::At(t + STEADY)
        );
        // Scrolled past: another set at 1.5 s, the first never told.
        let scrolled = t + Duration::from_millis(1500);
        assert!(s.observe(set(&[1, 2]), scrolled));
        assert_eq!(s.step(t + STEADY), Step::At(scrolled + STEADY));
        assert_eq!(s.step(scrolled + STEADY), Step::Tell(set(&[1, 2])));
        assert_eq!(s.told(), &set(&[1, 2]));
        assert_eq!(s.step(scrolled + STEADY * 2), Step::Idle);
        // The same set again tells nothing.
        assert!(!s.observe(set(&[1, 2]), scrolled + STEADY * 3));
        assert_eq!(s.step(scrolled + STEADY * 4), Step::Idle);
    }

    /// A quick switch away and back (under 2 s) tells nothing: the set is the one told already.
    #[test]
    fn a_quick_switch_tells_nothing() {
        let t = Instant::now();
        let mut s = Steady::default();
        s.observe(set(&[1]), t);
        assert_eq!(s.step(t + STEADY), Step::Tell(set(&[1])));
        let away = t + Duration::from_secs(10);
        s.observe(set(&[]), away);
        s.observe(set(&[1]), away + Duration::from_millis(800));
        assert_eq!(s.step(away + Duration::from_secs(5)), Step::Idle);
        assert_eq!(s.told(), &set(&[1]));
    }

    #[test]
    fn a_stream_key_names_its_device() {
        let d = DeviceId([0xab; 16]);
        assert_eq!(device_of(&d.hex()), Some(d));
        assert_eq!(device_of("ab"), None);
        assert_eq!(device_of(&"zz".repeat(16)), None);
    }
}
