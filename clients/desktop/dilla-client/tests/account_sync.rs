//! Part C wave 2, Task 7: the account record's sync engine (`dilla_client::account::sync`).
//!
//! Every test needs a real dillad (`target/dilla-testhost`, built with `go build -o target/dilla-testhost
//! ./cmd/dilla-testhost`) and the WASI core it runs (`target/wasm32-wasip1/release/dilla_core_wasi.wasm`), like
//! `tests/unread.rs`; they are `#[ignore]`d. The client side runs the native core only.
//!
//! Two kinds of test:
//! - **fake instance**: a device's real core (made on the real host, then halted) drives a [`SyncEngine`] whose port is
//!   an in-memory instance ([`Fake`]), on tokio's paused clock, so the tick is the test's to advance;
//! - **real instance**: two devices of one account sync through the host, the second waiting on its own state.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use dilla_client::Client;
use dilla_client::account::backups::{
    BackupError, BackupPort, IndexRow, OwnList, ReadyPort, Sealed, Versioned,
};
use dilla_client::account::sync::{NoSink, SYNC_TICK, SyncEngine};
use dilla_client::features::notify::{DefaultChoice, is_muted};
use dilla_client::features::sync::SyncError;
use dilla_client::features::voice_prefs::{Setting, VoiceAction};
use dilla_client::http::routes::{self as r, NoBody};
use dilla_client::http::{AuthToken, ReqwestHttp};
use dilla_client::seams::Http;
use dilla_client::state::account::{SyncReport, SyncStatus};
use dilla_client::state::profile::DensitySetting;
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::{ApiError, CoreHandle};
use dilla_client::testing::host::{
    Host, Person, clear_session, community, second_device, sign_up, start, start_host, wait_for,
};
use dilla_core::cbor::{Decoder, decode_strict};
use dilla_core::client::SECTION_BUCKETS;

const WAIT: Duration = Duration::from_secs(30);
const SETTINGS: u8 = 4;
const READ: u8 = 5;
const BLOCKS: u8 = 6;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap()
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn now_ms() -> u64 {
    now_s() * 1000
}

// ---- the scene ---------------------------------------------------------------------------------------------------

/// Ada (the account under test) and Björn in one community with #general.
async fn people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = sign_up(&host, &invite, "ada", "ada", tag).await;
    let bjorn = sign_up(&host, &invite, "bjorn", "bjorn", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community(&host, &ada, "sync", &[&bjorn]);
        clear_session(&ada);
        clear_session(&bjorn);
        (host, ada, bjorn, c)
    })
    .await
    .unwrap()
}

async fn general(client: &Client, community: [u8; 16]) -> ChannelId {
    let s = wait_for(client, WAIT, "the channel list", |s| {
        s.channel_named(CommunityId(community), "general").is_some()
    })
    .await;
    s.channel_named(CommunityId(community), "general")
        .unwrap()
        .id
}

fn seq_of(s: &AppState, channel: ChannelId, body: &str) -> Option<u64> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body)?
        .seq
}

/// `poster` posts `bodies` in `channel`; `reader` holds all of them (stored, with their sequence numbers).
async fn posts(
    reader: &Client,
    poster: &Client,
    channel: ChannelId,
    bodies: &[String],
) -> Vec<u64> {
    for body in bodies {
        poster
            .send_text(channel, body.clone())
            .await
            .unwrap()
            .expect("queued");
    }
    let s = wait_for(reader, WAIT, "the reader to hold the posts", |s| {
        bodies.iter().all(|b| seq_of(s, channel, b).is_some())
    })
    .await;
    bodies
        .iter()
        .map(|b| seq_of(&s, channel, b).unwrap())
        .collect()
}

/// A halted device's core and its #general group, with `n` posts by Björn held: no engine of the client's own writes
/// to it any more. With `other`, a second device of Ada's account is enrolled first (so the halted device's own device
/// list names it) and answered halted too: the client, not its core alone, because the client holds the folder the core
/// writes in.
async fn halted_core(
    tag: &str,
    n: usize,
    other: bool,
) -> (
    Host,
    Person,
    Person,
    CoreHandle,
    [u8; 16],
    Vec<u64>,
    Option<Client>,
) {
    let (host, mut ada, bjorn, c) = people(tag).await;
    let other = if other {
        let o = second_device(&host, &mut ada, tag).await;
        o.halt();
        Some(o)
    } else {
        None
    };
    let a = start(&ada).await;
    let b = start(&bjorn).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(ch)
        .await
        .unwrap()
        .expect("ada opens #general");
    b.open_channel(ch)
        .await
        .unwrap()
        .expect("bjorn opens #general");
    let bodies: Vec<String> = (1..=n).map(|i| format!("m{i}")).collect();
    let seqs = posts(&a, &b, ch, &bodies).await;
    a.halt();
    let core = a.core_handle();
    let groups = lock(&core).groups().unwrap();
    let group = GroupRow::decode_all(&groups)
        .unwrap()
        .into_iter()
        .find(|g| g.kind == 0 && g.target_id == ch.0)
        .expect("ada holds #general's text group")
        .group_id;
    drop(a);
    drop(b);
    (host, ada, bjorn, core, group, seqs, other)
}

// ---- the fake instance -------------------------------------------------------------------------------------------

/// What the fake answers the next PUT of a kind, before its compare-and-swap.
enum Next {
    /// `429 E_RATE_LIMITED` with this `retry_after_ms`.
    RateLimited(u64),
    /// Another device writes first: the object it stores at `current + 1`, then `409 E_BACKUP_CONFLICT`.
    Conflict(Box<dyn FnOnce(u64) -> Vec<u8> + Send>),
    /// The write is stored, but answered with a version this many above the one stored (a hostile or broken instance).
    Misreport(u64),
}

