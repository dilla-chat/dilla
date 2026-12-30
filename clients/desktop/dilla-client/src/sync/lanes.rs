//! group-queue.ts `SerialQueues`: one FIFO lane per key (`g:<group>`, the welcome lane `w`, `c:<channel>`, `s:<channel>`), so every
//! apply, catch-up, commit and send of a group runs one at a time and in the order it was asked for; `coalesce` drops a
//! job whose tag already waits (not yet started) in its lane. A job's place is taken when it is asked for (as TS chains
//! onto the lane's tail synchronously), not when its task first runs.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;

#[derive(Default)]
struct Lane {
    busy: bool,
    waiters: VecDeque<oneshot::Sender<()>>,
    /// Tags of coalesced jobs queued and not yet started.
    tags: HashSet<&'static str>,
    /// Jobs queued or running.
    count: usize,
}

#[derive(Default)]
pub struct Lanes {
    lanes: Mutex<HashMap<String, Lane>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A job's place on its lane, from the moment it is taken ([`Lanes::queue`]): it waits for its turn, then has it.
/// Dropped with the turn, however the job ended, it hands the lane to the next job in order. That includes a job dropped
/// after the turn was given to it and before it ran again: nobody else knows of that turn, and the lane would stay busy
/// for good. Dropped before, it is passed over by the job that hands the lane on.
pub(crate) struct Place<L: Deref<Target = Lanes>> {
    lanes: L,
    key: String,
    tag: Option<&'static str>,
    /// Resolves when the turn comes; `None` once this place has it.
    waits: Option<oneshot::Receiver<()>>,
}

impl<L: Deref<Target = Lanes>> Place<L> {
    /// Waits for the turn. Its tag is free from then on: the job starts.
    pub(crate) async fn turn(&mut self) {
        if let Some(rx) = &mut self.waits {
            let _ = rx.await;
            self.waits = None;
        }
        self.untag();
    }

    fn untag(&mut self) {
        if let Some(tag) = self.tag.take()
            && let Some(lane) = lock(&self.lanes.lanes).get_mut(&self.key)
        {
            lane.tags.remove(tag);
        }
    }
}

impl<L: Deref<Target = Lanes>> Drop for Place<L> {
    fn drop(&mut self) {
        self.untag();
        if let Some(rx) = &mut self.waits {
            // Closed first: from here on the job ahead passes this place over, unless it gave it the turn already.
            rx.close();
            if rx.try_recv().is_err() {
                return;
            }
        }
        let mut lanes = lock(&self.lanes.lanes);
        let Some(lane) = lanes.get_mut(&self.key) else {
            return;
        };
        lane.count -= 1;
        loop {
            match lane.waiters.pop_front() {
                // A waiter that is gone (its task was dropped) gives its place to the next.
                Some(next) => {
                    if next.send(()).is_ok() {
                        break;
                    }
                    lane.count -= 1;
                }
                None => {
                    lane.busy = false;
                    break;
                }
            }
        }
        if lane.count == 0 {
            lanes.remove(&self.key);
        }
    }
}

impl Lanes {
    /// Takes a place on `key` now; `None` when a job with `tag` waits there already.
    fn queue<L>(this: L, key: &str, tag: Option<&'static str>) -> Option<Place<L>>
    where
        L: Deref<Target = Lanes>,
    {
        let mut lanes = lock(&this.lanes);
        let lane = lanes.entry(key.to_owned()).or_default();
        if let Some(tag) = tag
            && !lane.tags.insert(tag)
        {
            return None;
        }
        lane.count += 1;
        let waits = if lane.busy {
            let (tx, rx) = oneshot::channel();
            lane.waiters.push_back(tx);
            Some(rx)
        } else {
            lane.busy = true;
            None
        };
        drop(lanes);
        Some(Place {
            lanes: this,
            key: key.to_owned(),
            tag,
            waits,
        })
    }

    /// Takes a place on `key` now, for a job that prepares before its turn and beside the others. Nobody behind it has a
    /// turn before it is dropped.
    pub(crate) fn place(self: &Arc<Self>, key: &str) -> Option<Place<Arc<Self>>> {
        Self::queue(Arc::clone(self), key, None)
    }

    /// How many jobs are queued or running on `key` (a test waits for a job to take its place).
    #[cfg(test)]
    pub(crate) fn queued(&self, key: &str) -> usize {
        lock(&self.lanes).get(key).map_or(0, |l| l.count)
    }

    /// Runs `job` after every job queued on `key` before it. A job must never wait on its own lane (it would wait for
    /// itself), as in TS.
    pub async fn run<T>(&self, key: &str, job: impl Future<Output = T>) -> T {
        // With no tag there is always a place.
        let mut place = Self::queue(self, key, None);
        if let Some(place) = &mut place {
            place.turn().await;
        }
        let out = job.await;
        drop(place);
        out
    }

    /// Queues `job` on `key` unless a job with `tag` is already queued there and has not started; answers whether it
    /// was queued. The job runs on its own task.
    pub fn coalesce<F>(self: &Arc<Self>, key: &str, tag: &'static str, job: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.queue_job(key, Some(tag), job)
    }

    /// Queues `job` on `key` now (its place is taken before this returns) and runs it on its own task: how a frame
    /// handler hands work to a group's lane without waiting for it.
    pub fn spawn<F>(self: &Arc<Self>, key: &str, job: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.queue_job(key, None, job);
    }

    fn queue_job<F>(self: &Arc<Self>, key: &str, tag: Option<&'static str>, job: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let Some(mut place) = Self::queue(Arc::clone(self), key, tag) else {
            return false;
        };
        tokio::spawn(async move {
            place.turn().await;
            job.await;
            drop(place);
        });
        true
    }

