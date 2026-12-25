//! A deleted message's files leave the server: the job that carries out this device's queue of purges.
//!
//! Ports: packages/client-core/src/worker/controller.ts (`runPurges`, `purgeOnce`).
//!
//! The core records a purge (`app_purges`) when a deletion of this account's own message is applied: the device's own
//! delete, a moderator's removal, or the instance's deletion. Each row names the message and its files. The job asks the
//! instance to delete its copy of the message, then this account's reference to each file, and only then takes the row
//! off the queue; the instance collects the bytes once no reference is left. An answer that may only mean "not yours to
//! see" is no proof that anything is gone: the row stays until this device can see the channel again.
//!
//! It runs after every ready, over every row, and after a group changed (every applied deletion reports one), over the
//! rows no run failed at since that ready: a refusal is tried again on the next ready, or once this device is back in the
//! row's group, never on every message. A row the instance refuses does not keep the next one waiting. One run at a time.
//! The core is asked between requests, never held across one, and everything runs on the client's runtime.
//!
//! Logs carry counts and a code, nothing that names a message, a file or a channel.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::client::{Client, Inner};
use crate::http::routes as r;
use crate::state::{ChannelId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, HealState, try_core};
use crate::sync::value::{DecodeError, Rows, arr, bin16, bin32, uint};

/// The group state (`GroupRow::state`) of a group this device is an active member of.
const ACTIVE: u8 = 2;

/// The rows a run asks for one after the other; each one after them waits [`PAUSE`] first. The requests share the
/// device's write budget at the instance (a burst of 20, then two a second) with everything the person does, and the
/// first run after an update may find years of deletes.
const AT_ONCE: usize = 8;
const PAUSE: Duration = Duration::from_secs(1);

/// What one run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// Rows carried out and taken off the queue.
    pub done: usize,
    /// Rows still queued: refused, not reached when the run ended early, or of a group this device is not active in.
    pub left: usize,
}

/// A queued purge (`ClientCore::purges`).
struct Row {
    group: [u8; 16],
    seq: u64,
    channel: ChannelId,
    blobs: Vec<[u8; 32]>,
}

fn decode(raw: &[u8]) -> Result<Vec<Row>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 4)?;
            Ok(Row {
                group: bin16(&a[0])?,
                seq: uint(&a[1])?,
                channel: ChannelId(bin16(&a[2])?),
                blobs: a[3]
                    .as_array()
                    .ok_or(DecodeError("not an array"))?
                    .iter()
                    .map(bin32)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect()
}

/// The runs of one client.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    /// Held for the whole of a run: runs never overlap. It guards no data, so nothing but another run waits on it.
    running: tokio::sync::Mutex<()>,
    /// The run asked for and not started yet.
    asked: Mutex<Option<Wish>>,
    /// The rows a run failed at since the last ready, left alone until the next one, or until this device is back in
    /// their group.
    failed: Mutex<HashSet<([u8; 16], u64)>>,
}

/// What a run is asked to go over besides the rows no run failed at.
#[derive(Debug, Default, PartialEq, Eq)]
struct Wish {
    /// Every failed row (a ready).
    all: bool,
    /// The failed rows of the groups this device is back in.
    back_in: HashSet<[u8; 16]>,
}

impl Runs {
    /// Notes that a run is wanted. Answers whether the caller starts it: `false` when one is already waiting to start,
    /// which then covers this wish too.
    fn ask(&self, wish: Wish) -> bool {
        let mut asked = lock(&self.asked);
        let start = asked.is_none();
        let waiting = asked.get_or_insert_default();
        waiting.all |= wish.all;
        waiting.back_in.extend(wish.back_in);
        start
    }

