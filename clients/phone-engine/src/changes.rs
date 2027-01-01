//! Waiting for the client's next state (`PhoneClient::next_change`), apart from reading the last one.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_client::state::AppState;
use tokio::sync::watch;

use crate::engine::lock;
use crate::{EngineError, refused};

/// The longest wait `next` allows: a loop that asks for more waits this long and asks again.
pub(crate) const LONGEST_WAIT_MS: u64 = 60_000;

/// The speaking rings reach the loop at most five times a second (SURFACE.md, "Voice, v1"): an answer that carries a
/// change of who speaks comes at least this long after the last one that did.
#[cfg(feature = "voice")]
pub(crate) const SPEAKING_EVERY: Duration = Duration::from_millis(200);

pub(crate) struct Changes {
    states: Mutex<watch::Receiver<Arc<AppState>>>,
    /// The engine's own changes (a page's `open` or `load_earlier`), which the client's state does not carry.
    pokes: watch::Sender<()>,
    poked: Mutex<watch::Receiver<()>>,
    count: Mutex<u64>,
    /// When the last answer that carried a change of who speaks was given, and who spoke then.
    #[cfg(feature = "voice")]
    spoke: Mutex<(
        Option<std::time::Instant>,
        std::collections::BTreeSet<dilla_client::state::DeviceId>,
    )>,
}

impl Changes {
    pub(crate) fn new(states: watch::Receiver<Arc<AppState>>) -> Self {
        let (pokes, poked) = watch::channel(());
        Self {
            states: Mutex::new(states),
            pokes,
            poked: Mutex::new(poked),
            count: Mutex::new(0),
            #[cfg(feature = "voice")]
            spoke: Mutex::new((None, std::collections::BTreeSet::new())),
        }
    }

    /// Something of the engine's own changed: the loop answers as for a new state.
    pub(crate) fn poke(&self) {
        self.pokes.send_replace(());
    }

    /// The newest state.
    pub(crate) fn latest(&self) -> Arc<AppState> {
        lock(&self.states).borrow().clone()
    }

    /// A number when something changed since the last answer, `None` after `wait_ms` (at most a minute) without a change,
    /// `E_STOPPED` once the client is gone. It waits on a copy of the receiver, so the reads never wait for it.
    pub(crate) fn next(
        &self,
        waits: &tokio::runtime::Runtime,
        wait_ms: u64,
    ) -> Result<Option<u64>, EngineError> {
        let mut copy = lock(&self.states).clone();
        let mut poked = lock(&self.poked).clone();
        let wait = Duration::from_millis(wait_ms.min(LONGEST_WAIT_MS));
        let changed = async {
            tokio::select! {
                state = copy.changed() => state.is_ok(),
                // The sender lives as long as `self`: a poke never ends the loop.
                _ = poked.changed() => true,
            }
        };
        match waits.block_on(async { tokio::time::timeout(wait, changed).await }) {
            Err(_) => return Ok(None),
            Ok(false) => return Err(refused("E_STOPPED")),
            Ok(true) => {}
        }
        // Who speaks changed: not sooner than SPEAKING_EVERY after the last such answer (what changes meanwhile is in it).
        #[cfg(feature = "voice")]
        {
            let speaking = copy.borrow().voice.speaking.clone();
            let mut spoke = lock(&self.spoke);
            if speaking != spoke.1 {
                if let Some(at) = spoke.0 {
                    let since = at.elapsed();
                    if since < SPEAKING_EVERY {
                        let rest = SPEAKING_EVERY - since;
                        drop(spoke);
                        waits.block_on(async move { tokio::time::sleep(rest).await });
                        spoke = lock(&self.spoke);
                    }
                }
                *spoke = (
                    Some(std::time::Instant::now()),
                    copy.borrow().voice.speaking.clone(),
                );
            }
        }
        // What this answer saw is seen, of both: the next asks for what comes after it, and the reads see both.
        copy.borrow_and_update();
        poked.borrow_and_update();
        *lock(&self.states) = copy;
        *lock(&self.poked) = poked;
        let mut n = lock(&self.count);
        *n += 1;
        Ok(Some(*n))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn world() -> (
        watch::Sender<Arc<AppState>>,
        Arc<Changes>,
        tokio::runtime::Runtime,
    ) {
        let (tx, rx) = watch::channel(Arc::new(AppState::default()));
        (
            tx,
            Arc::new(Changes::new(rx)),
            crate::engine::runtime().unwrap(),
        )
    }

    #[test]
    fn a_read_answers_at_once_while_the_loop_waits() {
        let (_tx, changes, waits) = world();
        let waiting = changes.clone();
        let loop_ = std::thread::spawn(move || waiting.next(&waits, 3_000));
        std::thread::sleep(Duration::from_millis(100));
        let begun = Instant::now();
        changes.latest();
        assert!(
            begun.elapsed() < Duration::from_millis(500),
            "a read waited {:?}",
            begun.elapsed()
        );
        assert_eq!(loop_.join().unwrap(), Ok(None));
    }

    #[test]
    fn a_change_is_answered_once_and_counted() {
        let (tx, changes, waits) = world();
        tx.send_modify(|s| Arc::make_mut(s).communities_loaded = true);
        assert_eq!(changes.next(&waits, 1_000), Ok(Some(1)));
        assert_eq!(changes.next(&waits, 50), Ok(None));
        assert!(changes.latest().communities_loaded);
    }

    #[test]
    fn a_wait_of_any_length_is_capped_and_ends_with_the_change() {
        let (tx, changes, waits) = world();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            tx.send_modify(|s| Arc::make_mut(s).communities_loaded = true);
            tx
        });
        assert_eq!(changes.next(&waits, u64::MAX), Ok(Some(1)));
        drop(sender.join());
    }

    #[test]
    fn the_engines_own_change_is_answered_too() {
        let (_tx, changes, waits) = world();
        let poker = changes.clone();
        let poke = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            poker.poke();
        });
        assert_eq!(changes.next(&waits, 3_000), Ok(Some(1)));
        poke.join().unwrap();
        assert_eq!(changes.next(&waits, 50), Ok(None));
        // A poke before the loop asks is not lost.
        changes.poke();
        assert_eq!(changes.next(&waits, 50), Ok(Some(2)));
    }

    #[test]
    fn after_the_client_is_gone_the_loop_is_told_so() {
        let (tx, changes, waits) = world();
        drop(tx);
        assert_eq!(changes.next(&waits, 1_000), Err(refused("E_STOPPED")));
    }

    /// SURFACE.md, "Voice, v1": a ring that flickers reaches the loop at most five times a second.
    #[cfg(feature = "voice")]
    #[test]
    fn the_speaking_rings_reach_the_loop_at_most_five_times_a_second() {
        use dilla_client::state::DeviceId;
        let (tx, changes, waits) = world();
        let flicker = std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_millis(1_000);
            let mut on = false;
            while Instant::now() < end {
                on = !on;
                tx.send_modify(|s| {
                    let speaking = &mut Arc::make_mut(s).voice.speaking;
                    if on {
                        speaking.insert(DeviceId([7; 16]));
                    } else {
                        speaking.clear();
                    }
                });
                std::thread::sleep(Duration::from_millis(10));
            }
            tx
        });
        let end = Instant::now() + Duration::from_millis(1_000);
        let mut answers = 0;
        while Instant::now() < end {
            if changes.next(&waits, 100).unwrap().is_some() {
                answers += 1;
            }
        }
        drop(flicker.join());
        assert!(answers <= 6, "{answers} answers in a second");
        assert!(answers >= 3, "the rings still reach the loop: {answers}");
    }
}
