//! The receiver's play gate (spec § 6, Receiving a play; protocol/04 § Play payload rules 1 to 5) and the instance
//! clock estimate rule 2 reads.
//!
//! The core hands up every play it accepted (a validated sender leaf, class matching op); whether it is played is
//! decided here, and nothing a play does reaches the prefetcher: a play of a sound not cached yet is skipped (rule 5,
//! Task 1 ruling I2).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use super::{AssetId, PlayId};
use crate::state::{CommunityId, DeviceId, UserId};

/// Rule 2: how far a play's `recv_ts` may be behind the instance clock as this client estimates it.
pub const FRESHNESS: Duration = Duration::from_millis(5_000);
/// Rule 4: a sender's next play is admitted this long after its last admitted one, by local receive time (the DS's 3 s
/// cooldown minus jitter slack).
pub const RECEIVER_COOLDOWN: Duration = Duration::from_millis(2_500);
/// How many own uploads the clock estimate keeps.
pub const OFFSET_SAMPLES: usize = 16;
/// `recv_ts` is whole Unix seconds: a receive is taken at the middle of its second.
const HALF_SECOND_MS: u64 = 500;

/// A play the core accepted, as the gate judges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayCandidate {
    pub community: CommunityId,
    pub user: UserId,
    pub device: DeviceId,
    pub asset: AssetId,
    pub play_id: PlayId,
    /// The instance's receive time, Unix seconds.
    pub recv_ts: u64,
}

/// Rules 1 to 5, with rule 4's per-sender marks.
#[derive(Debug, Default)]
pub struct PlayGate {
    last: HashMap<UserId, Instant>,
}

impl PlayGate {
    /// Whether `c` plays:
    /// 1. it arrived `live` (a `message.ct` frame while this device is in the call; never a backfill page);
    /// 2. its `recv_ts` is at most [`FRESHNESS`] behind `instance_now_ms`;
    /// 3. its sender is on neither the server mute nor the deafen list (`moderated`, the [`crate::state::voice`]
    ///    moderation bits, is 0);
    /// 4. its sender's last admitted play is at least [`RECEIVER_COOLDOWN`] older than `now`;
    /// 5. its sound is in the catalog with a validated cached clip (`clip_ready`).
    ///
    /// Only an admitted play raises its sender's mark.
    pub fn admit(
        &mut self,
        c: &PlayCandidate,
        live: bool,
        now: Instant,
        instance_now_ms: u64,
        moderated: u8,
        clip_ready: bool,
    ) -> bool {
        if !live {
            return false;
        }
        let received_ms = c
            .recv_ts
            .saturating_mul(1_000)
            .saturating_add(HALF_SECOND_MS);
        if instance_now_ms.saturating_sub(received_ms) > FRESHNESS.as_millis() as u64 {
            return false;
        }
        if moderated != 0 {
            return false;
        }
        if self
            .last
            .get(&c.user)
            .is_some_and(|t| now.saturating_duration_since(*t) < RECEIVER_COOLDOWN)
        {
            return false;
        }
        if !clip_ready {
            return false;
        }
        self.last
            .retain(|_, t| now.saturating_duration_since(*t) < RECEIVER_COOLDOWN);
        self.last.insert(c.user, now);
        true
    }
}

/// The instance clock as this client estimates it from its own uploads' `recv_ts`: the median offset of the last
/// [`OFFSET_SAMPLES`] uploads, so one upload held up on its way (or one jump of the local clock) moves nothing.
#[derive(Debug, Default)]
pub struct ClockOffset {
    samples: VecDeque<i64>,
}

impl ClockOffset {
    /// An own upload sent at local `sent_local_ms` (Unix ms) that the instance stamped `recv_ts` (Unix seconds).
    pub fn observe(&mut self, sent_local_ms: u64, recv_ts: u64) {
        let instance_ms = recv_ts.saturating_mul(1_000).saturating_add(HALF_SECOND_MS);
        let offset = instance_ms as i64 - sent_local_ms as i64;
        if self.samples.len() == OFFSET_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(offset);
    }

    /// Whether any upload was observed yet.
    pub fn known(&self) -> bool {
        !self.samples.is_empty()
    }