    /// The waiting run starts, after the one before it ended (so that what that one failed at is covered too): a wish
    /// from now on is one more run after it. The rows it is to try again are no longer failed ones.
    fn start(&self) {
        let wish = lock(&self.asked).take().unwrap_or_default();
        lock(&self.failed).retain(|(group, _)| !wish.all && !wish.back_in.contains(group));
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every ready: the whole queue, what failed before included. The first one after an update also carries out the deletes
/// an earlier version recorded and never acted on.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let all = true;
    request(
        inner,
        Wish {
            all,
            ..Wish::default()
        },
    );
}

/// A group changed: a deletion applied in it may have queued a purge.
pub(crate) fn on_group_changed(inner: &Arc<Inner>) {
    request(inner, Wish::default());
}

/// This device is a member of `group` again: what the instance refused it as an outsider is asked for once more.
pub(crate) fn on_back_in(inner: &Arc<Inner>, group: [u8; 16]) {
    request(
        inner,
        Wish {
            back_in: HashSet::from([group]),
            ..Wish::default()
        },
    );
}

fn request(inner: &Arc<Inner>, wish: Wish) {
    if !inner.purges().ask(wish) {
        return;
    }
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if let Some(inner) = weak.upgrade() {
            let _one = inner.purges().running.lock().await;
            inner.purges().start();
            run(&inner).await;
        }
        Ok(())
    }));
}

/// Runs the queue once over every row, after any run in flight, and says what it did.
pub async fn run_once(client: &Client) -> PurgeReport {
    let inner = client.inner();
    let _one = inner.purges().running.lock().await;
    lock(&inner.purges().failed).clear();
    run(inner).await
}

/// Why a row stays queued.
enum Failure {
    /// The instance's answer to this row: the next one may fare better.
    Row(String),
    /// Nothing about this row (no connection, no session, a limit, the instance's or the core's own trouble): the next
    /// one would meet the same.
    Run(String),
    /// The client stops.
    Stopped,
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        match e.status {
            // The account owes its second factor: every request is refused until it is given.
            403 if e.code == "E_FACTOR_REQUIRED" => Self::Run(e.code),
            401 | 429 => Self::Run(e.code),
            400..=499 => Self::Row(e.code),
            _ => Self::Run(e.code),
        }
    }
}

/// One run, in the queue's order, over the rows not marked as failed. Every row is tried at most once.
async fn run(inner: &Inner) -> PurgeReport {
    let rows = match try_core(inner.engine().core(), |c| c.purges()).await {
        Ok(Ok(raw)) => decode(&raw).map_err(|_| "undecodable"),
        Ok(Err(e)) => Err(e.code),
        Err(_) => Err("core"),
    };
    let mut rows = match rows {
        Ok(rows) => rows,
        Err(class) => {
            log::warn!("purge: the queue could not be read: {class}");
            return PurgeReport::default();
        }
    };
    let total = rows.len();
    if !rows.is_empty() {
        // A device outside the group is refused everything of it: the row waits until this device is back in, and is then
        // asked for whatever it was refused before.
        let groups = inner.engine().groups().await;
        let (active, outside): (Vec<_>, Vec<_>) = groups.iter().partition(|g| g.state == ACTIVE);
        let ids = |of: Vec<&GroupRow>| of.iter().map(|g| g.group_id).collect::<HashSet<_>>();
        let (active, outside) = (ids(active), ids(outside));
        let mut failed = lock(&inner.purges().failed);
        failed.retain(|(group, _)| !outside.contains(group));
        rows.retain(|r| active.contains(&r.group) && !failed.contains(&(r.group, r.seq)));
    }
    let mut done = 0;
    let mut refused: Option<(usize, String)> = None;
    for (i, row) in rows.iter().enumerate() {
        if i >= AT_ONCE {
            tokio::time::sleep(PAUSE).await;
        }
        let failure = match carry_out(inner, row).await {
            Ok(()) => {
                done += 1;
                continue;
            }
            Err(failure) => failure,
        };
        match failure {
            Failure::Row(code) => {
                lock(&inner.purges().failed).insert((row.group, row.seq));
                refused = Some((refused.map_or(0, |(n, _)| n) + 1, code));
            }
            Failure::Run(code) => {
                lock(&inner.purges().failed).insert((row.group, row.seq));
                log::warn!("purge: a run ended early: {code}");
                break;
            }
            Failure::Stopped => break,
        }
    }
    if let Some((n, last)) = refused {
        log::warn!("purge: {n} refused, the last: {last}");
    }
    let report = PurgeReport {
        done,
        left: total - done,
    };
    if done > 0 {
        log::info!("purge: {} done, {} left", report.done, report.left);
    }
    report
}