/// An in-memory instance of the four account sections, with compare-and-swap, logging every request as
/// `METHOD kind status`.
#[derive(Default)]
struct Fake {
    sections: Mutex<BTreeMap<u8, (Vec<u8>, u64)>>,
    log: Mutex<Vec<(&'static str, u8, u16)>>,
    /// Every object a PUT carried, accepted or not, and when (on the runtime's clock).
    puts: Mutex<Vec<(u8, Vec<u8>, tokio::time::Instant)>>,
    next: Mutex<BTreeMap<u8, VecDeque<Next>>>,
}

impl Fake {
    fn take_log(&self) -> Vec<(&'static str, u8, u16)> {
        std::mem::take(&mut *lock(&self.log))
    }
    fn puts_of(&self, kind: u8) -> usize {
        lock(&self.log)
            .iter()
            .filter(|(m, k, _)| *m == "PUT" && *k == kind)
            .count()
    }
    fn script(&self, kind: u8, next: Next) {
        lock(&self.next).entry(kind).or_default().push_back(next);
    }
    fn store(&self, kind: u8, object: Vec<u8>, version: u64) {
        lock(&self.sections).insert(kind, (object, version));
    }
    /// How many times the engine read its own device list again.
    fn lists(&self) -> usize {
        lock(&self.log)
            .iter()
            .filter(|(m, _, _)| *m == "LIST")
            .count()
    }
    fn version(&self, kind: u8) -> Option<u64> {
        lock(&self.sections).get(&kind).map(|s| s.1)
    }
}

fn refused(status: u16, code: &str) -> ApiError {
    ApiError::local(status, code, "")
}

#[async_trait::async_trait]
impl BackupPort for Fake {
    async fn list(&self) -> Result<Vec<u8>, ApiError> {
        unreachable!("the engine reads the index")
    }
    async fn get(&self, _kind: u8) -> Result<Option<Vec<u8>>, ApiError> {
        unreachable!("the engine reads sections with their version")
    }
    async fn put(&self, _kind: u8, _object: &[u8]) -> Result<(), ApiError> {
        unreachable!("the engine writes sections with compare-and-swap")
    }
    async fn sealed(&self) -> Result<Sealed, BackupError> {
        unreachable!("not a root or state case")
    }
    async fn state_current(&self) -> Result<bool, BackupError> {
        unreachable!("not a root or state case")
    }
    async fn mark_uploaded(&self) -> Result<(), BackupError> {
        unreachable!("not a root or state case")
    }
    async fn index(&self) -> Result<Vec<IndexRow>, ApiError> {
        lock(&self.log).push(("INDEX", 0, 200));
        Ok(lock(&self.sections)
            .iter()
            .map(|(kind, (object, version))| IndexRow {
                kind: *kind,
                device: [0; 16],
                chunk_seq: 0,
                size: object.len() as u64,
                created: 0,
                version: *version,
            })
            .collect())
    }
    async fn get_versioned(&self, kind: u8) -> Result<Option<Versioned>, ApiError> {
        let found = lock(&self.sections).get(&kind).cloned();
        lock(&self.log).push(("GET", kind, if found.is_some() { 200 } else { 404 }));
        Ok(found.map(|(object, version)| Versioned { object, version }))
    }
    async fn put_cas(
        &self,
        kind: u8,
        object: &[u8],
        expected: Option<u64>,
    ) -> Result<u64, ApiError> {
        lock(&self.puts).push((kind, object.to_vec(), tokio::time::Instant::now()));
        let next = lock(&self.next)
            .get_mut(&kind)
            .and_then(VecDeque::pop_front);
        match next {
            Some(Next::RateLimited(ms)) => {
                lock(&self.log).push(("PUT", kind, 429));
                let mut e = refused(429, "E_RATE_LIMITED");
                e.retry_after_ms = Some(ms);
                return Err(e);
            }
            Some(Next::Conflict(write)) => {
                let current = self.version(kind).unwrap_or(0);
                self.store(kind, write(current + 1), current + 1);
                lock(&self.log).push(("PUT", kind, 409));
                return Err(refused(409, "E_BACKUP_CONFLICT"));
            }
            Some(Next::Misreport(_)) | None => {}
        }
        let current = self.version(kind);
        if current != expected {
            lock(&self.log).push(("PUT", kind, 409));
            return Err(refused(409, "E_BACKUP_CONFLICT"));
        }
        let version = current.unwrap_or(0) + 1;
        self.store(kind, object.to_vec(), version);
        lock(&self.log).push(("PUT", kind, 200));
        match next {
            Some(Next::Misreport(by)) => Ok(version + by),
            _ => Ok(version),
        }
    }
}

#[async_trait::async_trait]
impl ReadyPort for Fake {
    async fn refresh_own_list(&self) -> Result<OwnList, BackupError> {
        lock(&self.log).push(("LIST", 0, 200));
        Ok(OwnList {
            version: 1,
            listed: true,
        })
    }
    async fn identity_ready(&self) -> bool {
        true
    }
}

/// The plaintext length of a stored section `[1, nonce, ciphertext]`: the ciphertext less its 16-byte tag.
fn sealed_len(object: &[u8]) -> usize {
    decode_strict(object, |d| {
        d.array(3)?;
        d.uint()?;
        d.bytes_exact::<12>()?;
        Ok(d.bytes()?.len() - 16)
    })
    .expect("a stored section is [1, nonce, ciphertext]")
}

/// Runs `body` on a runtime of its own whose clock is paused: time moves only when the test advances it (or, with every
/// task idle, to the next timer).
async fn on_paused_clock<T: Send + 'static, F: Future<Output = T> + 'static>(
    body: impl FnOnce() -> F + Send + 'static,
) -> T {
    tokio::task::spawn_blocking(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(body())
    })
    .await
    .unwrap()
}

/// Waits until the engine has finished more than `passes` passes, answering its report.
async fn passed(engine: &SyncEngine, passes: u64) -> SyncReport {
    engine
        .report()
        .wait_for(|r| r.passes > passes)
        .await
        .unwrap()
        .clone()
}

/// The time left until the engine's next tick, for an engine started at `start`.
fn to_next_tick(start: tokio::time::Instant) -> Duration {
    let elapsed = tokio::time::Instant::now() - start;
    let ticks = elapsed.as_millis() / SYNC_TICK.as_millis() + 1;
    start + SYNC_TICK * u32::try_from(ticks).unwrap() - tokio::time::Instant::now()
}

/// Advances to the engine's next tick and waits for its upload pass.
async fn tick(engine: &SyncEngine, start: tokio::time::Instant) -> SyncReport {
    let before = engine.report().borrow().passes;
    tokio::time::advance(to_next_tick(start)).await;
    passed(engine, before).await
}

/// Starts an engine over `core` and `fake`, waits for its first fetch and flushes what the device had dirty with one
/// tick; answers the engine and its start. The fake's log is cleared.
async fn flushed(core: &CoreHandle, fake: &Arc<Fake>) -> (SyncEngine, tokio::time::Instant) {
    let start = tokio::time::Instant::now();
    let engine = SyncEngine::start(core.clone(), fake.clone(), Arc::new(NoSink));
    passed(&engine, 0).await;
    tick(&engine, start).await;
    fake.take_log();
    (engine, start)
}

fn dirty(core: &CoreHandle) -> Vec<u8> {
    lock(core).account_section_dirty().unwrap()
}

// ---- fake instance tests -------------------------------------------------------------------------------------------

