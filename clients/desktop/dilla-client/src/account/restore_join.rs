//! The join pass of a restore (protocol/06 § Restore, "Joining for waiting entries"): after each round of imports, a
//! device that restored joins the channels whose entries wait for a group, the channels the `waiting` of its import
//! results name, less those it holds a group for. It joins no other channel, and only while the restore follows the
//! manifest (the 72-hour window): after it, nothing here runs.
//!
//! - **Order:** DMs and group DMs first, then community text channels, each by the newest `recv_ts` its waiting entries
//!   carry, newest first; a channel whose join failed before goes after those not yet asked.
//! - **Existing groups only:** a channel is joined through the group the instance already names for it
//!   ([`Joined::NoGroup`] when it names none: the channel is skipped, and waits until the user opens it). Nothing here
//!   registers a group.
//! - **History channels only:** a voice channel (any channel with no timeline) is dropped for the run, and so is a
//!   channel whose join is refused because the user may no longer read it ([`Joined::Dropped`]: the instance's `404
//!   E_NOT_FOUND` for a device it does not admit, `403`, `E_NOT_MEMBER`, a closed group or a channel that is gone).
//! - **Caps:** one join at a time (each on the channel's lane, the engine's), a [`PAUSE`] between two joins, at most
//!   [`PER_PASS`] joins a pass and [`PER_RUN`] a restore run (a run is one start of the app: a restart starts one
//!   again), and a `429` is obeyed for its `retry_after_ms` up to [`MAX_RETRY_WAIT`] (at most [`RETRIES`] times a
//!   channel a pass; a longer hint ends the pass).
//! - **No polling of what cannot be joined:** the DM list is read once a run ([`JoinPort::held_channels`]). A pass that
//!   is not after a round of imports runs only while a join failed in a way that may pass later ([`JoinPass::due`]),
//!   [`FIRST_BACKOFF`] after it and then twice as long each time, up to [`MAX_BACKOFF`], or when the last pass stopped
//!   at [`PER_PASS`] with channels left ([`PAUSE`] after it). A channel that is not known or has no group waits for a
//!   group change, never for a timer.
//!
//! How many channels are still to join now is told to the port after every step ([`JoinPort::joining`]): the phone
//! engine's restore line reads it. A channel waiting for a backoff, or with no group, is not counted; at the end of a
//! pass the count is what a cut pass left for its next one, else 0, so the restore's Done shows. The pass logs one line at its end with the outcome codes it met: no channel, no
//! group and no count.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use tokio::time::Instant;

/// The pause between two joins of a pass.
pub const PAUSE: Duration = Duration::from_secs(2);
/// The most joins one pass makes.
pub const PER_PASS: u32 = 40;
/// The most joins one restore run makes.
pub const PER_RUN: u32 = 200;
/// How often one channel's join is tried again after a `429` in one pass.
pub const RETRIES: u32 = 3;
/// A `429` with no `retry_after_ms` waits this long.
pub const DEFAULT_RETRY: Duration = Duration::from_secs(5);
/// The longest `retry_after_ms` waited out in a pass; a longer one ends the pass.
pub const MAX_RETRY_WAIT: Duration = Duration::from_secs(60);
/// The first wait before a failed join is tried again outside a round of imports.
pub const FIRST_BACKOFF: Duration = Duration::from_secs(60);
/// The longest such wait.
pub const MAX_BACKOFF: Duration = Duration::from_secs(60 * 60);

/// What a waiting entry's channel is to this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A DM or a group DM of this account.
    Dm,
    /// A community text channel (one with a timeline).
    Text,
    /// A community channel with no timeline (voice, a category): dropped.
    NoHistory,
    /// Not known to this device (yet): left for a later pass.
    Unknown,
}

/// How one join ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    Joined,
    /// The instance names no group for the channel: nothing was asked, and none is registered.
    NoGroup,
    /// The user may not read the channel (any more), or it is gone: dropped for the run.
    Dropped,
    /// `429`: tried again after this long.
    RetryAfter(Duration),
    /// Any other failure: tried again later.
    Failed,
}

