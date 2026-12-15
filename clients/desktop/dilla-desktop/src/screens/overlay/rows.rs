//! The overlay's rows: who is shown, in what order, and how far each has faded. Pure: the caller supplies the clock and
//! the speaking set, so the fade is tested without waiting.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use dilla_client::state::{DeviceId, UserId};
use gpui::SharedString;

/// How long a row that stopped speaking stays, fading out.
pub const FADE: Duration = Duration::from_millis(500);
/// The most rows drawn, the overflow row ("+N") among them.
pub const MAX_ROWS: usize = 8;

/// One person shown.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayRow {
    pub user: UserId,
    pub name: SharedString,
    /// `None` while speaking, else how much of the fade has elapsed, 0..1.
    pub fading: Option<f32>,
}

struct Entry {
    user: UserId,
    /// When it stopped speaking; `None` while it speaks.
    gone_at: Option<Instant>,
}

/// The people shown, one row per person, in the order they first spoke.
#[derive(Default)]
pub struct Rows {
    entries: Vec<Entry>,
}

impl Rows {
    /// Takes the speaking set as of `now`, `user_of` giving a device's person (a device it does not know is left out): a
    /// person speaks while any of their devices does. A new speaker is added, one that stopped starts to fade, one that
    /// resumed is solid again, and one whose fade is over is dropped.
    pub fn update(
        &mut self,
        speaking: &BTreeSet<DeviceId>,
        user_of: impl Fn(DeviceId) -> Option<UserId>,
        now: Instant,
    ) {
        let mut users: Vec<UserId> = Vec::new();
        // The set is ordered by device: people who start in the same update come in that order.
        for user in speaking.iter().filter_map(|d| user_of(*d)) {
            if !users.contains(&user) {
                users.push(user);
            }
        }
        for e in &mut self.entries {
            if users.contains(&e.user) {
                e.gone_at = None;
            } else if e.gone_at.is_none() {
                e.gone_at = Some(now);
            }
        }
        self.entries.retain(|e| !Self::over(e, now));
        for user in users {
            if !self.entries.iter().any(|e| e.user == user) {
                self.entries.push(Entry {
                    user,
                    gone_at: None,
                });
            }
        }
    }

    /// Drops every row at once (the call ended, or the overlay was hidden).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn over(e: &Entry, now: Instant) -> bool {
        e.gone_at
            .is_some_and(|at| now.saturating_duration_since(at) >= FADE)
    }

    /// The people drawn at `now` and how many more there are than fit (the "+N" row), `resolve` giving a person's name;
    /// a person it does not know is skipped. At most `MAX_ROWS` rows are drawn in all: when there are more people than
    /// that, `MAX_ROWS - 1` of them and the overflow row.
    pub fn view(
        &self,
        now: Instant,
        resolve: impl Fn(UserId) -> Option<SharedString>,
    ) -> (Vec<OverlayRow>, usize) {
        let all = self
            .entries
            .iter()
            .filter(|e| !Self::over(e, now))
            .filter_map(|e| {
                let name = resolve(e.user)?;
                let fading = e.gone_at.map(|at| {
                    (now.saturating_duration_since(at).as_secs_f32() / FADE.as_secs_f32())
                        .clamp(0.0, 1.0)
                });
                Some(OverlayRow {
                    user: e.user,
                    name,
                    fading,
                })
            })
            .collect();
        cap(all)
    }

    pub fn rows(
        &self,
        now: Instant,
        resolve: impl Fn(UserId) -> Option<SharedString>,
    ) -> Vec<OverlayRow> {
        self.view(now, resolve).0
    }

    pub fn overflow(
        &self,
        now: Instant,
        resolve: impl Fn(UserId) -> Option<SharedString>,
    ) -> usize {
        self.view(now, resolve).1
    }

    /// When the earliest running fade ends: the moment to draw again.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        self.entries
            .iter()
            .filter_map(|e| e.gone_at)
            .map(|at| at + FADE)
            .filter(|end| *end > now)
            .min()
    }
}