/// Review Focus 5: ten read-marker moves within one tick are one PUT, at the tick and not before; every section is
/// padded to one of the core's buckets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn uploads_happen_only_on_the_tick_and_are_bucketed() {
    let (_host, _ada, _bjorn, core, group, seqs, _) = halted_core("sync-tick", 10, false).await;
    let fake = Arc::new(Fake::default());
    let probe = fake.clone();
    on_paused_clock(move || async move {
        let (engine, start) = flushed(&core, &fake).await;
        for seq in &seqs {
            lock(&core).mark_read(&group, *seq, now_s()).unwrap();
        }
        assert_eq!(dirty(&core), vec![READ]);

        // A millisecond before the tick: nothing went out.
        let before = engine.report().borrow().passes;
        tokio::time::advance(to_next_tick(start) - Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert!(
            fake.take_log().is_empty(),
            "nothing is sent before the tick"
        );

        tokio::time::advance(Duration::from_millis(1)).await;
        let report = passed(&engine, before).await;
        assert!(
            matches!(report.status, SyncStatus::Idle { .. }),
            "{report:?}"
        );
        assert_eq!(
            fake.take_log(),
            vec![("PUT", READ, 200)],
            "one PUT for ten moves"
        );
        assert!(dirty(&core).is_empty());
        // Every PUT (the flush's too) went out on the tick's grid, never between ticks.
        for (kind, _, at) in lock(&fake.puts).iter() {
            assert_eq!(
                (*at - start).as_millis() % SYNC_TICK.as_millis(),
                0,
                "kind {kind} was sent {:?} after the start, off the tick",
                *at - start
            );
        }
    })
    .await;
    let puts = lock(&probe.puts).clone();
    assert!(!puts.is_empty());
    for (kind, object, _) in puts {
        let len = sealed_len(&object);
        assert!(
            SECTION_BUCKETS.contains(&len),
            "kind {kind}: a {len}-byte section is not one of {SECTION_BUCKETS:?}"
        );
    }
}

/// A 409 takes the newer copy, merges it and seals again, at most three rounds a tick; the rest waits for the next tick.
/// The other device's section opens here only with the real wall clock (a time of 0 or one held from the start would
/// refuse it), so this also holds the engine to a fresh `now_ms`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_lost_race_is_merged_and_retried_three_times_a_tick() {
    let (_host, _ada, bjorn, core, group, seqs, other) = halted_core("sync-race", 2, true).await;
    let other = other.unwrap();
    let other_core = other.core_handle();
    let fake = Arc::new(Fake::default());
    let bjorn_id = bjorn.user_id;
    on_paused_clock(move || async move {
        let (engine, start) = flushed(&core, &fake).await;
        let flushed_version = fake.version(BLOCKS).unwrap_or(0);
        // Three times, the other device writes its block list first; each round's copy blocks Björn.
        for _ in 0..3 {
            let other_core = other_core.clone();
            fake.script(
                BLOCKS,
                Next::Conflict(Box::new(move |version| {
                    let mut c = lock(&other_core);
                    c.block_user(&bjorn_id, now_s()).unwrap();
                    let body = c.account_section_body(BLOCKS).unwrap();
                    c.account_section_seal(BLOCKS, version, &body, now_ms())
                        .unwrap()
                })),
            );
        }
        lock(&core).mark_read(&group, seqs[0], now_s()).unwrap();
        lock(&core).block_user(&[9; 16], now_s()).unwrap();
        assert_eq!(dirty(&core), vec![READ, BLOCKS]);

        tick(&engine, start).await;
        let log = fake.take_log();
        assert_eq!(
            fake_puts(&log, BLOCKS),
            vec![409, 409, 409],
            "three rounds: {log:?}"
        );
        assert_eq!(fake_puts(&log, READ), vec![200], "the other kinds go on");
        assert_eq!(
            dirty(&core),
            vec![BLOCKS],
            "the lost section waits for the next tick"
        );
        assert_eq!(
            engine.status(),
            SyncStatus::Syncing,
            "a lost race waits, it has not failed"
        );
        let blocked = lock(&core).blocked_users().unwrap();
        assert!(
            holds_user(&blocked, &bjorn_id),
            "the other device's block was merged"
        );

        tick(&engine, start).await;
        let log = fake.take_log();
        assert_eq!(fake_puts(&log, BLOCKS), vec![200], "{log:?}");
        assert!(dirty(&core).is_empty());
        assert_eq!(
            fake.version(BLOCKS),
            Some(flushed_version + 4),
            "three of the other device's writes, then this device's"
        );
    })
    .await;
}

fn fake_puts(log: &[(&'static str, u8, u16)], kind: u8) -> Vec<u16> {
    log.iter()
        .filter(|(m, k, _)| *m == "PUT" && *k == kind)
        .map(|(_, _, s)| *s)
        .collect()
}

/// `[[user_id, since]…]` names `user`.
fn holds_user(blocked: &[u8], user: &[u8; 16]) -> bool {
    let mut d = Decoder::new(blocked);
    let n = d.array_len().unwrap();
    (0..n).any(|_| {
        d.array_len().unwrap();
        let id = d.bytes_exact::<16>().unwrap();
        d.uint().unwrap();
        &id == user
    })
}

/// Ruling 3: a section the instance rate-limited stays dirty and is not sent again before its `retry_after_ms`, while
/// the other kinds go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rate_limited_section_waits_out_its_retry_after() {
    let (_host, _ada, _bjorn, core, group, seqs, _) = halted_core("sync-429", 3, false).await;
    let fake = Arc::new(Fake::default());
    on_paused_clock(move || async move {
        let (engine, start) = flushed(&core, &fake).await;
        fake.script(READ, Next::RateLimited(150_000));
        lock(&core).mark_read(&group, seqs[0], now_s()).unwrap();
        lock(&core).block_user(&[9; 16], now_s()).unwrap();

        let report = tick(&engine, start).await;
        assert_eq!(
            report.status,
            SyncStatus::Syncing,
            "waiting out retry_after_ms is pending, not failed"
        );
        assert_eq!(fake.puts_of(READ), 1);
        assert_eq!(fake.puts_of(BLOCKS), 1, "the other kinds go on");
        assert_eq!(
            dirty(&core),
            vec![READ],
            "a rate-limited section stays dirty"
        );

        // A fetch between the ticks leaves the pending section pending.
        let before = engine.report().borrow().passes;
        engine.fetch();
        assert_eq!(passed(&engine, before).await.status, SyncStatus::Syncing);

        // 60 s and 120 s later: still inside the 150 s.
        assert_eq!(tick(&engine, start).await.status, SyncStatus::Syncing);
        tick(&engine, start).await;
        assert_eq!(
            fake.puts_of(READ),
            1,
            "nothing is sent before retry_after_ms"
        );
        assert_eq!(dirty(&core), vec![READ]);

        // 180 s later: past it.
        let report = tick(&engine, start).await;
        assert!(
            matches!(report.status, SyncStatus::Idle { .. }),
            "{report:?}"
        );
        assert_eq!(fake.puts_of(READ), 2);
        assert!(dirty(&core).is_empty());
    })
    .await;
}

/// Ruling 4: a newer copy this device cannot open (here its stamp is more than a day ahead) is never written over: the
/// kind is skipped, the status names the core's code, and the next tick tries to open it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_newer_copy_that_does_not_open_is_never_written_over() {
    let (_host, _ada, _bjorn, core, group, seqs, other) = halted_core("sync-skew", 2, true).await;
    let other = other.unwrap();
    let other_core = other.core_handle();
    let fake = Arc::new(Fake::default());
    on_paused_clock(move || async move {
        let (engine, start) = flushed(&core, &fake).await;
        let next = fake.version(READ).unwrap_or(0) + 1;
        let ahead = {
            let mut c = lock(&other_core);
            let body = c.account_section_body(READ).unwrap();
            c.account_section_seal(READ, next, &body, now_ms() + 25 * 3600 * 1000)
                .unwrap()
        };
        fake.store(READ, ahead.clone(), next);
        let before = engine.report().borrow().passes;
        engine.fetch();
        let report = passed(&engine, before).await;
        assert_eq!(report.status, SyncStatus::Failed("E_CORE_INPUT".into()));

        // A fetch between the ticks keeps the stall: it does not clear by waiting.
        let before = engine.report().borrow().passes;
        engine.fetch();
        assert_eq!(
            passed(&engine, before).await.status,
            SyncStatus::Failed("E_CORE_INPUT".into())
        );

        lock(&core).mark_read(&group, seqs[1], now_s()).unwrap();
        let report = tick(&engine, start).await;
        assert_eq!(report.status, SyncStatus::Failed("E_CORE_INPUT".into()));
        assert_eq!(
            fake.lists(),
            1,
            "a refused version reads the own device list once, not on every try"
        );
        assert_eq!(
            fake.puts_of(READ),
            0,
            "the unopened copy is not written over"
        );
        assert_eq!(
            lock(&fake.sections).get(&READ).cloned(),
            Some((ahead, next)),
            "the instance still holds the other device's copy"
        );
        assert_eq!(dirty(&core), vec![READ], "this device's change waits");
    })
    .await;
}