/// What the join pass needs of the client.
#[async_trait::async_trait]
pub trait JoinPort: Send + Sync {
    /// The channels this device holds a text group for; `read_lists`: read the DM list first (once a run).
    async fn held_channels(&self, _read_lists: bool) -> BTreeSet<[u8; 16]> {
        BTreeSet::new()
    }
    /// What `channel` is to this device.
    async fn target(&self, _channel: [u8; 16]) -> Target {
        Target::Unknown
    }
    /// Joins the group the instance names for `channel` (never registers one).
    async fn join(&self, _channel: [u8; 16], _target: Target) -> Joined {
        Joined::Failed
    }
    /// How many channels are still to join.
    fn joining(&self, _left: u32) {}
}

/// The join pass's memory over one restore run.
#[derive(Debug)]
pub struct JoinPass {
    /// Each channel waiting entries name, with the newest `recv_ts` among them.
    waiting: BTreeMap<[u8; 16], u64>,
    /// Channels dropped for the run.
    dropped: BTreeSet<[u8; 16]>,
    /// Channels whose join failed in a way that may pass later: asked after the others, and the only reason for a
    /// pass outside a round of imports.
    failed: BTreeSet<[u8; 16]>,
    /// The last pass stopped at [`PER_PASS`] with channels it did not reach: the next pass is due a [`PAUSE`] after it.
    more: bool,
    /// Joins asked of the instance in this run.
    asked: u32,
    /// The DM list was read in this run.
    lists_read: bool,
    /// When a pass outside a round of imports is due, and the wait after it.
    next: Option<Instant>,
    backoff: Duration,
}

impl Default for JoinPass {
    fn default() -> Self {
        Self {
            waiting: BTreeMap::new(),
            dropped: BTreeSet::new(),
            failed: BTreeSet::new(),
            more: false,
            asked: 0,
            lists_read: false,
            next: None,
            backoff: FIRST_BACKOFF,
        }
    }
}

impl JoinPass {
    /// An import result's `waiting` (`[[channel_id, newest recv_ts]…]`).
    pub fn note(&mut self, waiting: &[([u8; 16], u64)]) {
        for (channel, newest) in waiting {
            let at = self.waiting.entry(*channel).or_insert(*newest);
            *at = (*at).max(*newest);
        }
    }

    /// The joining is over (the follow window ended, or the restore did): nothing is still to join.
    pub fn end(&self, port: &dyn JoinPort) {
        port.joining(0);
    }

    /// No chunk waits for a group any more (a newer manifest dropped them, or they were imported): nothing is left to
    /// join for, and nothing is still to join.
    pub fn clear(&mut self, port: &dyn JoinPort) {
        self.waiting.clear();
        self.failed.clear();
        self.more = false;
        self.next = None;
        port.joining(0);
    }

