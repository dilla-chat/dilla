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
//! A run waits until the lists shown are this start's own: before that no delete is sent. The core is asked between
//! requests, never held across one, and everything runs on the client's runtime.
//!
//! Logs carry counts and a code, nothing that names a message, a file or a channel.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::client::{Client, Inner};
use crate::http::routes as r;
use crate::state::{ChannelId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, try_core};
use crate::sync::value::{DecodeError, Rows, arr, at_least, bin16, bin32, bytes, opt, uint};

/// The group state (`GroupRow::state`) of a group this device is an active member of.
const ACTIVE: u8 = 2;

/// The rows a run asks for one after the other; each one after them waits [`PAUSE`] first. The requests share the
/// device's write budget at the instance (a burst of 20, then two a second) with everything the person does, and the
/// first run after an update may find years of deletes.
pub(super) const AT_ONCE: usize = 8;
pub(super) const PAUSE: Duration = Duration::from_secs(1);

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
    let socket = inner.socket_requests();
    drop(inner.spawn(async move {
        socket.confirmed().await;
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
    inner.socket_requests().confirmed().await;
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
    delete_held(inner, row).await?;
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

/// What a member reads of a message at the instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServerCopy {
    /// The ciphertext is there.
    Held,
    /// It is not: no such row, or a tombstone, whose ciphertext the instance dropped in the same write.
    Gone,
    /// `E_PRUNED`: the message is at or below what retention has deleted from the group.
    Pruned,
}

/// Deletes the instance's copy of the message, or finds it gone. The delete's 404 is given both for a message the
/// instance does not hold and to a device outside the group, so the message is then read. Only a member is answered
/// that, and the answer shows the copy itself: whoever was a member when, a copy that is there is not deleted. The
/// delete is sent once more for it (a device that came back into the group meanwhile is let through), and after that the
/// row waits. A pruned message is asked for twice too: the mark is no look at the row, and a member's delete is answered
/// 204 for it.
async fn delete_held(inner: &Inner, row: &Row) -> Result<(), Failure> {
    let mut copy = ServerCopy::Held;
    for _ in 0..2 {
        going_on(inner)?;
        if delete_message(inner, row).await? != 404 {
            return Ok(());
        }
        #[cfg(feature = "testing")]
        faults::after_404(row.group).await;
        going_on(inner)?;
        copy = read_copy(inner, row).await?;
        if copy == ServerCopy::Gone {
            return Ok(());
        }
    }
    match copy {
        ServerCopy::Held => Err(Failure::Row("E_STILL_HELD".into())),
        ServerCopy::Gone | ServerCopy::Pruned => Ok(()),
    }
}

async fn read_copy(inner: &Inner, row: &Row) -> Result<ServerCopy, Failure> {
    let read = async {
        #[cfg(feature = "testing")]
        faults::check(row.group, row.seq, faults::Step::Read)?;
        inner.api().get_messages(&row.group, row.seq, 1).await
    };
    match read.await {
        Ok(page) => copy_in(&page.raw, row.seq).map_err(|_| Failure::Row("E_DECODE".into())),
        Err(e) if e.is(410, "E_PRUNED") => Ok(ServerCopy::Pruned),
        Err(e) => Err(e.into()),
    }
}

/// The copy of `seq` in a page read from `seq` on: `[seq, epoch, device, ciphertext | null, ...]`, the lowest first.
fn copy_in(page: &[u8], seq: u64) -> Result<ServerCopy, DecodeError> {
    let rows = Rows::of(page)?;
    let Some(first) = rows.iter().next() else {
        return Ok(ServerCopy::Gone);
    };
    let first = at_least(first, 4)?;
    if uint(&first[0])? != seq || opt(&first[3], bytes)?.is_none() {
        return Ok(ServerCopy::Gone);
    }
    Ok(ServerCopy::Held)
}

/// The status of the answer: 204, or 404 (the route takes both).
async fn delete_message(inner: &Inner, row: &Row) -> Result<u16, ApiError> {
    #[cfg(feature = "testing")]
    match faults::check(row.group, row.seq, faults::Step::Message) {
        Err(e) if e.status == 404 => return Ok(404),
        checked => checked?,
    }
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

    /// The requests of a purge: the message's delete, the read after its 404, a file's delete.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum Step {
        Message,
        Read,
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
    fn a_message_is_gone_without_its_ciphertext() {
        use crate::gateway::frames::Value;
        let page = |rows: &[(u64, Value)]| {
            let row = |(seq, blob): &(u64, Value)| {
                Value::Array(vec![
                    Value::Uint(*seq),
                    Value::Uint(3),
                    Value::Bytes(vec![1; 16]),
                    blob.clone(),
                    Value::Null,
                ])
            };
            Value::Array(rows.iter().map(row).collect()).encode()
        };
        let held = || Value::Bytes(vec![5; 40]);
        assert_eq!(copy_in(&page(&[(7, held())]), 7).unwrap(), ServerCopy::Held);
        assert_eq!(
            copy_in(&page(&[(7, Value::Null)]), 7).unwrap(),
            ServerCopy::Gone
        );
        assert_eq!(copy_in(&page(&[(8, held())]), 7).unwrap(), ServerCopy::Gone);
        assert_eq!(copy_in(&page(&[]), 7).unwrap(), ServerCopy::Gone);
        assert!(copy_in(&page(&[(7, Value::Uint(1))]), 7).is_err());
        assert!(copy_in(&Value::Uint(1).encode(), 7).is_err());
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