/// Final review I2, ruling R28: the instance is restored to an older copy (below the floor this device took). The copy
/// is refused, never merged, and the status says so (`Failed`, not `Idle`); this device's change made meanwhile stays
/// dirty, and the next tick writes the kind until a copy lands above the floor: empty bodies at or below it, then this
/// device's state, which the other device opens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rolled_back_instance_is_written_over_above_the_floor() {
    let (_host, _ada, _bjorn, core, _group, _seqs, other) =
        halted_core("sync-rollback", 1, true).await;
    let other = other.unwrap();
    let other_core = other.core_handle();
    let fake = Arc::new(Fake::default());
    on_paused_clock(move || async move {
        let (engine, start) = flushed(&core, &fake).await;
        let base = fake.version(BLOCKS).unwrap_or(0);
        // The other device's copies at base + 1 (kept, as a backup holds it) and base + 4 (stored).
        let seal = |version: u64| {
            let mut c = lock(&other_core);
            c.block_user(&[0x40 + version as u8; 16], now_s()).unwrap();
            let body = c.account_section_body(BLOCKS).unwrap();
            c.account_section_seal(BLOCKS, version, &body, now_ms())
                .unwrap()
        };
        let old = seal(base + 1);
        let newer = seal(base + 4);
        fake.store(BLOCKS, newer, base + 4);
        let before = engine.report().borrow().passes;
        engine.fetch();
        passed(&engine, before).await;
        assert_eq!(
            lock(&core).account_section_floor(BLOCKS).unwrap(),
            Some(base + 4)
        );

        // The instance is restored: it serves the older copy again.
        fake.store(BLOCKS, old, base + 1);
        lock(&core).block_user(&[9; 16], now_s()).unwrap();
        let before = engine.report().borrow().passes;
        engine.fetch();
        let report = passed(&engine, before).await;
        assert_eq!(
            report.status,
            SyncStatus::Failed("E_CORE_ROLLBACK".into()),
            "a rollback is never silent"
        );
        assert_eq!(
            dirty(&core),
            vec![BLOCKS],
            "the change made meanwhile waits"
        );
        fake.take_log();
        let puts_before = lock(&fake.puts).len();

        let report = tick(&engine, start).await;
        assert!(
            matches!(report.status, SyncStatus::Idle { .. }),
            "{report:?}"
        );
        assert_eq!(
            fake_puts(&fake.take_log(), BLOCKS),
            vec![200; 4],
            "base + 2 to base + 4 below the floor, then base + 5 above it"
        );
        let sizes: Vec<usize> = lock(&fake.puts)[puts_before..]
            .iter()
            .map(|(_, o, _)| sealed_len(o))
            .collect();
        assert_eq!(sizes.len(), 4);
        assert_eq!(&sizes[..3], &[4096; 3], "the climb carries empty bodies");
        assert!(dirty(&core).is_empty(), "uploaded once above the floor");
        assert_eq!(fake.version(BLOCKS), Some(base + 5));
        let (object, version) = lock(&fake.sections).get(&BLOCKS).cloned().unwrap();
        lock(&other_core)
            .account_section_apply(BLOCKS, &object, version, now_ms())
            .unwrap()
            .expect("above the other device's floor");
        assert!(
            holds_user(&lock(&other_core).blocked_users().unwrap(), &[9; 16]),
            "the other device takes this device's change"
        );
    })
    .await;
}

/// Runs a fetch pass of `engine` now and waits for it.
async fn fetch_pass(engine: &SyncEngine) -> SyncReport {
    let before = engine.report().borrow().passes;
    engine.fetch();
    passed(engine, before).await
}

/// Runs an upload pass of `engine` now and waits for one that started after this call.
async fn upload_pass(engine: &SyncEngine) -> SyncReport {
    let started = engine.report().borrow().uploads_started;
    engine.tick_now();
    engine
        .report()
        .wait_for(|r| r.uploads > started)
        .await
        .unwrap()
        .clone()
}

/// Seals `other`'s blocks section at `version`, after a block of its own (so each copy differs).
fn other_copy(other: &CoreHandle, version: u64) -> Vec<u8> {
    let mut c = lock(other);
    c.block_user(&[0x40 + version as u8; 16], now_s()).unwrap();
    let body = c.account_section_body(BLOCKS).unwrap();
    c.account_section_seal(BLOCKS, version, &body, now_ms())
        .unwrap()
}

/// Re-review ruling R33: the devices' floors differ after a restore (instance back to base+1, A's floor base+4, B's
/// base+6). A climbs and writes its change above its own floor, which B refuses (below B's); B climbs and writes its
/// own section above, without A's change. Merging B's copy leaves A holding more than it, so A sends the kind again,
/// and both end with A's change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_change_survives_a_rollback_when_the_floors_differ() {
    let (_host, _ada, _bjorn, core, _group, _seqs, other) =
        halted_core("sync-floors", 1, true).await;
    let other = other.unwrap();
    let b_core = other.core_handle();
    let fake = Arc::new(Fake::default());
    on_paused_clock(move || async move {
        let (a, _start) = flushed(&core, &fake).await;
        let base = fake.version(BLOCKS).unwrap_or(0);
        let old = other_copy(&b_core, base + 1);
        fake.store(BLOCKS, other_copy(&b_core, base + 4), base + 4);
        fetch_pass(&a).await;
        // B wrote base+6 (its floor); then the instance is restored to base+1.
        other_copy(&b_core, base + 6);
        lock(&b_core)
            .account_section_uploaded(BLOCKS, base + 6)
            .unwrap();
        fake.store(BLOCKS, old, base + 1);
        lock(&core).block_user(&[9; 16], now_s()).unwrap();
        let b = SyncEngine::start(b_core.clone(), fake.clone(), Arc::new(NoSink));
        passed(&b, 0).await;

        fetch_pass(&a).await;
        upload_pass(&a).await;
        assert_eq!(
            fake.version(BLOCKS),
            Some(base + 5),
            "a climbed over its floor"
        );
        assert!(dirty(&core).is_empty());
        assert_eq!(
            fetch_pass(&b).await.status,
            SyncStatus::Failed("E_CORE_ROLLBACK".into()),
            "b refuses a's copy, below b's floor"
        );
        upload_pass(&b).await;
        assert_eq!(
            fake.version(BLOCKS),
            Some(base + 7),
            "b climbed over its own"
        );

        fetch_pass(&a).await;
        assert_eq!(dirty(&core), vec![BLOCKS], "b's copy lacks a's change");
        upload_pass(&a).await;
        fetch_pass(&b).await;
        for (who, c) in [("a", &core), ("b", &b_core)] {
            let blocked = lock(c).blocked_users().unwrap();
            assert!(holds_user(&blocked, &[9; 16]), "{who} holds a's change");
            assert!(
                holds_user(&blocked, &[0x40 + (base + 6) as u8; 16]),
                "{who} holds b's"
            );
        }
    })
    .await;
}