fn going_on(inner: &Inner) -> Result<(), Failure> {
    if inner.engine().stopped() {
        return Err(Failure::Stopped);
    }
    Ok(())
}

/// The instance's copy of the message, then each file, then the row.
async fn carry_out(inner: &Inner, row: &Row) -> Result<(), Failure> {
    going_on(inner)?;
    if delete_message(inner, row).await? == 404 {
        #[cfg(feature = "testing")]
        faults::after_404(row.group).await;
        delete_as_member(inner, row).await?;
    }
    for blob in &row.blobs {
        going_on(inner)?;
        // An absent file is a 204. A 404 is a channel this account may not see: the file may well be there.
        match delete_blob(inner, row, blob).await {
            // The reference is another account's upload: there is nothing of this one's left to delete.
            Err(e) if e.is(403, "E_NOT_UPLOADER") => {}
            other => other?,
        }
    }
    let (group, seq) = (row.group, row.seq);
    match try_core(inner.engine().core(), move |c| c.purge_done(&group, seq)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(Failure::Run(e.code.into())),
        Err(_) => Err(Failure::Stopped),
    }
}

/// The message's delete after a 404, which the instance answers both for a message it does not hold and to a device
/// outside the group. The delete is sent again between two reads only a member is answered, and its second 404 means
/// "no such message" only when nothing can have changed the members in between ([`same_members`]). A device that comes
/// back into the group meanwhile gets its message deleted here, or keeps the row.
async fn delete_as_member(inner: &Inner, row: &Row) -> Result<(), Failure> {
    going_on(inner)?;
    let before = inner.api().get_group_heal_state(&row.group).await?;
    going_on(inner)?;
    if delete_message(inner, row).await? == 404 {
        going_on(inner)?;
        let after = inner.api().get_group_heal_state(&row.group).await?;
        if !same_members(&before, &after) {
            return Err(Failure::Row("E_EPOCH_MOVED".into()));
        }
    }
    Ok(())
}

/// Whether the group had the same members all the way from one answer to the next. The instance writes a group's members
/// only with a commit, in the transaction that raises its epoch, or with the heal after a restore, which can keep the
/// epoch: a restore raises the generation and marks every group as needing a heal. Each answer reads the epoch before it
/// looks the device up, so with equal epochs the first lookup, the delete and the second lookup all lie in one epoch.
fn same_members(before: &HealState, after: &HealState) -> bool {
    let healed = !before.needs_heal && !after.needs_heal;
    healed && (before.generation, before.epoch) == (after.generation, after.epoch)
}

/// The status of the answer: 204, or 404 (the route takes both).
async fn delete_message(inner: &Inner, row: &Row) -> Result<u16, ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, row.seq, faults::Step::Message)?;
    let answer = inner
        .api()
        .socket_route::<r::DeleteGroupMessage>(&[&hex(&row.group), &row.seq.to_string()], None)
        .await
        .map(|(status, _)| status);
    #[cfg(feature = "testing")]
    faults::answered(
        row.group,
        row.seq,
        faults::Step::Message,
        answer.as_ref().map_or_else(|e| e.status, |s| *s),
    );
    answer
}

