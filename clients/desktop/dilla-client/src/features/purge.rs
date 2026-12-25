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
//! rows no run failed at since that ready: a refusal is tried again on the next ready, never on every message. A row the
//! instance refuses does not keep the next one waiting. One run at a time. The core is asked between requests, never held
//! across one, and everything runs on the client's runtime.
//!
//! Logs carry counts and a code, nothing that names a message, a file or a channel.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::client::{Client, Inner};
use crate::http::routes as r;
use crate::state::{ChannelId, hex};
use crate::sync::api::{ApiError, try_core};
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
    /// The run asked for and not started yet, and whether it goes over failed rows too.
    asked: Mutex<Option<bool>>,
    /// The rows a run failed at since the last ready, left alone until the next one.
    failed: Mutex<HashSet<([u8; 16], u64)>>,
}

impl Runs {
    /// Notes that a run is wanted. Answers whether the caller starts it: `false` when one is already waiting to start,
    /// which then covers this wish too.
    fn ask(&self, retry: bool) -> bool {
        let mut asked = lock(&self.asked);
        let start = asked.is_none();
        *asked = Some(asked.unwrap_or(false) || retry);
        start
    }

    /// The waiting run starts: a wish from now on is one more run after it.
    fn start(&self) -> bool {
        lock(&self.asked).take().unwrap_or(false)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every ready: the whole queue, what failed before included. The first one after an update also carries out the deletes
/// an earlier version recorded and never acted on.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    request(inner, true);
}

/// A group changed: a deletion applied in it may have queued a purge.
pub(crate) fn on_group_changed(inner: &Arc<Inner>) {
    request(inner, false);
}

fn request(inner: &Arc<Inner>, retry: bool) {
    if !inner.purges().ask(retry) {
        return;
    }
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if let Some(inner) = weak.upgrade() {
            let _one = inner.purges().running.lock().await;
            let retry = inner.purges().start();
            run(&inner, retry).await;
        }
        Ok(())
    }));
}

/// Runs the queue once over every row, after any run in flight, and says what it did.
pub async fn run_once(client: &Client) -> PurgeReport {
    let inner = client.inner();
    let _one = inner.purges().running.lock().await;
    run(inner, true).await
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
            401 | 429 => Self::Run(e.code),
            400..=499 => Self::Row(e.code),
            _ => Self::Run(e.code),
        }
    }
}

/// One run, in the queue's order, over every row (`retry`, which forgets what failed before) or those no run failed at.
/// Every row is tried at most once.
async fn run(inner: &Inner, retry: bool) -> PurgeReport {
    if retry {
        lock(&inner.purges().failed).clear();
    }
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
    {
        let failed = lock(&inner.purges().failed);
        rows.retain(|row| !failed.contains(&(row.group, row.seq)));
    }
    if !rows.is_empty() {
        // A device outside the group is refused everything of it: the row waits until this device is back in.
        let groups = inner.engine().groups().await;
        let active: HashSet<_> = groups
            .iter()
            .filter(|g| g.state == ACTIVE)
            .map(|g| g.group_id)
            .collect();
        rows.retain(|row| active.contains(&row.group));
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
        // No such message, or this device is not in the group: the instance does not say which. A read only a member is
        // answered tells them apart (its 404 leaves the row).
        going_on(inner)?;
        inner.api().get_group_heal_state(&row.group).await?;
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

/// The status of the answer: 204, or 404 (the route takes both).
async fn delete_message(inner: &Inner, row: &Row) -> Result<u16, ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, row.seq, faults::Step::Message)?;
    inner
        .api()
        .socket_route::<r::DeleteGroupMessage>(&[&hex(&row.group), &row.seq.to_string()], None)
        .await
        .map(|(status, _)| status)
}

async fn delete_blob(inner: &Inner, row: &Row, blob: &[u8; 32]) -> Result<(), ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, row.seq, faults::Step::Blob)?;
    inner
        .api()
        .http_route::<r::DeleteBlob>(&[&row.channel.hex(), &hex(blob)], r::NoBody, true)
        .await
}

/// Test-only fault injection (feature `testing`): the next requests a purge makes for one group's rows are refused before
/// they are sent.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::lock;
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

    /// A burst of group changes is one run, and one more for what came after that run started.
    #[test]
    fn wishes_for_a_run_that_has_not_started_are_one_run() {
        let runs = Runs::default();
        assert!(runs.ask(false), "the first wish starts a run");
        assert!(!runs.ask(true), "the waiting run covers it");
        assert!(!runs.ask(false));
        assert!(runs.start(), "a ready among the wishes: failed rows too");
        assert!(runs.ask(false), "asked during the run: one more after it");
        assert!(!runs.start(), "no ready among them this time");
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