/// Re-review ruling R34: a write the instance answers with another version than the one sealed is not taken as
/// uploaded (the kind stays dirty, the status failed); a rollback deeper than MAX_ROLLBACK is not climbed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_misreported_write_and_a_deep_rollback_stay_failed() {
    let (_host, _ada, _bjorn, core, _group, _seqs, other) =
        halted_core("sync-hostile", 1, true).await;
    let other = other.unwrap();
    let b_core = other.core_handle();
    let fake = Arc::new(Fake::default());
    on_paused_clock(move || async move {
        let (a, _start) = flushed(&core, &fake).await;
        fake.script(BLOCKS, Next::Misreport(5));
        lock(&core).block_user(&[9; 16], now_s()).unwrap();
        let report = upload_pass(&a).await;
        assert_eq!(report.status, SyncStatus::Failed("E_SYNC_VERSION".into()));
        assert_eq!(dirty(&core), vec![BLOCKS], "not taken as written");

        let base = fake.version(BLOCKS).unwrap_or(0);
        let old = other_copy(&b_core, base + 1);
        let deep = base + 2 + dilla_client::account::sync::MAX_ROLLBACK;
        fake.store(BLOCKS, other_copy(&b_core, deep), deep);
        fetch_pass(&a).await;
        fake.store(BLOCKS, old, base + 1);
        fetch_pass(&a).await;
        fake.take_log();
        let report = upload_pass(&a).await;
        assert_eq!(report.status, SyncStatus::Failed("E_CORE_ROLLBACK".into()));
        assert_eq!(
            fake_puts(&fake.take_log(), BLOCKS),
            Vec::<u16>::new(),
            "not climbed"
        );
        assert_eq!(dirty(&core), vec![BLOCKS]);
    })
    .await;
}

// ---- real instance tests -------------------------------------------------------------------------------------------

/// Waits (at most [`WAIT`]) until `pred` holds after one of `client`'s sync passes.
async fn after_passes(client: &Client, what: &str, pred: impl Fn() -> bool) {
    let mut reports = client.sync_reports();
    tokio::time::timeout(WAIT, async {
        loop {
            if pred() {
                return;
            }
            reports.changed().await.expect("the sync report");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what} ({:?})", client.sync_status()));
}

/// The synced settings entry `key` of a device, as its settings section body holds it: `Some(value)`, `Some(None)`
/// for a tombstone, `None` when absent.
fn setting(core: &CoreHandle, key: &str) -> Option<Option<String>> {
    let body = lock(core).account_section_body(SETTINGS).unwrap();
    let mut d = Decoder::new(&body);
    let n = d.array_len().unwrap();
    for _ in 0..n {
        d.array_len().unwrap();
        let k = d.text().unwrap().to_owned();
        d.uint().unwrap();
        d.uint().unwrap();
        let v = if d.try_null().unwrap() {
            None
        } else {
            Some(d.text().unwrap().to_owned())
        };
        if k == key {
            return Some(v);
        }
    }
    None
}

fn blocks(core: &CoreHandle, user: &[u8; 16]) -> bool {
    holds_user(&lock(core).blocked_users().unwrap(), user)
}

/// Review Focus 5 (final review Minor 11): A mutes #general and B changes the notification default in the same tick,
/// both in the settings section. B writes without having fetched A's copy, so the instance's compare-and-swap refuses
/// it (a real 409); B merges A's copy and writes again, and both end with both changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_devices_writing_at_once_both_keep_their_change() {
    let (host, mut ada, _bjorn, c) = people("sync-both").await;
    let b = second_device(&host, &mut ada, "sync-both").await;
    let a = start(&ada).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    for client in [&a, &b] {
        tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
            .await
            .expect("the first fetch ran")
            .unwrap();
    }
    let http = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    assert_eq!(section_version(&http, SETTINGS).await, None);
    b.sync_hold_nudges(true);

    let mute = format!("notify.mute.channel.{}", ch.hex());
    a.notify().set_channel_muted(ch, true).unwrap();
    b.notify().set_default(DefaultChoice::Nothing).unwrap();
    for client in [&a, &b] {
        client.sync().settled().await.unwrap();
    }
    upload_now(&a).await;
    assert_eq!(
        section_version(&http, SETTINGS).await,
        Some(1),
        "a wrote first"
    );
    // B has not fetched A's copy: it writes with If-None-Match *, is refused, merges A's copy and writes again.
    upload_now(&b).await;
    assert_eq!(
        section_version(&http, SETTINGS).await,
        Some(2),
        "b wrote over a's copy after the 409"
    );

    b.sync_hold_nudges(false);
    let (ca, cb) = (a.core_handle(), b.core_handle());
    for (who, client, core) in [("a", &a, &ca), ("b", &b, &cb)] {
        after_passes(client, &format!("{who} to hold both changes"), || {
            setting(core, &mute) == Some(Some("1".into()))
                && setting(core, "notify.default") == Some(Some("nothing".into()))
        })
        .await;
    }
}

/// Final review C1 + I3: a device upgraded from a release before account sync, which kept K_backup (signup or recovery
/// since alpha.11), holds a block, a verification and a channel mute from before sync. When its engine first starts,
/// they are seeded and reach the other device, and its own pre-existing mute joins the account's record instead of
/// being replaced by it (the other device's earlier change stays too).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn what_a_device_held_before_sync_reaches_the_other_device() {
    let (host, mut ada, bjorn, c) = people("sync-seed").await;
    let b = second_device(&host, &mut ada, "sync-seed").await;
    let bjorn_id = UserId(bjorn.user_id);

    // A runs as an older release did: no sync (K_backup set aside), nothing recorded for the account.
    let k_backup: Vec<u8> = {
        let conn = dilla_client::store::open_connection(&ada.cfg, ada.kc.as_ref()).unwrap();
        let c = lock(&conn);
        let v = c
            .query_row("SELECT v FROM app_meta WHERE k = 'k_backup'", [], |r| {
                r.get(0)
            })
            .unwrap();
        c.execute("DELETE FROM app_meta WHERE k = 'k_backup'", [])
            .unwrap();
        v
    };
    let a = start(&ada).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(ch).await.unwrap().expect("a opens #general");
    b.open_channel(ch).await.unwrap().expect("b opens #general");
    a.trust().start();
    b.trust().start();
    // Björn posts, so both devices pin his key.
    let poster = start(&bjorn).await;
    general(&poster, c).await;
    poster
        .open_channel(ch)
        .await
        .unwrap()
        .expect("bjorn opens #general");
    let hello = ["hello".to_owned()];
    posts(&a, &poster, ch, &hello).await;
    wait_for(&b, WAIT, "b to pin bjorn", |s| {
        seq_of(s, ch, "hello").is_some() && s.trust.contact(bjorn_id).is_some()
    })
    .await;
    let s = wait_for(&a, WAIT, "a to pin bjorn", |s| {
        s.trust.contact(bjorn_id).is_some()
    })
    .await;
    let umk = s.trust.contact(bjorn_id).unwrap().umk.clone();
    a.trust()
        .verify(bjorn_id, umk)
        .await
        .unwrap()
        .expect("a verifies bjorn");
    a.blocks()
        .block(bjorn_id)
        .await
        .unwrap()
        .expect("a blocks bjorn");
    a.notify().set_channel_muted(ch, true).unwrap();
    a.sync().settled().await.unwrap();
    assert_eq!(a.sync().setting_records(), 0, "nothing recorded while off");
    a.halt();
    drop(a);

    // Meanwhile B changes a setting of the account's.
    tokio::time::timeout(WAIT, b.sync_reports().wait_for(|r| r.passes >= 1))
        .await
        .expect("b's first fetch ran")
        .unwrap();
    b.notify().set_default(DefaultChoice::Nothing).unwrap();
    b.sync().settled().await.unwrap();
    upload_now(&b).await;

    // The upgrade: the store holds no account entry (as a release before sync left it), and K_backup again.
    {
        let conn = dilla_client::store::open_connection(&ada.cfg, ada.kc.as_ref()).unwrap();
        let c = lock(&conn);
        c.execute_batch(
            "DELETE FROM app_sync_keys; DELETE FROM app_sync_dirty; \
             DELETE FROM app_meta WHERE k IN ('sync_keys_v1', 'sync_settings_seeded_v1');",
        )
        .unwrap();
        c.execute(
            "INSERT INTO app_meta (k, v) VALUES ('k_backup', ?1)",
            [&k_backup],
        )
        .unwrap();
    }
    let a = start(&ada).await;
    general(&a, c).await;
    let prefs = a.prefs();
    wait_for(&a, WAIT, "a to take b's earlier change", |_| {
        prefs.get::<String>("notify.default").as_deref() == Some("nothing")
    })
    .await;
    upload_now(&a).await;

    let (mute, cb) = (format!("notify.mute.channel.{}", ch.hex()), b.core_handle());
    let b_prefs = b.prefs();
    wait_for(
        &b,
        WAIT,
        "b to hold a's block, verification and mute",
        |s| {
            blocks(&cb, &bjorn.user_id)
                && s.trust.contact(bjorn_id).is_some_and(|t| t.verified)
                && is_muted(&b_prefs, ch, Some(CommunityId(c)))
        },
    )
    .await;
    assert_eq!(
        setting(&a.core_handle(), &mute),
        Some(Some("1".into())),
        "a's own mute is in its record"
    );
    assert!(is_muted(&prefs, ch, Some(CommunityId(c))), "and still on a");
    assert_eq!(
        prefs.get::<String>("notify.default").as_deref(),
        Some("nothing"),
        "b's change stays"
    );
}

