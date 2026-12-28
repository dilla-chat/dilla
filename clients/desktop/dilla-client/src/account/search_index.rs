//! When the search index is filled anew ([`dilla_core::client::ClientCore::refill_search_step`]), which takes the words of
//! deleted messages out of it: at the first ready of each start, then at most once an hour, when nobody uses the app. A
//! person who never pauses for so long gets it after two hours. It rests while a restore or shared history is taken in,
//! whose messages it would only have to write twice.

use std::sync::{Mutex, Weak};
use std::time::Duration;

use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::{Ongoing, STEP_PAUSE, Upkeep, lock};
use crate::sync::api::try_core;

const HOUR: Duration = Duration::from_secs(60 * 60);
/// So long without input is a pause.
const IDLE: Duration = Duration::from_secs(2 * 60);
/// How often it looks whether the time has come, or whether an import has ended.
const LOOK: Duration = Duration::from_secs(60);

/// A moment by both clocks. The one of [`Instant`] stands still while the computer sleeps, the wall clock can be set back.
struct Moment(Instant, u64);

impl Moment {
    fn now(upkeep: &Upkeep) -> Self {
        Self(Instant::now(), upkeep.archive_cadence.now())
    }

    /// By the clock that says more.
    fn since(&self, then: &Self) -> Duration {
        let wall = Duration::from_secs(self.1.saturating_sub(then.1));
        (self.0 - then.0).max(wall)
    }
}

/// Whether the index is looked at again, `since` the last time began and with the person `idle` for so long.
fn due(since: Duration, idle: Duration) -> bool {
    since >= 2 * HOUR || since >= HOUR && idle >= IDLE
}

pub(super) struct SearchIndex {
    /// The imports of old messages.
    pub(super) imports: Ongoing,
    /// The last input.
    used: Mutex<Instant>,
    /// Runs as long as the client.
    pub(super) task: Mutex<Option<AbortHandle>>,
}

impl Default for SearchIndex {
    fn default() -> Self {
        Self {
            imports: Ongoing::default(),
            used: Mutex::new(Instant::now()),
            task: Mutex::default(),
        }
    }
}

impl Upkeep {
    /// The person uses the app.
    pub(crate) fn in_use(&self) {
        *lock(&self.search.used) = Instant::now();
    }

    /// The imports that the index waits for.
    pub(crate) fn imports(&self) -> &Ongoing {
        &self.search.imports
    }

    /// Keeps the index free of the words of deleted messages from now on. A step that fails is tried again when the index is
    /// due the next time.
    pub(super) fn keep_search_index(&self) {
        let mut task = lock(&self.search.task);
        if !self.leaving() && task.as_ref().is_none_or(AbortHandle::is_finished) {
            *task = Some(self.runtime.spawn(keep(self.me.clone())).abort_handle());
        }
    }
}

/// The upkeep is held only for a step: a client that is closed is not kept.
async fn keep(me: Weak<Upkeep>) {
    let staying = || me.upgrade().filter(|upkeep| !upkeep.leaving());
    loop {
        let Some(began) = staying().map(|upkeep| Moment::now(&upkeep)) else {
            return;
        };
        loop {
            let Some(upkeep) = staying() else {
                return;
            };
            let pause = if upkeep.search.imports.any() {
                LOOK
            } else {
                match try_core(&upkeep.core, |c| c.refill_search_step()).await {
                    Ok(Ok(true)) => STEP_PAUSE,
                    Ok(Ok(false)) => break,
                    Ok(Err(e)) => {
                        log::warn!("search: the index was not filled anew ({})", e.code);
                        break;
                    }
                    Err(_) => return,
                }
            };
            drop(upkeep);
            tokio::time::sleep(pause).await;
        }
        loop {
            tokio::time::sleep(LOOK).await;
            let Some(upkeep) = staying() else {
                return;
            };
            let idle = lock(&upkeep.search.used).elapsed();
            if due(Moment::now(&upkeep).since(&began), idle) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Older;
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    /// A message goes as it does in an older version, which leaves its word in the index.
    fn delete_another(o: &Older) {
        o.sql(
            "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0);
             INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
               VALUES(zeroblob(16),9,zeroblob(16),zeroblob(16),'lantern',' lantern');
             DELETE FROM app_search_rows WHERE seq=9;",
        );
        assert!(o.word());
    }

    #[test]
    fn it_is_due_in_a_pause_after_an_hour_and_without_one_after_two() {
        for (since, idle, is) in [
            (59, 59, false),
            (60, 1, false),
            (60, 2, true),
            (119, 0, false),
            (120, 0, true),
        ] {
            assert_eq!(due(since * MINUTE, idle * MINUTE), is, "{since} {idle}");
        }
    }

    /// The words that went since the start go an hour later, when the person is away.
    #[tokio::test(start_paused = true)]
    async fn the_index_is_filled_again_in_a_pause_an_hour_later() {
        let o = Older::new();
        o.upkeep.keep_search_index();
        tokio::time::sleep(MINUTE / 2).await;
        assert!(!o.word(), "the first ready does it at once");
        delete_another(&o);
        // A later ready changes nothing.
        o.upkeep.keep_search_index();
        tokio::time::sleep(58 * MINUTE).await;
        assert!(o.word(), "at most once an hour");
        tokio::time::sleep(3 * MINUTE).await;
        assert!(!o.word());
    }

    #[tokio::test(start_paused = true)]
    async fn a_person_who_never_pauses_gets_it_after_two_hours() {
        let o = Older::new();
        o.upkeep.keep_search_index();
        tokio::time::sleep(MINUTE / 2).await;
        delete_another(&o);
        for minute in 1..=122 {
            o.upkeep.in_use();
            tokio::time::sleep(MINUTE).await;
            assert!(o.word() || minute >= 119, "{minute}");
        }
        assert!(!o.word());
    }

    /// A computer that sleeps for most of the day: the hours in which it slept count, and the clock is set back in between.
    /// The words go soon after it wakes up, but not at every look.
    #[tokio::test(start_paused = true)]
    async fn the_time_in_which_the_computer_slept_counts() {
        let o = Older::new();
        let clock = &o.upkeep.archive_cadence;
        let day = 24 * 60 * 60;
        clock.set_now(40 * day);
        o.upkeep.keep_search_index();
        tokio::time::sleep(MINUTE / 2).await;
        delete_another(&o);
        clock.set_now(41 * day);
        tokio::time::sleep(2 * MINUTE).await;
        assert!(!o.word(), "after a night");
        delete_another(&o);
        clock.set_now(3 * day);
        tokio::time::sleep(30 * MINUTE).await;
        assert!(o.word(), "a clock that was set back does not make it due");
        tokio::time::sleep(33 * MINUTE).await;
        assert!(!o.word(), "nor keep it from being due");
        delete_another(&o);
        tokio::time::sleep(30 * MINUTE).await;
        assert!(o.word(), "at most once an hour");
        clock.set_now(4 * day);
        tokio::time::sleep(2 * MINUTE).await;
        assert!(!o.word());
    }

    /// Nothing is done while an import runs, and it goes on when the last one ends.
    #[tokio::test(start_paused = true)]
    async fn the_index_waits_for_an_import() {
        let o = Older::new();
        let imports = [o.upkeep.imports().begin(), o.upkeep.imports().begin()];
        o.upkeep.keep_search_index();
        for import in imports {
            tokio::time::sleep(5 * MINUTE).await;
            assert!(o.word());
            drop(import);
        }
        tokio::time::sleep(2 * MINUTE).await;
        assert!(!o.word());
    }
}