async fn delete_blob(inner: &Inner, row: &Row, blob: &[u8; 32]) -> Result<(), ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, row.seq, faults::Step::Blob)?;
    let answer = inner
        .api()
        .http_route::<r::DeleteBlob>(&[&row.channel.hex(), &hex(blob)], r::NoBody, true)
        .await;
    #[cfg(feature = "testing")]
    faults::answered(
        row.group,
        row.seq,
        faults::Step::Blob,
        answer.as_ref().map_or_else(|e| e.status, |()| 204),
    );
    answer
}

/// Test-only (feature `testing`): the next requests a purge makes for one group's rows are refused before they are sent,
/// or a run waits at a chosen point; and what a test asks of the job's state.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use tokio::sync::watch;

    use super::lock;
    use crate::client::Client;
    use crate::sync::api::ApiError;

    /// The two requests of a purge.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum Step {
        Message,
        Blob,
    }

    struct Fault {
        /// How many requests still fail, and with what.
        left: u32,
        status: u16,
        code: &'static str,
        /// How many were failed so far.
        failed: u32,
    }

    /// Per group, row (`None`: every row of the group) and step.
    type Faults = HashMap<([u8; 16], Option<u64>, Step), Fault>;
    static FAIL: Mutex<Option<Faults>> = Mutex::new(None);

    /// The next `n` requests of `step` for `group`'s rows answer 503.
    pub fn fail_next(group: [u8; 16], step: Step, n: u32) {
        refuse_next(group, None, step, n, (503, "E_UNAVAILABLE"));
    }

    /// The next `n` requests of `step` for the row of `seq` in `group`, or for all its rows, get `answer`.
    pub fn refuse_next(
        group: [u8; 16],
        seq: Option<u64>,
        step: Step,
        n: u32,
        (status, code): (u16, &'static str),
    ) {
        lock(&FAIL).get_or_insert_with(HashMap::new).insert(
            (group, seq, step),
            Fault {
                left: n,
                status,
                code,
                failed: 0,
            },
        );
    }

    /// How many requests of `step` were failed since the [`fail_next`] or [`refuse_next`] of the same `group` and `seq`.
    pub fn failed(group: [u8; 16], seq: Option<u64>, step: Step) -> u32 {
        lock(&FAIL)
            .as_ref()
            .and_then(|m| m.get(&(group, seq, step)))
            .map_or(0, |f| f.failed)
    }

    /// What the instance answered each request, in order.
    type Answers = HashMap<([u8; 16], u64, Step), Vec<u16>>;
    static ANSWERS: Mutex<Option<Answers>> = Mutex::new(None);

    /// The statuses the instance answered the requests of `step` for the row of `seq` in `group` (an injected refusal is
    /// none).
    pub fn answers(group: [u8; 16], seq: u64, step: Step) -> Vec<u16> {
        lock(&ANSWERS)
            .as_ref()
            .and_then(|m| m.get(&(group, seq, step)).cloned())
            .unwrap_or_default()
    }

    pub(super) fn answered(group: [u8; 16], seq: u64, step: Step, status: u16) {
        lock(&ANSWERS)
            .get_or_insert_with(HashMap::new)
            .entry((group, seq, step))
            .or_default()
            .push(status);
    }

    /// Whether `client` leaves the row of `seq` in `group` alone until the next ready.
    pub fn marked(client: &Client, group: [u8; 16], seq: u64) -> bool {
        lock(&client.inner().purges().failed).contains(&(group, seq))
    }

    type Holds = HashMap<[u8; 16], (watch::Sender<bool>, watch::Receiver<bool>)>;
    static HOLDS: Mutex<Option<Holds>> = Mutex::new(None);

    /// A run held; it goes on when this is dropped.
    pub struct Hold {
        engaged: watch::Receiver<bool>,
        _go: watch::Sender<bool>,
    }

    impl Hold {
        /// Waits until a run waits on this hold.
        pub async fn engaged(&mut self) {
            let _ = self.engaged.wait_for(|on| *on).await;
        }
    }

    /// The next run whose message delete in `group` is answered 404 waits there, before it asks anything else.
    pub fn hold_after_404(group: [u8; 16]) -> Hold {
        let (engage, engaged) = watch::channel(false);
        let (go, gone) = watch::channel(false);
        lock(&HOLDS)
            .get_or_insert_with(HashMap::new)
            .insert(group, (engage, gone));
        Hold { engaged, _go: go }
    }

    pub(super) async fn after_404(group: [u8; 16]) {
        let held = lock(&HOLDS).as_mut().and_then(|m| m.remove(&group));
        if let Some((engage, mut go)) = held {
            engage.send_replace(true);
            // Ends when the hold is dropped.
            while go.changed().await.is_ok() {}
        }
    }

    pub(super) fn check(group: [u8; 16], seq: u64, step: Step) -> Result<(), ApiError> {
        let mut faults = lock(&FAIL);
        let Some(faults) = faults.as_mut() else {
            return Ok(());
        };
        for seq in [Some(seq), None] {
            if let Some(f) = faults.get_mut(&(group, seq, step))
                && f.left > 0
            {
                f.left -= 1;
                f.failed += 1;
                return Err(ApiError::local(f.status, f.code, "injected"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Wish {
        Wish {
            all: true,
            ..Wish::default()
        }
    }

    fn back_in(group: u8) -> Wish {
        Wish {
            back_in: HashSet::from([[group; 16]]),
            ..Wish::default()
        }
    }

    /// A burst of group changes is one run, and one more for what came after that run started.
    #[test]
    fn wishes_for_a_run_that_has_not_started_are_one_run() {
        let runs = Runs::default();
        let failed = |groups: &[u8]| {
            lock(&runs.failed).extend(groups.iter().map(|g| ([*g; 16], 7)));
        };
        let left = || {
            let mut left: Vec<_> = lock(&runs.failed).iter().map(|(g, _)| g[0]).collect();
            left.sort_unstable();
            left
        };
        failed(&[1, 2, 3]);
        assert!(runs.ask(Wish::default()), "the first wish starts a run");
        assert!(!runs.ask(back_in(1)), "the waiting run covers it");
        assert!(!runs.ask(back_in(2)));
        assert!(!runs.ask(Wish::default()));
        runs.start();
        assert_eq!(left(), [3], "the groups this device is back in");
        assert!(
            runs.ask(back_in(1)),
            "asked during the run: one more after it"
        );
        failed(&[1]);
        runs.start();
        assert_eq!(left(), [3], "what the run before failed at is covered");
        assert!(runs.ask(Wish::default()));
        runs.start();
        assert_eq!(left(), [3], "a group change tries nothing again");
        assert!(runs.ask(all()));
        runs.start();
        assert!(left().is_empty(), "a ready: every failed row");
    }

    #[test]
    fn only_one_epoch_of_one_generation_has_the_same_members() {
        let at = |epoch, generation, needs_heal| HealState {
            epoch,
            next_seq: 9,
            generation,
            needs_heal,
        };
        let state = at(4, 1, false);
        assert!(same_members(&state, &state));
        assert!(!same_members(&state, &at(5, 1, false)), "a commit");
        assert!(!same_members(&state, &at(4, 2, false)), "a restore");
        assert!(!same_members(&at(4, 1, true), &state), "a heal between");
        assert!(!same_members(&state, &at(4, 1, true)));
    }

    #[test]
    fn a_queue_of_the_wrong_shape_is_refused() {
        use crate::gateway::frames::Value;
        let row = |blob: usize| {
            Value::Array(vec![Value::Array(vec![
                Value::Bytes(vec![1; 16]),
                Value::Uint(7),
                Value::Bytes(vec![2; 16]),
                Value::Array(vec![Value::Bytes(vec![3; blob])]),
            ])])
            .encode()
        };
        let rows = decode(&row(32)).unwrap();
        assert_eq!((rows.len(), rows[0].seq), (1, 7));
        assert_eq!(rows[0].blobs, [[3; 32]]);
        assert!(decode(&row(31)).is_err());
    }
}