/// A reads #general; after A's tick, B's unread for it is 0, on the op 13 nudge alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_second_device_sees_a_read_marker_after_the_nudge() {
    let (host, mut ada, bjorn, c) = people("sync-read").await;
    let b = second_device(&host, &mut ada, "sync-read").await;
    let a = start(&ada).await;
    let poster = start(&bjorn).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    general(&poster, c).await;
    a.open_channel(ch).await.unwrap().expect("a opens #general");
    b.open_channel(ch).await.unwrap().expect("b opens #general");
    poster
        .open_channel(ch)
        .await
        .unwrap()
        .expect("bjorn opens #general");
    let bodies = ["one".to_owned(), "two".to_owned(), "three".to_owned()];
    posts(&a, &poster, ch, &bodies).await;
    wait_for(&b, WAIT, "b to count three unread", |s| {
        s.unread_of(ch) == 3
    })
    .await;

    a.focus(Some(ch));
    wait_for(&a, WAIT, "a to read #general", |s| s.unread_of(ch) == 0).await;
    a.sync_tick_now();
    wait_for(&b, WAIT, "b's unread to follow a's read", |s| {
        s.unread_of(ch) == 0
    })
    .await;
}

/// A device that does not hold K_backup never starts the engine: its status stays `Off`, and nothing it changes
/// reaches the instance.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_device_without_the_key_never_syncs() {
    let (_host, ada, bjorn, _c) = people("sync-off").await;
    // An older release's device: its store has no K_backup.
    {
        let conn = dilla_client::store::open_connection(&ada.cfg, ada.kc.as_ref()).unwrap();
        lock(&conn)
            .execute("DELETE FROM app_meta WHERE k = 'k_backup'", [])
            .unwrap();
    }
    let a = start(&ada).await;
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 1))
        .await
        .expect("the first ready's backup pass decided")
        .unwrap();
    assert_eq!(a.sync_status(), SyncStatus::Off);

    a.blocks()
        .block(UserId(bjorn.user_id))
        .await
        .unwrap()
        .expect("a blocks bjorn");
    a.sync_tick_now();
    // A later ready decides again, and still nothing starts.
    a.disconnect();
    a.reconnect();
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 2))
        .await
        .expect("the second ready's backup pass decided")
        .unwrap();
    assert_eq!(a.sync_status(), SyncStatus::Off);
    assert_eq!(a.sync_reports().borrow().passes, 0, "no pass ever ran");
}

/// Review Minor 1: both devices change the same section. B holds its fetches back, so it writes over A's block without
/// having fetched it: the real instance's compare-and-swap refuses B (409), B merges A's copy and writes again, and both
/// end with both blocks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_devices_changing_one_section_at_once_both_keep_their_change() {
    let (host, mut ada, bjorn, _c) = people("sync-same").await;
    let b = second_device(&host, &mut ada, "sync-same").await;
    let a = start(&ada).await;
    for client in [&a, &b] {
        tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
            .await
            .expect("the first fetch ran")
            .unwrap();
    }
    let http = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    assert_eq!(section_version(&http, BLOCKS).await, None);
    b.sync_hold_nudges(true);

    a.blocks()
        .block(UserId(bjorn.user_id))
        .await
        .unwrap()
        .expect("a blocks bjorn");
    upload_now(&a).await;
    assert_eq!(
        section_version(&http, BLOCKS).await,
        Some(1),
        "a wrote first"
    );

    // B has not fetched A's copy: it writes with If-None-Match *, is refused, merges A's copy and writes again.
    let other = [0x5e; 16];
    b.blocks()
        .block(UserId(other))
        .await
        .unwrap()
        .expect("b blocks another user");
    upload_now(&b).await;
    assert_eq!(
        section_version(&http, BLOCKS).await,
        Some(2),
        "b wrote over a's copy"
    );
    let (ca, cb) = (a.core_handle(), b.core_handle());
    assert!(
        blocks(&cb, &bjorn.user_id) && blocks(&cb, &other),
        "b holds both blocks"
    );

    b.sync_hold_nudges(false);
    after_passes(&a, "a to hold both blocks", || {
        blocks(&ca, &bjorn.user_id) && blocks(&ca, &other)
    })
    .await;
}