    /// Whether nothing is queued or running on `key`.
    pub fn idle(&self, key: &str) -> bool {
        !lock(&self.lanes).contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn one_job_at_a_time_in_order_and_coalesced() {
        let lanes = Arc::new(Lanes::default());
        let log = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(tokio::sync::Notify::new());
        // A long first job holds the lane; two catch-ups behind it coalesce into one; a run after them waits its turn.
        let (l, g) = (log.clone(), gate.clone());
        assert!(lanes.coalesce("g:1", "first", async move {
            g.notified().await;
            lock(&l).push("first");
        }));
        let l = log.clone();
        assert!(lanes.coalesce("g:1", "catch-up", async move { lock(&l).push("catch-up") }));
        let l = log.clone();
        assert!(!lanes.coalesce("g:1", "catch-up", async move { lock(&l).push("twice") }));
        let l = log.clone();
        let other = lanes.clone();
        let run =
            tokio::spawn(
                async move { other.run("g:1", async move { lock(&l).push("run") }).await },
            );
        // Another lane is not held up.
        lanes.run("g:2", async {}).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(lock(&log).is_empty());
        gate.notify_one();
        run.await.unwrap();
        assert_eq!(*lock(&log), ["first", "catch-up", "run"]);
        assert!(lanes.idle("g:1") && lanes.idle("g:2"));
    }

    /// Whether a job on `key` still gets its turn.
    async fn goes_on(lanes: &Lanes, key: &str) -> bool {
        tokio::time::timeout(Duration::from_secs(5), lanes.run(key, async {}))
            .await
            .is_ok()
            && lanes.idle(key)
    }

    /// Polls `job` once: it takes its place, and waits.
    async fn waits(job: &mut (impl Future<Output = ()> + Unpin)) {
        assert!(futures_util::poll!(job).is_pending());
    }

    /// A caller dropped after the job ahead gave it the turn, and before it was polled again, hands the turn on; one
    /// dropped earlier is passed over.
    #[tokio::test]
    async fn a_caller_dropped_at_its_turn_does_not_hold_the_lane() {
        for (dropped_before, one_behind) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let lanes = Lanes::default();
            let gate = tokio::sync::Notify::new();
            let mut ahead = Box::pin(lanes.run("g:1", gate.notified()));
            waits(&mut ahead).await;
            let mut dropped = Box::pin(lanes.run("g:1", async { panic!("it is gone") }));
            waits(&mut dropped).await;
            let mut behind = Box::pin(lanes.run("g:1", async {}));
            if one_behind {
                waits(&mut behind).await;
            }
            if dropped_before {
                drop(dropped);
                gate.notify_one();
                ahead.await;
            } else {
                gate.notify_one();
                ahead.await;
                drop(dropped);
            }
            if one_behind {
                tokio::time::timeout(Duration::from_secs(5), behind)
                    .await
                    .expect("the job behind has its turn");
            } else {
                drop(behind);
            }
            assert!(goes_on(&lanes, "g:1").await);
        }
    }

    /// As it happens in the app: the turn and the reason to stop waiting come together, in either order.
    #[tokio::test]
    async fn a_lane_goes_on_however_a_wait_and_its_end_meet() {
        for round in 0..200 {
            let lanes = Arc::new(Lanes::default());
            let gate = Arc::new(tokio::sync::Notify::new());
            let (left, gone) = oneshot::channel::<()>();
            let (l, g) = (lanes.clone(), gate.clone());
            let ahead = tokio::spawn(async move {
                l.run("g:1", g.notified()).await;
                // The turn is given; the job behind has not run since.
                let _ = left.send(());
            });
            while lanes.queued("g:1") < 1 {
                tokio::task::yield_now().await;
            }
            let l = lanes.clone();
            let waiting = tokio::spawn(async move {
                tokio::select! {
                    () = l.run("g:1", async {}) => {}
                    _ = gone => {}
                }
            });
            while lanes.queued("g:1") < 2 {
                tokio::task::yield_now().await;
            }
            gate.notify_one();
            ahead.await.unwrap();
            waiting.await.unwrap();
            assert!(goes_on(&lanes, "g:1").await, "round {round}");
        }
    }

    /// A job that panics or is dropped while it runs gives its turn back too, and a waiting one that was queued with a
    /// tag leaves no tag behind.
    #[tokio::test]
    async fn a_lane_goes_on_after_a_job_that_did_not_end() {
        let lanes = Arc::new(Lanes::default());
        let l = lanes.clone();
        let panicked = tokio::spawn(async move { l.run("g:1", async { panic!("a job") }).await });
        assert!(panicked.await.is_err());
        assert!(goes_on(&lanes, "g:1").await);
        lanes.spawn("g:1", async { panic!("a job of its own") });
        assert!(goes_on(&lanes, "g:1").await);
        let mut running = Box::pin(lanes.run("g:1", std::future::pending::<()>()));
        waits(&mut running).await;
        drop(running);
        assert!(goes_on(&lanes, "g:1").await);
        assert!(lanes.coalesce("g:1", "catch-up", async { panic!("a tagged job") }));
        assert!(goes_on(&lanes, "g:1").await);
        assert!(lanes.coalesce("g:1", "catch-up", async {}));
        assert!(goes_on(&lanes, "g:1").await);
    }
}