    /// Whether any channel waits to be joined.
    pub fn any(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether a pass outside a round of imports is due now: only while a join failed in a way that may pass later, or
    /// the last pass stopped at its cap with channels left, once its wait is over, and while the run's cap is not spent.
    pub fn due(&self) -> bool {
        self.asked < PER_RUN
            && (self.more || !self.failed.is_empty())
            && self.next.is_some_and(|at| Instant::now() >= at)
    }

    /// How long until [`JoinPass::due`] may turn true (`None`: nothing to wait for).
    pub fn wait(&self) -> Option<Duration> {
        if (self.failed.is_empty() && !self.more) || self.asked >= PER_RUN {
            return None;
        }
        self.next
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    /// One pass (see the module documentation). Answers whether a channel was joined (its waiting chunks are then
    /// imported again).
    pub async fn run(&mut self, port: &dyn JoinPort) -> bool {
        if self.waiting.is_empty() || self.asked >= PER_RUN {
            return false;
        }
        let read_lists = !std::mem::replace(&mut self.lists_read, true);
        let held = port.held_channels(read_lists).await;
        // `(asked before and failed, tier: 0 DM 1 text, newest recv_ts, channel)`.
        let mut asks: Vec<(bool, u8, u64, [u8; 16])> = Vec::new();
        for (&channel, &newest) in &self.waiting {
            if held.contains(&channel) || self.dropped.contains(&channel) {
                continue;
            }
            let retried = self.failed.contains(&channel);
            match port.target(channel).await {
                Target::Dm => asks.push((retried, 0, newest, channel)),
                Target::Text => asks.push((retried, 1, newest, channel)),
                Target::NoHistory => {
                    self.dropped.insert(channel);
                }
                // The structure or the DM list may not name it yet: a group change looks again.
                Target::Unknown => {}
            }
        }
        let (dropped, held_now) = (&self.dropped, &held);
        self.waiting
            .retain(|c, _| !dropped.contains(c) && !held_now.contains(c));
        self.failed
            .retain(|c| !dropped.contains(c) && !held_now.contains(c));
        // Every channel not asked before first, DMs then text channels, then the ones that failed before in the same
        // order; newest first within each.
        asks.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(b.2.cmp(&a.2))
                .then(a.3.cmp(&b.3))
        });
        let order: Vec<(Target, [u8; 16])> = asks
            .into_iter()
            .map(|(_, tier, _, c)| (if tier == 0 { Target::Dm } else { Target::Text }, c))
            .collect();
        let mut left = u32::try_from(order.len()).unwrap_or(u32::MAX);
        port.joining(left);
        // Channels this pass did not reach because it stopped at its cap, and that have not failed before.
        let mut unreached = 0usize;
        let (mut asked, mut paused_for, mut joined) = (0u32, false, false);
        // The outcome codes this pass met, logged once at its end.
        let mut met: BTreeSet<&'static str> = BTreeSet::new();
        let mut cut = false;
        for (i, &(target, channel)) in order.iter().enumerate() {
            if cut || self.asked >= PER_RUN {
                break;
            }
            if asked >= PER_PASS {
                // Only the channels not reached that have not failed are joinable now; the failed ones wait for
                // their backoff.
                unreached = order_rest(&order, i, &self.failed);
                break;
            }
            let mut tries = 0;
            let outcome = loop {
                // One join at a time, a pause after each that reached the instance (a 429's wait stands for it).
                if paused_for {
                    tokio::time::sleep(PAUSE).await;
                }
                let out = port.join(channel, target).await;
                paused_for = out != Joined::NoGroup;
                if paused_for {
                    asked += 1;
                    self.asked += 1;
                }
                match out {
                    Joined::RetryAfter(wait) if wait > MAX_RETRY_WAIT => {
                        // An instance that asks for longer ends the pass: the restore is never parked on it.
                        met.insert("E_RATE_LIMITED");
                        cut = true;
                        break out;
                    }
                    Joined::RetryAfter(wait)
                        if tries < RETRIES && asked < PER_PASS && self.asked < PER_RUN =>
                    {
                        tries += 1;
                        met.insert("E_RATE_LIMITED");
                        tokio::time::sleep(wait).await;
                        paused_for = false;
                    }
                    out => break out,
                }
            };
            match outcome {
                Joined::Joined => {
                    met.insert("joined");
                    self.waiting.remove(&channel);
                    self.failed.remove(&channel);
                    joined = true;
                    left -= 1;
                }
                Joined::Dropped => {
                    met.insert("dropped");
                    self.waiting.remove(&channel);
                    self.failed.remove(&channel);
                    self.dropped.insert(channel);
                    left -= 1;
                }
                // Waits for the user to open it, or for a group change: not counted as still to join.
                Joined::NoGroup => {
                    met.insert("no_group");
                    self.failed.remove(&channel);
                    left -= 1;
                }
                // Tried again after a backoff: not joinable now, so not counted as still to join.
                Joined::Failed | Joined::RetryAfter(_) => {
                    met.insert("failed");
                    self.failed.insert(channel);
                    left -= 1;
                }
            }
            port.joining(left);
        }
        // Still to join now: only the channels a pass cut at its cap did not reach, which its own next pass asks (a
        // failed one waits for its backoff, and is not counted). The run's cap spent, nothing is (the phones' card
        // clears, and Done shows).
        self.more = unreached > 0 && self.asked < PER_RUN;
        port.joining(if self.more {
            u32::try_from(unreached).unwrap_or(u32::MAX)
        } else {
            0
        });
        if joined {
            self.backoff = FIRST_BACKOFF;
        }
        if self.more {
            self.next = Some(Instant::now() + PAUSE);
        } else if self.failed.is_empty() {
            self.next = None;
        } else {
            self.next = Some(Instant::now() + self.backoff);
            self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        }
        if !met.is_empty() {
            let codes: Vec<&str> = met.into_iter().collect();
            log::info!("restore: a join pass ended ({})", codes.join(", "));
        }
        joined
    }
}