/// Runs an upload pass of `client` now and waits for an upload pass that started after this call to end (a fetch pass,
/// or an upload pass already under way, does not count).
async fn upload_now(client: &Client) {
    let mut reports = client.sync_reports();
    let started = reports.borrow_and_update().uploads_started;
    client.sync_tick_now();
    tokio::time::timeout(WAIT, reports.wait_for(|r| r.uploads > started))
        .await
        .expect("the upload pass ended")
        .unwrap();
}

/// Ruling R16: device C writes the read markers and is then revoked; A, which never opened C's copy, finds it written
/// by a revoked device, rewrites it from its own state at the served version + 1 on its next tick, and B then follows
/// A's marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_kind_last_written_by_a_revoked_device_is_rewritten() {
    let (host, mut ada, bjorn, c) = people("sync-revoked").await;
    let b = second_device(&host, &mut ada, "sync-revoked-b").await;
    let cdev = second_device(&host, &mut ada, "sync-revoked-c").await;
    let a = start(&ada).await;
    let poster = start(&bjorn).await;
    let ch = general(&a, c).await;
    for client in [&b, &cdev, &poster] {
        general(client, c).await;
    }
    for client in [&a, &b, &cdev, &poster] {
        client
            .open_channel(ch)
            .await
            .unwrap()
            .expect("#general opens");
    }
    let bodies = ["one".to_owned(), "two".to_owned(), "three".to_owned()];
    let seqs = posts(&cdev, &poster, ch, &bodies).await;
    for (who, client) in [("a", &a), ("b", &b)] {
        wait_for(client, WAIT, &format!("{who} to count three unread"), |s| {
            s.unread_of(ch) == 3
        })
        .await;
    }

    // A is away while C writes its markers (only the first post read), so A never opens C's copy.
    a.disconnect();
    let c_core = cdev.core_handle();
    let group = GroupRow::decode_all(&lock(&c_core).groups().unwrap())
        .unwrap()
        .into_iter()
        .find(|g| g.kind == 0 && g.target_id == ch.0)
        .expect("c holds #general's text group")
        .group_id;
    lock(&c_core).mark_read(&group, seqs[0], now_s()).unwrap();
    cdev.sync_tick_now();
    wait_for(&b, WAIT, "b to follow c's marker", |s| s.unread_of(ch) == 2).await;
    let http = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    let served = section_version(&http, READ).await.expect("c's copy");

    // B revokes C.
    let c_id = cdev.state().borrow().account.device_id.expect("c's id");
    b.devices()
        .revoke(
            c_id,
            Some(zeroize::Zeroizing::new(ada.recovery_key.clone())),
        )
        .await
        .expect("the client answers")
        .expect("b revokes c");
    drop(cdev);

    // A comes back (its ready reads the revoking list), reads #general, and ticks.
    let (readies, passes) = {
        let r = a.sync_reports().borrow().clone();
        (r.readies, r.passes)
    };
    a.reconnect();
    tokio::time::timeout(
        WAIT,
        a.sync_reports()
            .wait_for(|r| r.readies > readies && r.passes > passes),
    )
    .await
    .expect("a's ready after coming back")
    .unwrap();
    a.focus(Some(ch));
    wait_for(&a, WAIT, "a to read #general", |s| s.unread_of(ch) == 0).await;
    a.sync_tick_now();
    wait_for(&b, WAIT, "b's unread to follow a's rewrite", |s| {
        s.unread_of(ch) == 0
    })
    .await;
    assert_eq!(
        section_version(&http, READ).await,
        Some(served + 1),
        "a wrote over the revoked device's copy at the served version + 1"
    );
}

// ---- Task 8: synced settings applied here, and turning sync on ----------------------------------------------------

/// The instance prefs value of `key` on `client`.
fn pref(client: &Client, key: &str) -> Option<String> {
    client.prefs().get::<String>(key)
}

/// Deletes K_backup from `person`'s store: the device is one an older release enrolled, and sync is off on it.
fn forget_k_backup(person: &Person) {
    let conn = dilla_client::store::open_connection(&person.cfg, person.kc.as_ref()).unwrap();
    lock(&conn)
        .execute("DELETE FROM app_meta WHERE k = 'k_backup'", [])
        .unwrap();
}

/// A mutes #general and uploads; B, on the op 13 nudge alone, has #general muted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_synced_mute_mutes_the_channel_here() {
    let (host, mut ada, _bjorn, c) = people("sync-mute").await;
    let b = second_device(&host, &mut ada, "sync-mute").await;
    let a = start(&ada).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(ch).await.unwrap().expect("a opens #general");
    b.open_channel(ch).await.unwrap().expect("b opens #general");
    for client in [&a, &b] {
        tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
            .await
            .expect("the first fetch ran")
            .unwrap();
    }
    let prefs = b.prefs();
    assert!(!is_muted(&prefs, ch, Some(CommunityId(c))));

    a.notify().set_channel_muted(ch, true).unwrap();
    a.sync().settled().await.unwrap();
    upload_now(&a).await;
    wait_for(&b, WAIT, "b to have #general muted", |_| {
        is_muted(&prefs, ch, Some(CommunityId(c)))
    })
    .await;
}