/// `rows` cut to what fits: all of them up to `MAX_ROWS`, else `MAX_ROWS - 1` and the count left over.
pub fn cap(mut rows: Vec<OverlayRow>) -> (Vec<OverlayRow>, usize) {
    if rows.len() <= MAX_ROWS {
        return (rows, 0);
    }
    let keep = MAX_ROWS - 1;
    let over = rows.len() - keep;
    rows.truncate(keep);
    (rows, over)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(n: u8) -> DeviceId {
        DeviceId([n; 16])
    }

    fn user(n: u8) -> UserId {
        UserId([n; 16])
    }

    fn set(ns: &[u8]) -> BTreeSet<DeviceId> {
        ns.iter().map(|n| dev(*n)).collect()
    }

    /// Every device is a person of its own, with the same number.
    fn own(d: DeviceId) -> Option<UserId> {
        Some(UserId(d.0))
    }

    fn known(u: UserId) -> Option<SharedString> {
        Some(format!("p{}", u.0[0]).into())
    }

    #[test]
    fn a_device_that_stops_fades_for_500ms_then_goes() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let mut r = Rows::default();
        r.update(&set(&[1]), own, t0);
        r.update(&set(&[]), own, t1);
        let mid = r.rows(t1 + Duration::from_millis(250), known);
        assert_eq!(mid.len(), 1);
        assert!((mid[0].fading.expect("fading") - 0.5).abs() < 0.01);
        assert!(r.rows(t1 + FADE, known).is_empty());
        assert_eq!(r.next_wake(t1), Some(t1 + FADE));
        assert_eq!(r.next_wake(t1 + FADE), None);
    }

    #[test]
    fn a_device_that_resumes_mid_fade_is_solid_again() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let mut r = Rows::default();
        r.update(&set(&[1]), own, t0);
        r.update(&set(&[]), own, t1);
        r.update(&set(&[1]), own, t1 + Duration::from_millis(200));
        let rows = r.rows(t1 + Duration::from_millis(200), known);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fading, None);
        assert_eq!(r.next_wake(t1), None);
    }

    #[test]
    fn clear_drops_fading_rows_at_once() {
        let t0 = Instant::now();
        let mut r = Rows::default();
        r.update(&set(&[1]), own, t0);
        r.update(&set(&[]), own, t0 + Duration::from_secs(1));
        r.clear();
        assert!(r.rows(t0 + Duration::from_secs(1), known).is_empty());
    }

    #[test]
    fn order_is_stable_by_first_spoke() {
        let t0 = Instant::now();
        let mut r = Rows::default();
        // Device 2 spoke first but sorts after device 1: the order comes from when they first spoke, not from the set.
        r.update(&set(&[2]), own, t0);
        r.update(&set(&[2, 1]), own, t0 + Duration::from_millis(10));
        let order =
            |r: &Rows, t| -> Vec<UserId> { r.rows(t, known).iter().map(|x| x.user).collect() };
        let t = t0 + Duration::from_millis(20);
        assert_eq!(order(&r, t), vec![user(2), user(1)]);
        r.update(&set(&[1]), own, t);
        r.update(&set(&[2, 1]), own, t + Duration::from_millis(100));
        assert_eq!(
            order(&r, t + Duration::from_millis(100)),
            vec![user(2), user(1)]
        );
    }

    #[test]
    fn more_than_eight_caps_with_overflow() {
        let now = Instant::now();
        let mut r = Rows::default();
        r.update(&(1..=10).map(dev).collect(), own, now);
        assert_eq!(r.rows(now, known).len(), 7);
        assert_eq!(r.overflow(now, known), 3);
        let mut r = Rows::default();
        r.update(&(1..=8).map(dev).collect(), own, now);
        assert_eq!(r.rows(now, known).len(), 8);
        assert_eq!(r.overflow(now, known), 0);
    }

    #[test]
    fn unknown_device_is_skipped() {
        let now = Instant::now();
        let mut r = Rows::default();
        r.update(&set(&[1, 2]), |d| (d != dev(1)).then_some(UserId(d.0)), now);
        let rows = r.rows(now, known);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].user, user(2));
        // A person whose name is not known is skipped too.
        let rows = r.rows(now, |u| if u == user(2) { None } else { known(u) });
        assert!(rows.is_empty());
    }

    /// One person speaking from two devices is one row; they stop only when both devices stop.
    #[test]
    fn two_devices_of_one_user_show_one_row() {
        let t0 = Instant::now();
        let both = |d: DeviceId| (d == dev(1) || d == dev(2)).then_some(user(7));
        let mut r = Rows::default();
        r.update(&set(&[1, 2]), both, t0);
        let rows = r.rows(t0, known);
        assert_eq!(rows.len(), 1, "one row per person");
        assert_eq!(rows[0].user, user(7));
        let t1 = t0 + Duration::from_millis(100);
        r.update(&set(&[2]), both, t1);
        assert_eq!(r.rows(t1, known)[0].fading, None, "one device still speaks");
        let t2 = t1 + Duration::from_millis(100);
        r.update(&set(&[]), both, t2);
        assert!(
            r.rows(t2, known)[0].fading.is_some(),
            "both stopped: it fades"
        );
    }
}
