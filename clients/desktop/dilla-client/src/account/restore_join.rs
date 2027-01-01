//! The join pass of a restore (protocol/06 § Restore, "Joining for waiting entries"): after each round of imports, a
//! device that restored joins the channels whose entries wait for a group, the channels the `waiting` of its import
//! results name, less those it holds a group for. It joins no other channel.
//!
//! - **Order:** DMs and group DMs first, then community text channels, each by the newest `recv_ts` its waiting entries
//!   carry, newest first.
//! - **Existing groups only:** a channel is joined through the group the instance already names for it
//!   ([`Joined::NoGroup`] when it names none: the channel is skipped, and waits until the user opens it). Nothing here
//!   registers a group.
//! - **History channels only:** a voice channel (any channel with no timeline) is dropped for good, and so is a channel
//!   whose join is refused because the user may no longer read it ([`Joined::Dropped`]: `403`, `E_NOT_MEMBER`, or a
//!   channel that is gone).
//! - **Caps:** one join at a time (each on the channel's lane, the engine's), a [`PAUSE`] between two joins, at most
//!   [`PER_PASS`] joins a pass and [`PER_RUN`] a restore run (a sign-in; a restart of the app starts a run again), and a
//!   `429` is obeyed for its `retry_after_ms` (at most [`RETRIES`] times a channel a pass).
//!
//! How many channels are still to join is told to the port after every step ([`JoinPort::joining`]): the phone
//! engine's restore line reads it. Nothing here logs a channel, a group or a count of who is where: only codes.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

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

/// What a waiting entry's channel is to this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A DM or a group DM of this account.
    Dm,
    /// A community text channel (one with a timeline).
    Text,
    /// A community channel with no timeline (voice, a category): dropped for good.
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
    /// The user may not read the channel (any more), or it is gone: dropped for good.
    Dropped,
    /// `429`: tried again after this long.
    RetryAfter(Duration),
    /// Any other failure: tried again at the next pass.
    Failed,
}

/// What the join pass needs of the client.
#[async_trait::async_trait]
pub trait JoinPort: Send + Sync {
    /// The channels this device holds a text group for.
    async fn held_channels(&self) -> BTreeSet<[u8; 16]> {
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
#[derive(Debug, Default)]
pub struct JoinPass {
    /// Each channel waiting entries name, with the newest `recv_ts` among them.
    waiting: BTreeMap<[u8; 16], u64>,
    /// Channels dropped for good.
    dropped: BTreeSet<[u8; 16]>,
    /// Joins asked of the instance in this run.
    asked: u32,
}

impl JoinPass {
    /// An import result's `waiting` (`[[channel_id, newest recv_ts]…]`).
    pub fn note(&mut self, waiting: &[([u8; 16], u64)]) {
        for (channel, newest) in waiting {
            let at = self.waiting.entry(*channel).or_insert(*newest);
            *at = (*at).max(*newest);
        }
    }

    /// Whether any channel waits to be joined.
    pub fn any(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// One pass (see the module documentation). Answers whether a channel was joined (its waiting chunks are then
    /// imported again).
    pub async fn run(&mut self, port: &dyn JoinPort) -> bool {
        if self.waiting.is_empty() {
            return false;
        }
        let held = port.held_channels().await;
        let mut dms = Vec::new();
        let mut texts = Vec::new();
        for (&channel, &newest) in &self.waiting {
            if held.contains(&channel) || self.dropped.contains(&channel) {
                continue;
            }
            match port.target(channel).await {
                Target::Dm => dms.push((newest, channel)),
                Target::Text => texts.push((newest, channel)),
                Target::NoHistory => {
                    self.dropped.insert(channel);
                }
                // The structure or the DM list may not name it yet: a later pass looks again.
                Target::Unknown => {}
            }
        }
        let (dropped, held_now) = (&self.dropped, &held);
        self.waiting
            .retain(|c, _| !dropped.contains(c) && !held_now.contains(c));
        let newest_first =
            |a: &(u64, [u8; 16]), b: &(u64, [u8; 16])| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
        dms.sort_by(newest_first);
        texts.sort_by(newest_first);
        let order: Vec<(Target, [u8; 16])> = dms
            .into_iter()
            .map(|(_, c)| (Target::Dm, c))
            .chain(texts.into_iter().map(|(_, c)| (Target::Text, c)))
            .collect();
        let mut left = u32::try_from(order.len()).unwrap_or(u32::MAX);
        port.joining(left);
        let (mut asked, mut paused_for, mut joined) = (0u32, false, false);
        for (target, channel) in order {
            if asked >= PER_PASS || self.asked >= PER_RUN {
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
                    Joined::RetryAfter(wait)
                        if tries < RETRIES && asked < PER_PASS && self.asked < PER_RUN =>
                    {
                        tries += 1;
                        log::debug!("restore: a join was rate limited; waited out");
                        tokio::time::sleep(wait).await;
                        paused_for = false;
                    }
                    out => break out,
                }
            };
            match outcome {
                Joined::Joined => {
                    self.waiting.remove(&channel);
                    joined = true;
                    left -= 1;
                }
                Joined::Dropped => {
                    log::info!("restore: a conversation may not be read any more; not joined");
                    self.waiting.remove(&channel);
                    self.dropped.insert(channel);
                    left -= 1;
                }
                // Waits for the user to open it: not counted as still to join.
                Joined::NoGroup => left -= 1,
                // Tried again at a later pass: still to join.
                Joined::Failed | Joined::RetryAfter(_) => {}
            }
            port.joining(left);
        }
        joined
    }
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
        async fn held_channels(&self) -> BTreeSet<[u8; 16]> {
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
        for _ in 0..10 {
            pass.run(&port).await;
        }
        assert_eq!(port.asked().len(), PER_RUN as usize, "the run's cap");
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
}