/// How many of `order` from `from` on have not failed before: what a pass cut at its cap leaves joinable now.
fn order_rest(order: &[(Target, [u8; 16])], from: usize, failed: &BTreeSet<[u8; 16]>) -> usize {
    order[from..]
        .iter()
        .filter(|(_, c)| !failed.contains(c))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A client of channels, each with its target and the answers its joins get, in order (then [`Joined::Joined`]).
    #[derive(Default)]
    struct Port {
        targets: Mutex<BTreeMap<[u8; 16], Target>>,
        answers: Mutex<BTreeMap<[u8; 16], Vec<Joined>>>,
        held: Mutex<BTreeSet<[u8; 16]>>,
        /// Every join asked, in order, with the (paused) clock at the time.
        asked: Mutex<Vec<([u8; 16], tokio::time::Instant)>>,
        left: Mutex<Vec<u32>>,
        lists_read: Mutex<u32>,
    }

    impl Port {
        fn with(targets: &[([u8; 16], Target)]) -> Self {
            let port = Self::default();
            port.targets.lock().unwrap().extend(targets.iter().copied());
            port
        }
        fn answer(&self, channel: [u8; 16], answers: &[Joined]) {
            self.answers
                .lock()
                .unwrap()
                .insert(channel, answers.to_vec());
        }
        fn asked(&self) -> Vec<[u8; 16]> {
            self.asked.lock().unwrap().iter().map(|a| a.0).collect()
        }
    }

    #[async_trait::async_trait]
    impl JoinPort for Port {
        async fn held_channels(&self, read_lists: bool) -> BTreeSet<[u8; 16]> {
            if read_lists {
                *self.lists_read.lock().unwrap() += 1;
            }
            self.held.lock().unwrap().clone()
        }
        async fn target(&self, channel: [u8; 16]) -> Target {
            self.targets
                .lock()
                .unwrap()
                .get(&channel)
                .copied()
                .unwrap_or(Target::Unknown)
        }
        async fn join(&self, channel: [u8; 16], _target: Target) -> Joined {
            self.asked
                .lock()
                .unwrap()
                .push((channel, tokio::time::Instant::now()));
            let mut answers = self.answers.lock().unwrap();
            let answer = answers
                .get_mut(&channel)
                .filter(|a| !a.is_empty())
                .map_or(Joined::Joined, |a| a.remove(0));
            if answer == Joined::Joined {
                self.held.lock().unwrap().insert(channel);
            }
            answer
        }
        fn joining(&self, left: u32) {
            self.left.lock().unwrap().push(left);
        }
    }

    const DM_OLD: [u8; 16] = [1; 16];
    const DM_NEW: [u8; 16] = [2; 16];
    const TEXT_OLD: [u8; 16] = [3; 16];
    const TEXT_NEW: [u8; 16] = [4; 16];
    const VOICE: [u8; 16] = [5; 16];
    const HELD: [u8; 16] = [6; 16];

    /// DMs first, then community text channels, each newest first; a held channel, a voice channel and an unknown one
    /// are not joined, and the count still to join goes down to nothing.
    #[tokio::test(start_paused = true)]
    async fn dms_go_first_then_text_channels_newest_first() {
        let port = Port::with(&[
            (DM_OLD, Target::Dm),
            (DM_NEW, Target::Dm),
            (TEXT_OLD, Target::Text),
            (TEXT_NEW, Target::Text),
            (VOICE, Target::NoHistory),
            (HELD, Target::Text),
        ]);
        port.held.lock().unwrap().insert(HELD);
        let mut pass = JoinPass::default();
        pass.note(&[
            (TEXT_NEW, 900),
            (DM_OLD, 100),
            (TEXT_OLD, 300),
            (DM_NEW, 200),
            (VOICE, 999),
            (HELD, 999),
            ([7; 16], 999),
        ]);
        assert!(pass.run(&port).await, "joined some");
        assert_eq!(port.asked(), [DM_NEW, DM_OLD, TEXT_NEW, TEXT_OLD]);
        assert_eq!(port.left.lock().unwrap().last(), Some(&0));
        assert_eq!(port.left.lock().unwrap().first(), Some(&4));
        // A second pass finds nothing more to join; the voice channel was dropped for good.
        assert!(!pass.run(&port).await);
        assert_eq!(port.asked().len(), 4);
    }

    /// One join at a time, [`PAUSE`] apart.
    #[tokio::test(start_paused = true)]
    async fn joins_are_two_seconds_apart() {
        let port = Port::with(&[(DM_NEW, Target::Dm), (TEXT_NEW, Target::Text)]);
        let mut pass = JoinPass::default();
        pass.note(&[(DM_NEW, 2), (TEXT_NEW, 1)]);
        pass.run(&port).await;
        let asked = port.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 2);
        assert!(asked[1].1 - asked[0].1 >= PAUSE, "{asked:?}");
    }

    /// At most [`PER_PASS`] joins a pass, and [`PER_RUN`] a run.
    #[tokio::test(start_paused = true)]
    async fn a_pass_joins_at_most_forty_and_a_run_two_hundred() {
        let channels: Vec<[u8; 16]> = (0..250u32)
            .map(|n| {
                let mut c = [0u8; 16];
                c[..4].copy_from_slice(&n.to_be_bytes());
                c[15] = 0xcc;
                c
            })
            .collect();
        let targets: Vec<([u8; 16], Target)> =
            channels.iter().map(|c| (*c, Target::Text)).collect();
        let port = Port::with(&targets);
        let mut pass = JoinPass::default();
        let waiting: Vec<([u8; 16], u64)> = channels.iter().map(|c| (*c, 1)).collect();
        pass.note(&waiting);
        pass.run(&port).await;
        assert_eq!(port.asked().len(), PER_PASS as usize);
        assert_eq!(
            port.left.lock().unwrap().last(),
            Some(&210),
            "the rest, for the next pass"
        );
        for _ in 0..10 {
            pass.run(&port).await;
        }
        assert_eq!(port.asked().len(), PER_RUN as usize, "the run's cap");
        assert_eq!(
            port.left.lock().unwrap().last(),
            Some(&0),
            "the cap spent: nothing is still to join"
        );
    }

    /// Final review m2: a channel waiting for a backoff, or with no group, is not "still to join": the pass ends at 0
    /// (the restore's Done shows) though the failed one is tried again later; and once no chunk waits any more
    /// ([`JoinPass::clear`]) nothing is, and no pass is due.
    #[tokio::test(start_paused = true)]
    async fn only_channels_joinable_now_are_counted() {
        let port = Port::with(&[(TEXT_NEW, Target::Text), (TEXT_OLD, Target::Text)]);
        port.answer(TEXT_NEW, &[Joined::Failed; 4]);
        port.answer(TEXT_OLD, &[Joined::NoGroup; 4]);
        let mut pass = JoinPass::default();
        pass.note(&[(TEXT_NEW, 2), (TEXT_OLD, 1)]);
        pass.run(&port).await;
        assert_eq!(
            port.left.lock().unwrap().last(),
            Some(&0),
            "nothing joinable now"
        );
        assert_eq!(
            pass.wait(),
            Some(FIRST_BACKOFF),
            "the failed one is tried again"
        );
        pass.clear(&port);
        assert_eq!(port.left.lock().unwrap().last(), Some(&0));
        assert!(!pass.any());
        assert_eq!(pass.wait(), None, "nothing to wait for");
        tokio::time::advance(MAX_BACKOFF).await;
        assert!(!pass.due());
    }

    /// Final review m3: a pass cut at [`PER_PASS`] whose channels were all refused still counts the ones it did not
    /// reach, and its own next pass is due a [`PAUSE`] later, with no group change, and asks them.
    #[tokio::test(start_paused = true)]
    async fn a_pass_cut_at_its_cap_schedules_the_rest() {
        let channels: Vec<[u8; 16]> = (0..45u32)
            .map(|n| {
                let mut c = [0u8; 16];
                c[..4].copy_from_slice(&n.to_be_bytes());
                c[15] = 0xdd;
                c
            })
            .collect();
        let targets: Vec<([u8; 16], Target)> =
            channels.iter().map(|c| (*c, Target::Text)).collect();
        let port = Port::with(&targets);
        for c in &channels[..40] {
            port.answer(*c, &[Joined::Dropped]);
        }
        let mut pass = JoinPass::default();
        let waiting: Vec<([u8; 16], u64)> = channels
            .iter()
            .enumerate()
            .map(|(i, c)| (*c, 1_000 - i as u64))
            .collect();
        pass.note(&waiting);
        assert!(!pass.run(&port).await, "all refused");
        assert_eq!(port.asked().len(), 40);
        assert_eq!(
            port.left.lock().unwrap().last(),
            Some(&5),
            "five not reached"
        );
        assert!(!pass.due());
        assert_eq!(pass.wait(), Some(PAUSE));
        tokio::time::advance(PAUSE).await;
        assert!(pass.due(), "its own next pass");
        assert!(pass.run(&port).await);
        assert_eq!(port.asked()[40..], channels[40..]);
        assert_eq!(port.left.lock().unwrap().last(), Some(&0));
        assert!(!pass.any());
    }

    /// A `429` is obeyed for its `retry_after_ms`, then the same channel is joined; a refusal drops a channel for good;
    /// a channel with no group is skipped (nothing registered) and tried at a later pass.
    #[tokio::test(start_paused = true)]
    async fn a_429_is_waited_out_a_refusal_drops_and_no_group_waits() {
        let port = Port::with(&[
            (DM_NEW, Target::Dm),
            (TEXT_NEW, Target::Text),
            (TEXT_OLD, Target::Text),
        ]);
        let wait = Duration::from_secs(7);
        port.answer(DM_NEW, &[Joined::RetryAfter(wait)]);
        port.answer(TEXT_NEW, &[Joined::Dropped]);
        port.answer(TEXT_OLD, &[Joined::NoGroup]);
        let mut pass = JoinPass::default();
        pass.note(&[(DM_NEW, 3), (TEXT_NEW, 2), (TEXT_OLD, 1)]);
        pass.run(&port).await;
        let asked = port.asked.lock().unwrap().clone();
        assert_eq!(
            asked.iter().map(|a| a.0).collect::<Vec<_>>(),
            [DM_NEW, DM_NEW, TEXT_NEW, TEXT_OLD]
        );
        assert!(asked[1].1 - asked[0].1 >= wait, "the 429 was obeyed");
        assert!(port.held.lock().unwrap().contains(&DM_NEW));
        // The dropped channel is never asked again; the one with no group is, and now joins.
        pass.note(&[(TEXT_NEW, 5)]);
        assert!(pass.run(&port).await);
        assert_eq!(port.asked()[4..], [TEXT_OLD]);
        assert!(!pass.any(), "nothing waits");
    }

    /// I1: what cannot be joined now (not known, no group) is never polled: no pass is due, nothing is waited for, and
    /// the DM list is read once a run, however many passes run.
    #[tokio::test(start_paused = true)]
    async fn what_cannot_be_joined_now_is_not_polled() {
        let port = Port::with(&[(TEXT_NEW, Target::Text)]);
        port.answer(TEXT_NEW, &[Joined::NoGroup, Joined::NoGroup]);
        let mut pass = JoinPass::default();
        pass.note(&[(TEXT_NEW, 1), ([7; 16], 2)]);
        pass.run(&port).await;
        assert!(!pass.due());
        assert_eq!(pass.wait(), None, "nothing to wait for");
        tokio::time::advance(MAX_BACKOFF).await;
        assert!(!pass.due());
        pass.run(&port).await;
        assert_eq!(
            *port.lists_read.lock().unwrap(),
            1,
            "the DM list once a run"
        );
    }

    /// I1: a failed join is tried again outside a round of imports only after a backoff that doubles, up to
    /// [`MAX_BACKOFF`].
    #[tokio::test(start_paused = true)]
    async fn a_failed_join_is_tried_again_after_a_growing_wait() {
        let port = Port::with(&[(TEXT_NEW, Target::Text)]);
        port.answer(TEXT_NEW, &[Joined::Failed; 12]);
        let mut pass = JoinPass::default();
        pass.note(&[(TEXT_NEW, 1)]);
        let mut waits = Vec::new();
        for _ in 0..8 {
            pass.run(&port).await;
            assert!(!pass.due(), "not at once");
            let wait = pass.wait().expect("a failure waits");
            waits.push(wait);
            tokio::time::advance(wait).await;
            assert!(pass.due());
        }
        assert_eq!(waits[0], FIRST_BACKOFF);
        assert_eq!(waits[1], FIRST_BACKOFF * 2);
        assert_eq!(*waits.last().unwrap(), MAX_BACKOFF);
    }

    /// I2: a channel whose join failed before is asked after the channels not asked yet, even the older ones.
    #[tokio::test(start_paused = true)]
    async fn a_channel_that_failed_before_is_asked_last() {
        let port = Port::with(&[(TEXT_NEW, Target::Text), (TEXT_OLD, Target::Text)]);
        port.answer(TEXT_NEW, &[Joined::Failed]);
        port.answer(TEXT_OLD, &[Joined::NoGroup, Joined::NoGroup]);
        let mut pass = JoinPass::default();
        pass.note(&[(TEXT_NEW, 9), (TEXT_OLD, 1)]);
        pass.run(&port).await;
        assert_eq!(port.asked(), [TEXT_NEW, TEXT_OLD]);
        pass.run(&port).await;
        assert_eq!(port.asked()[2..], [TEXT_OLD, TEXT_NEW]);
    }

    /// M4: a `429` asking for longer than [`MAX_RETRY_WAIT`] ends the pass at once; the channel is tried again later.
    #[tokio::test(start_paused = true)]
    async fn a_long_429_ends_the_pass() {
        let port = Port::with(&[(DM_NEW, Target::Dm), (TEXT_NEW, Target::Text)]);
        port.answer(DM_NEW, &[Joined::RetryAfter(Duration::from_secs(1 << 40))]);
        let mut pass = JoinPass::default();
        pass.note(&[(DM_NEW, 2), (TEXT_NEW, 1)]);
        let started = tokio::time::Instant::now();
        pass.run(&port).await;
        assert!(started.elapsed() < MAX_RETRY_WAIT, "not parked");
        assert_eq!(port.asked(), [DM_NEW]);
        assert_eq!(pass.wait(), Some(FIRST_BACKOFF));
    }

    fn numbered(n: u32, tag: u8) -> Vec<[u8; 16]> {
        (0..n)
            .map(|i| {
                let mut c = [0u8; 16];
                c[..4].copy_from_slice(&i.to_be_bytes());
                c[15] = tag;
                c
            })
            .collect()
    }

    /// Re-review 1: when every channel a cut pass did not reach has failed before, the next pass waits for the
    /// backoff, not [`PAUSE`]: 60 channels that always fail spend their joins over growing waits, not in minutes.
    #[tokio::test(start_paused = true)]
    async fn a_cut_pass_over_failed_channels_waits_for_the_backoff() {
        let channels = numbered(60, 0xe1);
        let targets: Vec<([u8; 16], Target)> =
            channels.iter().map(|c| (*c, Target::Text)).collect();
        let port = Port::with(&targets);
        for c in &channels {
            port.answer(*c, &[Joined::Failed; 10]);
        }
        let mut pass = JoinPass::default();
        let waiting: Vec<([u8; 16], u64)> = channels.iter().map(|c| (*c, 1)).collect();
        pass.note(&waiting);
        pass.run(&port).await;
        assert_eq!(
            pass.wait(),
            Some(PAUSE),
            "20 never asked: their own next pass"
        );
        tokio::time::advance(PAUSE).await;
        pass.run(&port).await;
        assert_eq!(port.asked().len(), 80);
        assert_eq!(
            pass.wait(),
            Some(FIRST_BACKOFF),
            "every channel left has failed: the backoff, not 2 s"
        );
        assert_eq!(
            port.left.lock().unwrap().last(),
            Some(&0),
            "none joinable now"
        );
        tokio::time::advance(FIRST_BACKOFF).await;
        pass.run(&port).await;
        assert_eq!(pass.wait(), Some(FIRST_BACKOFF * 2), "and it grows");
        assert_eq!(port.asked().len(), 120);
    }

    /// Re-review 1: channels that failed before go after every channel not asked yet, DMs and text channels alike:
    /// 45 failing DMs do not starve 5 text channels never asked.
    #[tokio::test(start_paused = true)]
    async fn failed_dms_do_not_starve_fresh_text_channels() {
        let dms = numbered(45, 0xe2);
        let texts = numbered(5, 0xe3);
        let mut targets: Vec<([u8; 16], Target)> = dms.iter().map(|c| (*c, Target::Dm)).collect();
        targets.extend(texts.iter().map(|c| (*c, Target::Text)));
        let port = Port::with(&targets);
        for c in &dms {
            port.answer(*c, &[Joined::Failed; 10]);
        }
        let mut pass = JoinPass::default();
        let waiting: Vec<([u8; 16], u64)> = dms.iter().map(|c| (*c, 9)).collect();
        pass.note(&waiting);
        // Every DM is asked, and fails.
        pass.run(&port).await;
        tokio::time::advance(PAUSE).await;
        pass.run(&port).await;
        let before = port.asked().len();
        assert!(before >= 45);
        let texts_waiting: Vec<([u8; 16], u64)> = texts.iter().map(|c| (*c, 1)).collect();
        pass.note(&texts_waiting);
        tokio::time::advance(MAX_BACKOFF).await;
        pass.run(&port).await;
        let this_pass = port.asked()[before..].to_vec();
        assert_eq!(
            this_pass[..5],
            texts[..],
            "the never-asked text channels go first"
        );
    }
}