    /// The instance's clock at local `local_ms` (Unix ms): `local_ms` itself until an upload was observed.
    pub fn instance_now_ms(&self, local_ms: u64) -> u64 {
        if self.samples.is_empty() {
            return local_ms;
        }
        let mut sorted: Vec<i64> = self.samples.iter().copied().collect();
        sorted.sort_unstable();
        let median = sorted[sorted.len() / 2];
        (local_ms as i64).saturating_add(median).max(0) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_800_000_000;

    fn candidate(user: u8) -> PlayCandidate {
        PlayCandidate {
            community: CommunityId([1; 16]),
            user: UserId([user; 16]),
            device: DeviceId([user; 16]),
            asset: AssetId([9; 16]),
            play_id: PlayId([user; 16]),
            recv_ts: T,
        }
    }

    /// The instance clock this many ms after the play's receive second began.
    fn at(ms: u64) -> u64 {
        T * 1_000 + ms
    }

    #[test]
    fn gate_drops_backfilled_plays() {
        let mut g = PlayGate::default();
        let now = Instant::now();
        assert!(!g.admit(&candidate(1), false, now, at(600), 0, true));
        // The dropped backfill raised no mark: the same sender's live play right after plays.
        assert!(g.admit(&candidate(1), true, now, at(600), 0, true));
    }

    #[test]
    fn gate_drops_plays_older_than_5s_by_instance_clock() {
        let mut g = PlayGate::default();
        let now = Instant::now();
        // Received at the middle of second T: 5 s after that is the edge, a millisecond more is stale.
        assert!(!g.admit(&candidate(1), true, now, at(500 + 5_001), 0, true));
        assert!(g.admit(&candidate(2), true, now, at(500 + 5_000), 0, true));
        // A local clock running ahead does not matter: only the instance estimate is read.
        let mut c = ClockOffset::default();
        c.observe(T * 1_000 + 3_600_000, T);
        assert!(c.instance_now_ms(T * 1_000 + 3_600_000 + 1_000) < at(2_000));
    }

    #[test]
    fn gate_drops_moderated_sender() {
        let mut g = PlayGate::default();
        let now = Instant::now();
        use crate::state::voice::moderation::{DEAFENED, MUTED};
        assert!(!g.admit(&candidate(1), true, now, at(600), MUTED, true));
        assert!(!g.admit(&candidate(1), true, now, at(600), DEAFENED, true));
        assert!(g.admit(&candidate(1), true, now, at(600), 0, true));
    }

    #[test]
    fn gate_receiver_cooldown_2_5s() {
        let mut g = PlayGate::default();
        let t0 = Instant::now();
        assert!(g.admit(&candidate(1), true, t0, at(600), 0, true));
        assert!(!g.admit(
            &candidate(1),
            true,
            t0 + Duration::from_millis(2_499),
            at(600),
            0,
            true
        ));
        // Another sender is not held by it.
        assert!(g.admit(
            &candidate(2),
            true,
            t0 + Duration::from_millis(100),
            at(600),
            0,
            true
        ));
        // The refused play raised no mark: 2.5 s after the first admitted one plays.
        assert!(g.admit(
            &candidate(1),
            true,
            t0 + Duration::from_millis(2_500),
            at(600),
            0,
            true
        ));
    }

    #[test]
    fn gate_skips_uncached_and_bad() {
        let mut g = PlayGate::default();
        let now = Instant::now();
        // Uncached or bad (`clip_ready` false): skipped, and no mark is raised.
        assert!(!g.admit(&candidate(1), true, now, at(600), 0, false));
        assert!(g.admit(&candidate(1), true, now, at(600), 0, true));
    }

    #[test]
    fn clock_offset_median_resists_one_outlier() {
        let mut c = ClockOffset::default();
        assert!(!c.known());
        assert_eq!(c.instance_now_ms(42), 42);
        // The instance runs 2 s ahead of this device; each upload took 0 to 140 ms on its way. An upload the instance
        // stamped second `s` is taken as received at `s * 1000 + 500` on its clock.
        let sent = |recv_ts: u64, transit: u64| recv_ts * 1_000 + 500 - 2_000 - transit;
        for i in 0..15u64 {
            c.observe(sent(T + i * 10, (i * 10) % 150), T + i * 10);
        }
        // One upload held up 40 s on its way.
        c.observe(sent(T + 200, 40_000), T + 200);
        assert!(c.known());
        let local = T * 1_000 + 300_000;
        let est = c.instance_now_ms(local);
        assert!(
            (local + 2_000 - 200..=local + 2_000 + 200).contains(&est),
            "the estimate {} ms off",
            est as i64 - (local + 2_000) as i64
        );
        // The window keeps the last 16: 16 more honest samples push the outlier out.
        for i in 0..16u64 {
            c.observe(sent(T + i, 0), T + i);
        }
        assert_eq!(c.instance_now_ms(local), local + 2_000);
    }
}
