//! A deleted message's files leave the server: the job that carries out this device's queue of purges.
//!
//! Ports: packages/client-core/src/worker/controller.ts (`runPurges`, `purgeOnce`).
//!
//! The core records a purge (`app_purges`) when a deletion of this account's own message is applied: the device's own
//! delete, a moderator's removal, or the instance's `message.deleted`. Each row names the message and its files. The job
//! asks the instance to delete its copy of the message, then this account's reference to each file, and only then takes
//! the row off the queue; the instance collects the bytes once no reference is left.
//!
//! It runs after every ready, over every row, and after a group changed (every applied deletion reports one), over the
//! rows no earlier run failed at: a refusal is tried again on the next ready, never on every message. One run at a time.
//! The core is asked between requests, never held across one, and everything runs on the client's runtime.
//!
//! Logs carry counts and a code, nothing that names a message, a file or a channel.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::client::{Client, ClientError, Inner};
use crate::http::routes as r;
use crate::state::{ChannelId, hex};
use crate::sync::api::{ApiError, try_core};
use crate::sync::value::{DecodeError, Rows, arr, bin16, bin32, uint};

/// The group state (`GroupRow::state`) of a group this device is an active member of.
const ACTIVE: u8 = 2;

/// What one run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// Rows carried out and taken off the queue.
    pub done: usize,
    /// Rows still queued: failed, not reached after a failure, or of a group this device is not active in.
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
    /// The rows a run failed at, left alone until the next ready.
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

/// One run, in the queue's order, over every row (`retry`) or those no run failed at. A failure ends it.
async fn run(inner: &Inner, retry: bool) -> PurgeReport {
    let rows = match try_core(inner.engine().core(), |c| c.purges()).await {
        Ok(Ok(raw)) => decode(&raw).map_err(|_| "undecodable"),
        Ok(Err(e)) => Err(e.code),
        Err(_) => Err("core"),
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(class) => {
            log::warn!("purge: the queue could not be read: {class}");
            return PurgeReport::default();
        }
    };
    let total = rows.len();
    let mut done = 0;
    for row in rows {
        let key = (row.group, row.seq);
        if !retry && lock(&inner.purges().failed).contains(&key) {
            continue;
        }
        // To a device outside the group the instance answers 404 for the message, which is a refusal and not the end of
        // the work (L-HTTP-80): the row waits until this device is back in.
        let group = inner.engine().row(row.group).await;
        if group.is_none_or(|g| g.state != ACTIVE) {
            continue;
        }
        match carry_out(inner, &row).await {
            Ok(()) => {
                lock(&inner.purges().failed).remove(&key);
                done += 1;
            }
            Err(e) => {
                lock(&inner.purges().failed).insert(key);
                log::warn!("purge: a run ended early: {}", e.code());
                break;
            }
        }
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

/// The instance's copy of the message, then each file, then the row. The routes take 404 as success: what is gone is
/// deleted.
async fn carry_out(inner: &Inner, row: &Row) -> Result<(), ClientError> {
    let refused = |e: ApiError| ClientError::Sync(e.code);
    delete_message(inner, row).await.map_err(refused)?;
    for blob in &row.blobs {
        match delete_blob(inner, row, blob).await {
            // The reference is another account's upload: there is nothing of this one's left to delete.
            Err(e) if e.is(403, "E_NOT_UPLOADER") => {}
            other => other.map_err(refused)?,
        }
    }
    let (group, seq) = (row.group, row.seq);
    try_core(inner.engine().core(), move |c| c.purge_done(&group, seq))
        .await
        .map_err(|_| ClientError::Stopped)?
        .map_err(|e| ClientError::Sync(e.code.into()))
}

async fn delete_message(inner: &Inner, row: &Row) -> Result<(), ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, faults::Step::Message)?;
    inner
        .api()
        .socket_route::<r::DeleteGroupMessage>(&[&hex(&row.group), &row.seq.to_string()], None)
        .await
        .map(|_| ())
}

async fn delete_blob(inner: &Inner, row: &Row, blob: &[u8; 32]) -> Result<(), ApiError> {
    #[cfg(feature = "testing")]
    faults::check(row.group, faults::Step::Blob)?;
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

    /// Per group and step: how many requests still fail, and how many were failed so far.
    type Faults = HashMap<([u8; 16], Step), (u32, u32)>;
    static FAIL: Mutex<Option<Faults>> = Mutex::new(None);

    /// The next `n` requests of `step` for `group`'s rows answer 503.
    pub fn fail_next(group: [u8; 16], step: Step, n: u32) {
        lock(&FAIL)
            .get_or_insert_with(HashMap::new)
            .insert((group, step), (n, 0));
    }

    /// How many requests of `step` for `group`'s rows were failed since [`fail_next`].
    pub fn failed(group: [u8; 16], step: Step) -> u32 {
        lock(&FAIL)
            .as_ref()
            .and_then(|m| m.get(&(group, step)))
            .map_or(0, |f| f.1)
    }

    pub(super) fn check(group: [u8; 16], step: Step) -> Result<(), ApiError> {
        match lock(&FAIL).as_mut().and_then(|m| m.get_mut(&(group, step))) {
            Some((n, failed)) if *n > 0 => {
                *n -= 1;
                *failed += 1;
                Err(ApiError::local(503, "E_UNAVAILABLE", "injected"))
            }
            _ => Ok(()),
        }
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
