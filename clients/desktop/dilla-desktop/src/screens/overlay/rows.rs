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
    pub device: DeviceId,
    pub user: UserId,
    pub name: SharedString,
    /// `None` while speaking, else how much of the fade has elapsed, 0..1.
    pub fading: Option<f32>,
}

struct Entry {
    device: DeviceId,
    /// When it stopped speaking; `None` while it speaks.
    gone_at: Option<Instant>,
}

/// The devices shown, in the order they first spoke.
#[derive(Default)]
pub struct Rows {
    entries: Vec<Entry>,
}

impl Rows {
    /// Takes the speaking set as of `now`: a new speaker is added, one that stopped starts to fade, one that resumed is
    /// solid again, and one whose fade is over is dropped.
    pub fn update(&mut self, speaking: &BTreeSet<DeviceId>, now: Instant) {
        for e in &mut self.entries {
            if speaking.contains(&e.device) {
                e.gone_at = None;
            } else if e.gone_at.is_none() {
                e.gone_at = Some(now);
            }
        }
        self.entries.retain(|e| !Self::over(e, now));
        for d in speaking {
            if !self.entries.iter().any(|e| e.device == *d) {
                self.entries.push(Entry {
                    device: *d,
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

    /// The people drawn at `now` and how many more there are than fit (the "+N" row), `resolve` giving a device's person;
    /// a device it does not know is skipped. At most `MAX_ROWS` rows are drawn in all: when there are more people than
    /// that, `MAX_ROWS - 1` of them and the overflow row.
    pub fn view(
        &self,
        now: Instant,
        resolve: impl Fn(DeviceId) -> Option<(UserId, SharedString)>,
    ) -> (Vec<OverlayRow>, usize) {
        let all = self
            .entries
            .iter()
            .filter(|e| !Self::over(e, now))
            .filter_map(|e| {
                let (user, name) = resolve(e.device)?;
                let fading = e.gone_at.map(|at| {
                    (now.saturating_duration_since(at).as_secs_f32() / FADE.as_secs_f32())
                        .clamp(0.0, 1.0)
                });
                Some(OverlayRow {
                    device: e.device,
                    user,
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
        resolve: impl Fn(DeviceId) -> Option<(UserId, SharedString)>,
    ) -> Vec<OverlayRow> {
        self.view(now, resolve).0
    }

    pub fn overflow(
        &self,
        now: Instant,
        resolve: impl Fn(DeviceId) -> Option<(UserId, SharedString)>,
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

    fn set(ns: &[u8]) -> BTreeSet<DeviceId> {
        ns.iter().map(|n| dev(*n)).collect()
    }

    fn known(d: DeviceId) -> Option<(UserId, SharedString)> {
        Some((UserId(d.0), format!("p{}", d.0[0]).into()))
    }

    #[test]
    fn a_device_that_stops_fades_for_500ms_then_goes() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let mut r = Rows::default();
        r.update(&set(&[1]), t0);
        r.update(&set(&[]), t1);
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
        r.update(&set(&[1]), t0);
        r.update(&set(&[]), t1);
        r.update(&set(&[1]), t1 + Duration::from_millis(200));
        let rows = r.rows(t1 + Duration::from_millis(200), known);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fading, None);
        assert_eq!(r.next_wake(t1), None);
    }

    #[test]
    fn clear_drops_fading_rows_at_once() {
        let t0 = Instant::now();
        let mut r = Rows::default();
        r.update(&set(&[1]), t0);
        r.update(&set(&[]), t0 + Duration::from_secs(1));
        r.clear();
        assert!(r.rows(t0 + Duration::from_secs(1), known).is_empty());
    }

    #[test]
    fn order_is_stable_by_first_spoke() {
        let t0 = Instant::now();
        let mut r = Rows::default();
        // Device 2 spoke first but sorts after device 1: the order comes from when they first spoke, not from the set.
        r.update(&set(&[2]), t0);
        r.update(&set(&[2, 1]), t0 + Duration::from_millis(10));
        let order =
            |r: &Rows, t| -> Vec<DeviceId> { r.rows(t, known).iter().map(|x| x.device).collect() };
        let t = t0 + Duration::from_millis(20);
        assert_eq!(order(&r, t), vec![dev(2), dev(1)]);
        r.update(&set(&[1]), t);
        r.update(&set(&[2, 1]), t + Duration::from_millis(100));
        assert_eq!(
            order(&r, t + Duration::from_millis(100)),
            vec![dev(2), dev(1)]
        );
    }

    #[test]
    fn more_than_eight_caps_with_overflow() {
        let now = Instant::now();
        let mut r = Rows::default();
        r.update(&(1..=10).map(dev).collect(), now);
        assert_eq!(r.rows(now, known).len(), 7);
        assert_eq!(r.overflow(now, known), 3);
        let mut r = Rows::default();
        r.update(&(1..=8).map(dev).collect(), now);
        assert_eq!(r.rows(now, known).len(), 8);
        assert_eq!(r.overflow(now, known), 0);
    }

    #[test]
    fn unknown_device_is_skipped() {
        let now = Instant::now();
        let mut r = Rows::default();
        r.update(&set(&[1, 2]), now);
        let rows = r.rows(now, |d| if d == dev(1) { None } else { known(d) });
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].device, dev(2));
    }
}