/// B applies A's synced settings without recording them again: B records nothing, and its settings section stays
/// clean, while A recorded each change once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn applying_a_synced_setting_does_not_record_it_again() {
    let (host, mut ada, _bjorn, c) = people("sync-echo").await;
    let b = second_device(&host, &mut ada, "sync-echo").await;
    let a = start(&ada).await;
    let ch = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(ch).await.unwrap().expect("a opens #general");
    b.open_channel(ch).await.unwrap().expect("b opens #general");
    for client in [&a, &b] {
        tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
            .await
            .expect("the first fetch ran")
            .unwrap();
    }

    a.notify().set_channel_muted(ch, true).unwrap();
    a.notify().set_default(DefaultChoice::Nothing).unwrap();
    a.profile()
        .set_density(DensitySetting::Compact)
        .await
        .unwrap()
        .expect("a sets compact");
    a.voice_prefs()
        .set(Setting::PttChord(Some("ctrl-space".into())))
        .unwrap();
    // The app's mute key, as the desktop's Settings -> Keyboard records it (ruling R20).
    a.sync().record_key(VoiceAction::Mute, Some("ctrl-alt-f9"));
    // Set again: the entry holds it already, so nothing more is recorded.
    a.notify().set_default(DefaultChoice::Nothing).unwrap();
    // The records are queued: wait for them before counting and uploading.
    a.sync().settled().await.unwrap();
    assert_eq!(a.sync().setting_records(), 5, "a recorded each change once");
    upload_now(&a).await;

    let mute = format!("notify.mute.channel.{}", ch.hex());
    let s = wait_for(&b, WAIT, "b to apply a's settings", |s| {
        s.profile.density == DensitySetting::Compact
            && pref(&b, &mute).as_deref() == Some("1")
            && pref(&b, "notify.default").as_deref() == Some("nothing")
            && pref(&b, "voice.pttChord").as_deref() == Some("ctrl-space")
            && s.voice_prefs.synced_keys.mute.value == Some(Some("ctrl-alt-f9".into()))
    })
    .await;
    assert_eq!(s.profile.density, DensitySetting::Compact);
    assert_eq!(
        s.voice_prefs.synced_keys.deafen.value, None,
        "only what was synced"
    );
    b.sync().settled().await.unwrap();
    assert_eq!(
        b.sync().setting_records(),
        0,
        "b records nothing it applied"
    );
    assert!(
        !dirty(&b.core_handle()).contains(&SETTINGS),
        "b's settings section is not dirty"
    );
}

/// A device an older release enrolled (no K_backup): a short key and a wrong key are refused with their codes, and
/// sync stays off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn turning_sync_on_with_a_wrong_key_says_so_and_stays_off() {
    let (_host, ada, bjorn, _c) = people("sync-wrong").await;
    forget_k_backup(&ada);
    let a = start(&ada).await;
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 1))
        .await
        .expect("the first ready's backup pass decided")
        .unwrap();
    assert_eq!(a.sync().status(), SyncStatus::Off);

    assert_eq!(
        a.sync().turn_on("ABCD-EFGH").await.unwrap(),
        Err(SyncError::KeyLength)
    );
    // Björn's key is well formed, but it does not open Ada's state object.
    assert_eq!(
        a.sync().turn_on(&bjorn.recovery_key).await.unwrap(),
        Err(SyncError::WrongKey)
    );
    assert_eq!(SyncError::WrongKey.to_string(), "E_RECOVERY_KEY");
    assert_eq!(a.sync().status(), SyncStatus::Off);
    assert!(
        !lock(&a.core_handle()).k_backup_held().unwrap(),
        "no key kept"
    );
}

/// A stored root that is not this account's does not stop turning sync on: that opens the state object, which the
/// devices keep right. The desktop's "Turn on sync" dialog asks for the key on this ground.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_foreign_root_does_not_stop_turning_sync_on() {
    let (_host, ada, bjorn, _c) = people("sync-root").await;
    // Björn's root object stands where Ada's was; her state object is untouched.
    let db = dilla_client::testing::host::repo_root().join(format!(
        "target/slice-test-host-sync-root-{}/dilla.db",
        std::process::id()
    ));
    let (to, from) = (ada.user_id, bjorn.user_id);
    let swapped = tokio::task::spawn_blocking(move || {
        let db = rusqlite::Connection::open(db).unwrap();
        db.busy_timeout(Duration::from_secs(10)).unwrap();
        db.execute(
            "UPDATE backups SET blob_id = (SELECT blob_id FROM backups WHERE kind = 0 AND user_id = ?2) \
             WHERE kind = 0 AND user_id = ?1",
            rusqlite::params![to.as_slice(), from.as_slice()],
        )
        .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(swapped, 1, "Ada's root row");
    forget_k_backup(&ada);
    let a = start(&ada).await;
    wait_for(&a, WAIT, "the mismatch published", |s| {
        s.profile.root_mismatch
    })
    .await;
    assert_eq!(a.sync().status(), SyncStatus::Off);
    a.sync()
        .turn_on(&ada.recovery_key)
        .await
        .unwrap()
        .expect("the right key turns sync on");
    assert!(a.backup_root_mismatch(), "with the root still foreign");
}

/// A device without K_backup turns sync on with the recovery key: the account's record is fetched at once (no nudge,
/// no tick) and applied, the account's newer settings win over the ones this device held, and a setting only this
/// device held joins the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn turning_sync_on_pulls_the_record_at_once() {
    let (host, mut ada, _bjorn, c) = people("sync-on").await;
    let b = second_device(&host, &mut ada, "sync-on").await;
    let ch = general(&b, c).await;
    b.open_channel(ch).await.unwrap().expect("b opens #general");
    tokio::time::timeout(WAIT, b.sync_reports().wait_for(|r| r.passes >= 1))
        .await
        .expect("b's first fetch ran")
        .unwrap();
    b.notify().set_channel_muted(ch, true).unwrap();
    b.notify().set_default(DefaultChoice::Nothing).unwrap();
    b.sync().settled().await.unwrap();
    upload_now(&b).await;

    forget_k_backup(&ada);
    let a = start(&ada).await;
    general(&a, c).await;
    a.open_channel(ch).await.unwrap().expect("a opens #general");
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 1))
        .await
        .expect("the first ready's backup pass decided")
        .unwrap();
    assert_eq!(a.sync().status(), SyncStatus::Off);
    // Set while sync is off: the account's newer default must win over it; the push-to-talk key is this device's own.
    a.notify().set_default(DefaultChoice::Everything).unwrap();
    a.voice_prefs()
        .set(Setting::PttChord(Some("ctrl-space".into())))
        .unwrap();
    a.sync().settled().await.unwrap();
    assert_eq!(
        a.sync().setting_records(),
        0,
        "nothing is recorded while off"
    );

    a.sync()
        .turn_on(&ada.recovery_key.to_lowercase())
        .await
        .unwrap()
        .expect("sync turns on");
    let prefs = a.prefs();
    wait_for(&a, WAIT, "a to apply the account's record", |_| {
        is_muted(&prefs, ch, Some(CommunityId(c)))
            && prefs.get::<String>("notify.default").as_deref() == Some("nothing")
    })
    .await;
    assert_ne!(a.sync().status(), SyncStatus::Off);
    assert_eq!(
        setting(&a.core_handle(), "voice.pttChord"),
        Some(Some("ctrl-space".into())),
        "the device's own setting joins the record"
    );
    assert_eq!(pref(&a, "voice.pttChord").as_deref(), Some("ctrl-space"));
}

/// The version of the instance's copy of section `kind`, `None` when none is stored.
async fn section_version(http: &ReqwestHttp, kind: u8) -> Option<u64> {
    let reply = http
        .call::<r::GetSection>(&[&kind.to_string()], NoBody)
        .await
        .expect("get section");
    if reply.status == 404 {
        return None;
    }
    Some(
        decode_strict(&reply.body, |d| {
            d.array_len()?;
            d.bytes()?;
            d.uint()?;
            d.uint()
        })
        .expect("[object, created, version]"),
    )
}
