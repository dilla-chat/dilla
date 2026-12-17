//! Wire 10's call state (share quality badge Tasks 1b and 3): a screen share's quality (kind 1), and the screen shares a
//! device watches (kind 2, [`crate::features::watching`]), travel to the call's other devices as MLS application
//! messages in the call's own group, upload class 6 (`ClientCore::call_state_send`, `call_watching_send`, protocol/04 §
//! Call state payload). Nothing of it goes into LiveKit metadata, attributes or track names.
//!
//! - **Receiving** ([`receive`]): a call state the core accepted (well formed, from a validated non-Bot leaf of the call
//!   group that uploaded it) is taken when it is the own call's group. A quality must name the sender's own stream and
//!   lands in [`VoiceState::share_settings`]; the entry goes when its device stops sharing, leaves the call's roster,
//!   or this device leaves the call ([`prune_stopped`], [`prune_roster`]). Each stream keeps its newest by the sender's
//!   counter. A watched set goes to [`crate::features::watching::take`]. What a joining device reads before its call
//!   is in is kept ([`MAX_PENDING`] at most) and taken once it is ([`take_pending`]).
//! - **Sending** ([`Pacer`]): the device that shares says its published quality when the share starts, when its quality
//!   changes, and whenever the call group's epoch moves while it shares (anyone who joined can read only the epochs
//!   from their join on). A repeat follows a start, and each new epoch, by [`CONFIRM_AFTER`]: for a viewer whose stream
//!   restarted after the first one landed, or whose first read raced its own join. Every device says its watched set
//!   when it changes, and again [`CONFIRM_AFTER`] after each new epoch while it is not empty. Both kinds keep under the
//!   instance's limit of [`BURST`] per [`WINDOW`] with one bucket of their own.
//!
//! Nothing here logs a height, a rate, an id, a name or who watches.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::calls::CallPhase;
use crate::client::Inner;
use crate::gateway::frames::Value;
use crate::state::voice::{PendingCallState, ReceivedShare, ShareSetting, VoiceState};
use crate::state::{AppState, DeviceId, UserId};
use crate::sync::assets::upload_of;
use crate::sync::timeline::{CallStateBody, CallStateRow};

/// The call state's kind for a screen share's quality.
pub const KIND_SHARE_QUALITY: u64 = 1;
/// The instance's limit: this many call states per device ([`WINDOW`]).
pub const BURST: u32 = 4;
pub const WINDOW: Duration = Duration::from_secs(10);
/// A started share says its quality again after this long; a watched set is said again this long after a new epoch.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(3);
/// The highest height and rate a receiver takes (the core refuses more already).
const MAX_HEIGHT: u64 = 8640;
const MAX_FPS: u64 = 240;
/// The most call states kept while the own call joins.
pub const MAX_PENDING: usize = 16;

/// Takes a call state the core accepted from `group` into `v`, the `n`th taken: only for the own call's group. A
/// quality must come from the stream's owner, within the limits, newer than the stream's newest; a watched set goes to
/// [`crate::features::watching::take`]. Whether it was taken. One that comes while the own call is joining is kept for
/// it ([`take_pending`]).
pub fn receive(v: &mut VoiceState, group: [u8; 16], row: &CallStateRow, n: u64) -> bool {
    if let CallStateBody::Quality {
        stream,
        height,
        fps,
    } = &row.body
        && (*stream != row.sender_device
            || !(1..=MAX_HEIGHT).contains(height)
            || !(1..=MAX_FPS).contains(fps))
    {
        return false;
    }
    let call = &v.call;
    if call.phase == CallPhase::In && call.group_id == Some(group) {
        return take(v, row, n);
    }
    if matches!(call.phase, CallPhase::Joining | CallPhase::WaitingForRemove) {
        if v.pending_call_states.len() >= MAX_PENDING {
            v.pending_call_states.remove(0);
        }
        v.pending_call_states.push(PendingCallState {
            group,
            row: row.clone(),
            received: n,
        });
    }
    false
}

/// Puts one call state of the own call's group in: a quality unless its stream has a newer one, a watched set as
/// [`crate::features::watching::take`] rules.
fn take(v: &mut VoiceState, row: &CallStateRow, received: u64) -> bool {
    let (height, fps) = match &row.body {
        CallStateBody::Watching { streams } => {
            return crate::features::watching::take(
                v,
                row.sender_user,
                row.sender_device,
                streams,
                row.seq,
            );
        }
        CallStateBody::Quality { height, fps, .. } => (*height, *fps),
    };
    let device = DeviceId(row.sender_device);
    if v.share_settings
        .get(&device)
        .is_some_and(|had| had.seq >= row.seq)
    {
        return false;
    }
    v.share_settings.insert(
        device,
        ReceivedShare {
            setting: ShareSetting {
                height: height as u16,
                fps: fps as u8,
            },
            received,
            seq: row.seq,
        },
    );
    true
}

/// The own call is in: what was kept while it joined is taken, its own group's only, in the order it came; the rest is
/// dropped.
pub fn take_pending(v: &mut VoiceState) {
    let kept = std::mem::take(&mut v.pending_call_states);
    if v.call.phase != CallPhase::In {
        return;
    }
    let group = v.call.group_id;
    for p in kept.iter().filter(|p| group == Some(p.group)) {
        take(v, &p.row, p.received);
    }
}

/// The devices whose screen stream stopped arriving (in `before`, not in `now`) lose their setting: a share that
/// restarts says its quality again, and none of the old one stays. The watched sets forget a stopped stream once it
/// has been gone more than 2 s (`at` is now): a quick restart under the same key keeps its watchers.
pub fn prune_stopped(
    v: &mut VoiceState,
    before: &BTreeSet<DeviceId>,
    now: &BTreeSet<DeviceId>,
    at: Instant,
) {
    for d in before.difference(now) {
        v.share_settings.remove(d);
        crate::features::watching::stream_stopped(v, *d, at);
    }
    for d in now.difference(before) {
        crate::features::watching::stream_started(v, *d, at);
    }
    // An update that moved nothing still forgets what has been gone long enough.
    crate::features::watching::sweep(v, at);
}

/// Only devices in the call group's roster keep a setting, or a watched set.
pub fn prune_roster(v: &mut VoiceState) {
    let roster: BTreeSet<DeviceId> = v.call.roster.iter().map(|(_, d, _)| *d).collect();
    v.share_settings.retain(|d, _| roster.contains(d));
    crate::features::watching::prune_roster(v);
}

/// What one send says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Kind 1: the own share's quality.
    Quality(ShareSetting),
    /// Kind 2: the screen streams this device watches, ascending.
    Watching(Vec<[u8; 16]>),
}

/// A send the pacer asks for: this into this call group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Send {
    pub group: [u8; 16],
    pub what: What,
}

/// What the pacer wants next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Send(Send),
    /// Nothing until then (or until something changes).
    Wait(Instant),
    /// Nothing until something changes.
    Idle,
}

/// When the own share's quality and the own watched set are sent ([`Pacer::next`]). A quality: on a start or a change,
/// on each new epoch of the call group while sharing, once more [`CONFIRM_AFTER`] a start. A watched set: on a change,
/// and once more [`CONFIRM_AFTER`] each new epoch while it is not empty. Never faster than the instance's limit, which
/// both share.
#[derive(Debug)]
pub struct Pacer {
    want: Option<ShareSetting>,
    /// What was sent last: the call group, its epoch then, the setting.
    sent: Option<([u8; 16], u64, ShareSetting)>,
    confirm_at: Option<Instant>,
    /// The watched set to say (ascending, no repeat).
    watch_want: Vec<[u8; 16]>,
    /// The watched set said last: the call group, its epoch then, the set.
    watch_sent: Option<([u8; 16], u64, Vec<[u8; 16]>)>,
    watch_confirm_at: Option<Instant>,
    /// Which kind the last send was ([`Pacer::failed`]).
    last_watching: bool,
    /// The last watched set did not go out: it is said again, an empty one too.
    watch_owed: bool,
    /// The bucket: the milliseconds of credit held (a full bucket is [`WINDOW`]; a send costs `WINDOW / BURST`), as of
    /// `at`.
    level_ms: u64,
    at: Option<Instant>,
}

impl Default for Pacer {
    fn default() -> Self {
        Self {
            want: None,
            sent: None,
            confirm_at: None,
            watch_want: Vec::new(),
            watch_sent: None,
            watch_confirm_at: None,
            last_watching: false,
            watch_owed: false,
            level_ms: WINDOW.as_millis() as u64,
            at: None,
        }
    }
}

impl Pacer {
    fn cost_ms() -> u64 {
        WINDOW.as_millis() as u64 / u64::from(BURST)
    }

    fn refill(&mut self, now: Instant) {
        if let Some(at) = self.at {
            let gained = now.saturating_duration_since(at).as_millis() as u64;
            self.level_ms = (self.level_ms + gained).min(WINDOW.as_millis() as u64);
        }
        self.at = Some(now);
    }

    /// The own share's published quality now (`None`: no screen share runs).
    pub fn set(&mut self, want: Option<ShareSetting>, now: Instant) {
        if want == self.want {
            return;
        }
        if self.want.is_none() && want.is_some() {
            self.confirm_at = Some(now + CONFIRM_AFTER);
        }
        if want.is_none() {
            self.confirm_at = None;
            self.sent = None;
        }
        self.want = want;
    }

    /// The screen streams this device watches now (any order; a repeat counts once, and past 16 the rest are left out).
    pub fn set_watching(&mut self, mut streams: Vec<[u8; 16]>) {
        streams.sort_unstable();
        streams.dedup();
        streams.truncate(crate::features::watching::MAX_STREAMS);
        self.watch_want = streams;
    }

    /// Whether the quality is due at `now` in the call group `group` at `epoch`.
    fn quality_due(&self, now: Instant, group: [u8; 16], epoch: u64) -> bool {
        let Some(setting) = self.want else {
            return false;
        };
        self.confirm_at.is_some_and(|at| now >= at) || self.sent != Some((group, epoch, setting))
    }

    /// Whether the watched set is due at `now` in the call group `group` at `epoch`. A new epoch of the same call sets
    /// its repeat while the set last said is not empty.
    fn watching_due(&mut self, now: Instant, group: [u8; 16], epoch: u64) -> bool {
        if self.watch_owed {
            return true;
        }
        match &mut self.watch_sent {
            Some((g, e, said)) if *g == group => {
                if *e != epoch {
                    *e = epoch;
                    if !said.is_empty() {
                        self.watch_confirm_at = Some(now + CONFIRM_AFTER);
                    }
                }
                *said != self.watch_want || self.watch_confirm_at.is_some_and(|at| now >= at)
            }
            _ => {
                self.watch_sent = None;
                self.watch_confirm_at = None;
                !self.watch_want.is_empty()
            }
        }
    }

    /// What to do at `now` in the call `call` (its group and epoch; `None`: not in a call). A [`Next::Send`] is taken
    /// as sent; [`Pacer::failed`] undoes that.
    pub fn next(&mut self, now: Instant, call: Option<([u8; 16], u64)>) -> Next {
        let Some((group, epoch)) = call else {
            // Leaving says nothing: the others drop this device's set with the roster. The set goes with the call: an
            // old call's set never reaches the next one.
            self.watch_want.clear();
            self.watch_sent = None;
            self.watch_confirm_at = None;
            self.watch_owed = false;
            return Next::Idle;
        };
        let quality = self.quality_due(now, group, epoch);
        let watching = self.watching_due(now, group, epoch);
        if !quality && !watching {
            let quality_at = self.want.and(self.confirm_at);
            return match (quality_at, self.watch_confirm_at) {
                (Some(a), Some(b)) => Next::Wait(a.min(b)),
                (Some(a), None) | (None, Some(a)) => Next::Wait(a),
                (None, None) => Next::Idle,
            };
        }
        self.refill(now);
        let cost = Self::cost_ms();
        if self.level_ms < cost {
            return Next::Wait(now + Duration::from_millis(cost - self.level_ms));
        }
        self.level_ms -= cost;
        self.last_watching = !quality;
        if quality {
            let setting = self.want.unwrap_or(ShareSetting { height: 0, fps: 0 });
            let confirm = self.confirm_at.is_some_and(|at| now >= at);
            // A new epoch of the same call (someone joined): confirmed once more, after the joiner's first read.
            let joined = self.sent.is_some_and(|(g, e, _)| g == group && e != epoch);
            self.sent = Some((group, epoch, setting));
            if joined {
                self.confirm_at = Some(now + CONFIRM_AFTER);
            } else if confirm {
                self.confirm_at = None;
            }
            return Next::Send(Send {
                group,
                what: What::Quality(setting),
            });
        }
        let set = self.watch_want.clone();
        self.watch_sent = Some((group, epoch, set.clone()));
        self.watch_confirm_at = None;
        self.watch_owed = false;
        Next::Send(Send {
            group,
            what: What::Watching(set),
        })
    }

    /// The last send did not go out: it is owed again (its credit is spent: the instance may have counted it).
    pub fn failed(&mut self) {
        if self.last_watching {
            // Owed as it was, the empty set ("stopped watching") too.
            self.watch_owed = true;
        } else {
            self.sent = None;
        }
    }
}

/// The sender's counter after `last`, at the wall clock `now_ms`: the clock's milliseconds, and never less than one
/// more than the last (a clock set back, two sends in one millisecond).
pub fn next_seq(last: u64, now_ms: u64) -> u64 {
    now_ms.max(last.saturating_add(1))
}

/// The sender of one client: its pacer, the wake its loop waits on, its counter.
struct Sender {
    pacer: Mutex<Pacer>,
    wake: Notify,
    seq: std::sync::atomic::AtomicU64,
}

type Registry = Mutex<Vec<(Weak<Inner>, Arc<Sender>)>>;

/// `inner`'s sender, and whether it was just made (its loop is then started).
fn sender(inner: &Arc<Inner>) -> (Arc<Sender>, bool) {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    let mut reg = REGISTRY
        .get_or_init(Registry::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reg.retain(|(w, _)| w.strong_count() > 0);
    let me = Arc::downgrade(inner);
    if let Some((_, s)) = reg.iter().find(|(w, _)| w.ptr_eq(&me)) {
        return (s.clone(), false);
    }
    let s = Arc::new(Sender {
        pacer: Mutex::new(Pacer::default()),
        wake: Notify::new(),
        seq: std::sync::atomic::AtomicU64::new(0),
    });
    reg.push((me, s.clone()));
    (s, true)
}

fn lock(p: &Mutex<Pacer>) -> std::sync::MutexGuard<'_, Pacer> {
    p.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The own call as the pacer reads it: its group and epoch while it is in.
fn own_call(s: &AppState) -> Option<([u8; 16], u64)> {
    let c = &s.voice.call;
    if c.phase != CallPhase::In {
        return None;
    }
    Some((c.group_id?, c.epoch?))
}

/// Changes `inner`'s pacer, starting its loop the first time, and wakes it.
fn with_pacer(inner: &Arc<Inner>, change: impl FnOnce(&mut Pacer)) {
    let (s, new) = sender(inner);
    change(&mut lock(&s.pacer));
    if new {
        let weak = Arc::downgrade(inner);
        let states = inner.states();
        let s2 = s.clone();
        inner.runtime().spawn(run(weak, states, s2));
    }
    s.wake.notify_one();
}

/// The own share's published quality changed (`None`: it stopped).
pub(crate) fn set_own(inner: &Arc<Inner>, want: Option<ShareSetting>) {
    with_pacer(inner, |p| p.set(want, Instant::now()));
}

/// The screen streams this device watches now (already steady: the caller waited out its own changes).
pub(crate) fn set_watching(inner: &Arc<Inner>, streams: Vec<[u8; 16]>) {
    with_pacer(inner, |p| p.set_watching(streams));
}

/// The sender's loop: it lives as long as its client.
async fn run(
    inner: Weak<Inner>,
    mut states: tokio::sync::watch::Receiver<Arc<AppState>>,
    s: Arc<Sender>,
) {
    loop {
        let call = own_call(&states.borrow_and_update());
        let next = lock(&s.pacer).next(Instant::now(), call);
        match next {
            Next::Send(send) => {
                let Some(inner) = inner.upgrade() else { return };
                if !post(&inner, &s, send).await {
                    lock(&s.pacer).failed();
                    // A refused send waits for the next change, or a second.
                    let _ = tokio::time::timeout(Duration::from_secs(1), s.wake.notified()).await;
                }
                continue;
            }
            Next::Wait(at) => {
                let left = at.saturating_duration_since(Instant::now());
                tokio::select! {
                    () = tokio::time::sleep(left) => {}
                    () = s.wake.notified() => {}
                    r = states.changed() => if r.is_err() { return },
                }
            }
            Next::Idle => {
                tokio::select! {
                    () = s.wake.notified() => {}
                    r = states.changed() => if r.is_err() { return },
                }
            }
        }
        if inner.strong_count() == 0 {
            return;
        }
    }
}

/// Seals and posts one call state; whether the instance took it.
async fn post(inner: &Arc<Inner>, s: &Sender, send: Send) -> bool {
    use std::sync::atomic::Ordering;
    let Send { group, what } = send;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut last = s.seq.load(Ordering::Acquire);
    let seq = loop {
        let next = next_seq(last, now_ms);
        match s
            .seq
            .compare_exchange(last, next, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => break next,
            Err(now) => last = now,
        }
    };
    let raw = crate::features::soundboard::core_call(inner, move |core| match what {
        What::Quality(setting) => core.call_state_send(
            &group,
            u32::from(setting.height),
            u32::from(setting.fps),
            seq,
        ),
        What::Watching(streams) => core.call_watching_send(&group, &streams, seq),
    })
    .await;
    let Some(upload) = raw
        .ok()
        .and_then(|raw| Value::decode(&raw).ok())
        .and_then(|v| upload_of(&v).ok())
    else {
        return false;
    };
    match inner.engine().post_uploads(vec![upload]).await.pop() {
        Some(Ok(_)) => true,
        Some(Err(e)) => {
            log::debug!("calls: a call state was not taken ({})", e.code);
            false
        }
        None => false,
    }
}

/// Whether `row` repeats what `v` holds already: a watched set from the own call's group naming the same streams as its
/// device's newest (only the counter moved). Such a repeat changes nothing, so nothing is published for it.
pub fn repeat_of(v: &VoiceState, group: [u8; 16], row: &CallStateRow) -> bool {
    let CallStateBody::Watching { streams } = &row.body else {
        return false;
    };
    v.call.phase == CallPhase::In
        && v.call.group_id == Some(group)
        && v.watching
            .get(&DeviceId(row.sender_device))
            .is_some_and(|had| {
                had.user == UserId(row.sender_user)
                    && had.seq < row.seq
                    && had.streams.iter().map(|d| d.0).eq(streams.iter().copied())
            })
}

/// A call state the core accepted in `group` (the sync engine's hook).
pub(crate) fn on_call_state(inner: &Arc<Inner>, group: [u8; 16], row: CallStateRow) {
    static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    // A watched set's repeat (its counter moved, its streams did not: each epoch's confirm) publishes nothing. The
    // call group's log delivers one sender's sets in order, so the counter kept is enough to drop an older one.
    if repeat_of(&inner.snapshot().voice, group, &row) {
        return;
    }
    inner.publish(move |s| {
        receive(&mut s.voice, group, &row, n);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::UserId;

    const GROUP: [u8; 16] = [9; 16];
    const ALICE: [u8; 16] = [1; 16];
    const BOB: [u8; 16] = [2; 16];

    fn q(height: u16, fps: u8) -> ShareSetting {
        ShareSetting { height, fps }
    }

    fn in_call() -> VoiceState {
        let mut v = VoiceState::default();
        v.call.phase = CallPhase::In;
        v.call.group_id = Some(GROUP);
        v.call.epoch = Some(3);
        v.call.roster = vec![
            (UserId([0xa; 16]), DeviceId(ALICE), 0),
            (UserId([0xb; 16]), DeviceId(BOB), 1),
        ];
        v
    }

    fn row(device: [u8; 16], height: u64, fps: u64) -> CallStateRow {
        CallStateRow {
            sender_user: [0xa; 16],
            sender_device: device,
            body: CallStateBody::Quality {
                stream: device,
                height,
                fps,
            },
            seq: 100,
            recv_ts: 1_700_000_000,
        }
    }

    fn with_seq(mut r: CallStateRow, seq: u64) -> CallStateRow {
        r.seq = seq;
        r
    }

    fn setting_of(v: &VoiceState, d: [u8; 16]) -> Option<ShareSetting> {
        v.share_settings.get(&DeviceId(d)).map(|r| r.setting)
    }

    #[test]
    fn a_call_state_of_the_own_call_is_taken() {
        let mut v = in_call();
        assert!(receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 1080, 60), 1),
            1
        ));
        assert_eq!(setting_of(&v, ALICE), Some(q(1080, 60)));
        // A mid-share change replaces it, and a repeat moves the receipt.
        assert!(receive(&mut v, GROUP, &with_seq(row(ALICE, 720, 30), 2), 2));
        assert!(receive(&mut v, GROUP, &with_seq(row(ALICE, 720, 30), 3), 3));
        assert_eq!(
            v.share_settings.get(&DeviceId(ALICE)),
            Some(&ReceivedShare {
                setting: q(720, 30),
                received: 3,
                seq: 3
            })
        );
    }

    /// Review M2: a call state older than (or the same as) the newest taken for its stream is dropped: a late delivery
    /// never puts an old quality back.
    #[test]
    fn an_older_call_state_is_dropped() {
        let mut v = in_call();
        assert!(receive(&mut v, GROUP, &with_seq(row(ALICE, 720, 30), 5), 1));
        assert!(!receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 1080, 60), 4),
            2
        ));
        assert!(!receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 1080, 60), 5),
            3
        ));
        assert_eq!(setting_of(&v, ALICE), Some(q(720, 30)));
        // Another stream keeps its own newest.
        assert!(receive(&mut v, GROUP, &with_seq(row(BOB, 1080, 60), 1), 4));
        // A share that stopped starts over.
        prune_stopped(
            &mut v,
            &[DeviceId(ALICE)].into(),
            &BTreeSet::new(),
            Instant::now(),
        );
        assert!(receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 1440, 60), 6),
            5
        ));
        assert_eq!(setting_of(&v, ALICE), Some(q(1440, 60)));
    }

    /// Review I2 (b): a viewer joining mid-share reads the call group before its own phase is `In`. The call states it
    /// reads then are kept, and taken once the call is in, for that call only; nothing is kept past the call.
    #[test]
    fn a_viewer_joining_mid_share_takes_what_came_while_joining() {
        let mut v = VoiceState::default();
        v.call.phase = CallPhase::Joining;
        assert!(!receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 720, 30), 1),
            1
        ));
        assert!(!receive(
            &mut v,
            GROUP,
            &with_seq(row(ALICE, 1080, 60), 2),
            2
        ));
        assert!(
            !receive(&mut v, [8; 16], &row(BOB, 720, 30), 3),
            "another group"
        );
        assert!(v.share_settings.is_empty());
        // The join lands.
        v.call = in_call().call;
        take_pending(&mut v);
        assert_eq!(setting_of(&v, ALICE), Some(q(1080, 60)), "the newest");
        assert_eq!(setting_of(&v, BOB), None, "another group's is not taken");
        assert!(v.pending_call_states.is_empty());
        // Idle keeps nothing; the buffer is capped.
        let mut idle = VoiceState::default();
        assert!(!receive(&mut idle, GROUP, &row(ALICE, 720, 30), 1));
        assert!(idle.pending_call_states.is_empty());
        let mut joining = VoiceState::default();
        joining.call.phase = CallPhase::Joining;
        for i in 0..100 {
            receive(&mut joining, GROUP, &with_seq(row(ALICE, 720, 30), i), i);
        }
        assert_eq!(joining.pending_call_states.len(), MAX_PENDING);
    }

    #[test]
    fn another_group_or_no_call_takes_nothing() {
        let mut v = in_call();
        assert!(!receive(&mut v, [8; 16], &row(ALICE, 1080, 60), 1));
        v.call.phase = CallPhase::Joining;
        assert!(!receive(&mut v, GROUP, &row(ALICE, 1080, 60), 2));
        assert!(v.share_settings.is_empty());
    }

    #[test]
    fn a_non_owner_or_a_bad_value_is_ignored() {
        let mut v = in_call();
        let mut other = row(BOB, 1080, 60);
        other.body = CallStateBody::Quality {
            stream: ALICE,
            height: 1080,
            fps: 60,
        };
        assert!(!receive(&mut v, GROUP, &other, 1));
        for bad in [
            row(ALICE, 8641, 60),
            row(ALICE, 1080, 241),
            row(ALICE, 0, 60),
        ] {
            assert!(!receive(&mut v, GROUP, &bad, 2));
        }
        assert!(v.share_settings.is_empty());
    }

    #[test]
    fn two_sharers_stay_separate() {
        let mut v = in_call();
        receive(&mut v, GROUP, &row(ALICE, 1440, 60), 1);
        receive(&mut v, GROUP, &row(BOB, 720, 30), 2);
        assert_eq!(setting_of(&v, ALICE), Some(q(1440, 60)));
        assert_eq!(setting_of(&v, BOB), Some(q(720, 30)));
    }

    /// A share that stops (its stream no longer arrives) loses its setting, so a restarted share never shows the old
    /// one; another sharer keeps its own.
    #[test]
    fn a_share_restart_clears_it() {
        let mut v = in_call();
        receive(&mut v, GROUP, &row(ALICE, 1080, 60), 1);
        receive(&mut v, GROUP, &row(BOB, 720, 30), 2);
        let both: BTreeSet<DeviceId> = [DeviceId(ALICE), DeviceId(BOB)].into();
        let bob: BTreeSet<DeviceId> = [DeviceId(BOB)].into();
        prune_stopped(&mut v, &both, &bob, Instant::now());
        assert_eq!(setting_of(&v, ALICE), None);
        assert_eq!(setting_of(&v, BOB), Some(q(720, 30)));
        // Its new share says its quality again.
        receive(&mut v, GROUP, &row(ALICE, 1440, 30), 3);
        assert_eq!(setting_of(&v, ALICE), Some(q(1440, 30)));
    }

    #[test]
    fn a_device_that_leaves_the_roster_loses_it() {
        let mut v = in_call();
        receive(&mut v, GROUP, &row(ALICE, 1080, 60), 1);
        receive(&mut v, GROUP, &row(BOB, 720, 30), 2);
        v.call.roster.retain(|(_, d, _)| *d != DeviceId(ALICE));
        prune_roster(&mut v);
        assert_eq!(setting_of(&v, ALICE), None);
        assert_eq!(setting_of(&v, BOB), Some(q(720, 30)));
    }

    fn sent(n: Next) -> Option<ShareSetting> {
        match n {
            Next::Send(Send {
                what: What::Quality(q),
                ..
            }) => Some(q),
            _ => None,
        }
    }

    fn watched(n: Next) -> Option<Vec<[u8; 16]>> {
        match n {
            Next::Send(Send {
                what: What::Watching(w),
                ..
            }) => Some(w),
            _ => None,
        }
    }

    /// A watched set goes out when it changes; an empty one only once something non-empty was said in this call.
    #[test]
    fn a_watched_set_is_sent_when_it_changes() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        p.set_watching(vec![]);
        assert_eq!(
            p.next(t, call),
            Next::Idle,
            "nothing said, nothing to unsay"
        );
        p.set_watching(vec![ALICE]);
        assert_eq!(watched(p.next(t, call)), Some(vec![ALICE]));
        assert_eq!(p.next(t, call), Next::Idle, "no confirm for a set");
        p.set_watching(vec![ALICE, BOB]);
        assert_eq!(watched(p.next(t, call)), Some(vec![ALICE, BOB]));
        p.set_watching(vec![]);
        assert_eq!(
            watched(p.next(t, call)),
            Some(vec![]),
            "it stopped watching"
        );
        assert_eq!(p.next(t, call), Next::Idle);
    }

    /// A late joiner: [`CONFIRM_AFTER`] after the call group's epoch moved, the set goes out again (not at once: the
    /// joiner's first read races its own join).
    #[test]
    fn a_watched_set_is_sent_again_after_an_epoch_move() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set_watching(vec![ALICE]);
        assert!(watched(p.next(t, Some((GROUP, 3)))).is_some());
        let later = t + Duration::from_secs(20);
        assert_eq!(
            p.next(later, Some((GROUP, 4))),
            Next::Wait(later + CONFIRM_AFTER)
        );
        let confirm = later + CONFIRM_AFTER;
        assert_eq!(
            watched(p.next(confirm, Some((GROUP, 4)))),
            Some(vec![ALICE])
        );
        assert_eq!(p.next(confirm, Some((GROUP, 4))), Next::Idle);
        // An empty set needs no repeat.
        p.set_watching(vec![]);
        assert_eq!(watched(p.next(confirm, Some((GROUP, 4)))), Some(vec![]));
        assert_eq!(p.next(confirm, Some((GROUP, 5))), Next::Idle);
    }

    /// Leaving the call sends nothing; the next call starts over.
    #[test]
    fn leaving_the_call_sends_no_watched_set() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set_watching(vec![ALICE]);
        assert!(watched(p.next(t, Some((GROUP, 3)))).is_some());
        p.set_watching(vec![]);
        assert_eq!(p.next(t, None), Next::Idle);
        assert_eq!(
            p.next(t, Some(([8; 16], 1))),
            Next::Idle,
            "a new call: nothing to unsay"
        );
    }

    /// The quality and the watched set share the one bucket (the instance's limit is per device and class).
    #[test]
    fn quality_and_watching_share_the_bucket() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        p.set_watching(vec![BOB]);
        assert!(sent(p.next(t, call)).is_some(), "the quality first");
        assert!(watched(p.next(t, call)).is_some());
        p.set_watching(vec![]);
        assert!(watched(p.next(t, call)).is_some());
        p.set_watching(vec![BOB]);
        assert!(watched(p.next(t, call)).is_some());
        p.set_watching(vec![]);
        assert_eq!(
            p.next(t, call),
            Next::Wait(t + Duration::from_millis(2500)),
            "a fifth waits"
        );
    }

    /// A failed watched set is owed again.
    #[test]
    fn a_failed_watched_set_is_owed() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        p.set_watching(vec![ALICE]);
        assert!(watched(p.next(t, call)).is_some());
        p.failed();
        assert_eq!(watched(p.next(t, call)), Some(vec![ALICE]));
        assert_eq!(p.next(t, call), Next::Idle);
        // Fix round 1: "stopped watching" (the empty set, after a non-empty one) is owed again too.
        let later = t + Duration::from_secs(10);
        p.set_watching(Vec::new());
        assert_eq!(watched(p.next(later, call)), Some(Vec::new()));
        p.failed();
        assert_eq!(watched(p.next(later, call)), Some(Vec::new()), "owed");
        assert_eq!(p.next(later, call), Next::Idle);
    }

    /// Fix round 1: leaving the call forgets the set: an old call's set never reaches the next call.
    #[test]
    fn a_left_call_s_set_never_reaches_the_next() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set_watching(vec![ALICE]);
        assert!(watched(p.next(t, Some((GROUP, 3)))).is_some());
        assert_eq!(p.next(t, None), Next::Idle);
        assert_eq!(
            p.next(t, Some(([8; 16], 1))),
            Next::Idle,
            "nothing in the new call"
        );
    }

    /// Fix round 1: a repeat of a device's set (a newer counter, the same streams) changes nothing, so it publishes
    /// nothing; a changed set does.
    #[test]
    fn a_repeated_set_is_no_change() {
        let mut v = in_call();
        let watching = |seq, streams: Vec<[u8; 16]>| CallStateRow {
            sender_user: [0xb; 16],
            sender_device: BOB,
            body: CallStateBody::Watching { streams },
            seq,
            recv_ts: 1_700_000_000,
        };
        assert!(!repeat_of(&v, GROUP, &watching(5, vec![ALICE])), "none yet");
        assert!(receive(&mut v, GROUP, &watching(5, vec![ALICE]), 1));
        assert!(repeat_of(&v, GROUP, &watching(6, vec![ALICE])));
        assert!(!repeat_of(&v, GROUP, &watching(6, Vec::new())), "changed");
        assert!(
            !repeat_of(&v, [8; 16], &watching(6, vec![ALICE])),
            "another group"
        );
    }

    /// A start sends at once; a mid-share change too (well within 2 s); nothing else until the confirm.
    #[test]
    fn a_start_and_a_change_send_at_once() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        assert_eq!(p.next(t, call), Next::Idle);
        p.set(Some(q(1080, 60)), t);
        assert_eq!(sent(p.next(t, call)), Some(q(1080, 60)));
        assert_eq!(p.next(t, call), Next::Wait(t + CONFIRM_AFTER));
        let later = t + Duration::from_millis(500);
        p.set(Some(q(720, 30)), later);
        assert_eq!(sent(p.next(later, call)), Some(q(720, 30)));
        // The confirm after the start.
        let confirm = t + CONFIRM_AFTER;
        assert_eq!(sent(p.next(confirm, call)), Some(q(720, 30)));
        assert_eq!(p.next(confirm, call), Next::Idle);
    }

    /// Someone joined: the call group's epoch moved, and the setting goes out again for them.
    #[test]
    fn a_new_epoch_sends_it_again_for_a_late_joiner() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        assert!(sent(p.next(t, Some((GROUP, 3)))).is_some());
        let later = t + Duration::from_secs(20);
        assert_eq!(
            sent(p.next(later, Some((GROUP, 3)))),
            Some(q(1080, 60)),
            "the confirm"
        );
        assert_eq!(p.next(later, Some((GROUP, 3))), Next::Idle);
        assert_eq!(sent(p.next(later, Some((GROUP, 4)))), Some(q(1080, 60)));
        // Not in a call: nothing.
        assert_eq!(p.next(later, None), Next::Idle);
    }

    /// Review I2 (a): a join (the epoch moves) sends at once and once more [`CONFIRM_AFTER`] later, for a joiner whose
    /// first read raced its own join.
    #[test]
    fn a_new_epoch_is_confirmed_once() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        assert!(sent(p.next(t, Some((GROUP, 3)))).is_some());
        let later = t + Duration::from_secs(20);
        assert!(
            sent(p.next(later, Some((GROUP, 3)))).is_some(),
            "the start's confirm"
        );
        assert_eq!(p.next(later, Some((GROUP, 3))), Next::Idle);
        assert!(sent(p.next(later, Some((GROUP, 4)))).is_some(), "the join");
        assert_eq!(
            p.next(later, Some((GROUP, 4))),
            Next::Wait(later + CONFIRM_AFTER)
        );
        assert!(
            sent(p.next(later + CONFIRM_AFTER, Some((GROUP, 4)))).is_some(),
            "its confirm"
        );
        assert_eq!(p.next(later + CONFIRM_AFTER, Some((GROUP, 4))), Next::Idle);
    }

    /// The sender's counter only grows: the next of `last` at `now_ms`.
    #[test]
    fn the_sender_s_counter_only_grows() {
        assert_eq!(next_seq(0, 1_765_620_003_000), 1_765_620_003_000);
        assert_eq!(
            next_seq(1_765_620_003_000, 1_765_620_003_000),
            1_765_620_003_001
        );
        assert_eq!(
            next_seq(1_765_620_009_000, 1_765_620_003_000),
            1_765_620_009_001,
            "a clock set back"
        );
    }

    /// Never more than 4 in 10 s: the fifth waits for the bucket (2.5 s a send).
    #[test]
    fn sends_keep_under_the_instance_s_limit() {
        let t = Instant::now();
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        let mut epoch = 1;
        for _ in 0..4 {
            epoch += 1;
            assert!(sent(p.next(t, Some((GROUP, epoch)))).is_some());
        }
        epoch += 1;
        assert_eq!(
            p.next(t, Some((GROUP, epoch))),
            Next::Wait(t + Duration::from_millis(2500))
        );
        assert!(sent(p.next(t + Duration::from_millis(2500), Some((GROUP, epoch)))).is_some());
    }

    #[test]
    fn a_stop_sends_nothing_and_a_failed_send_is_owed() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        assert!(sent(p.next(t, call)).is_some());
        p.failed();
        assert!(sent(p.next(t, call)).is_some());
        p.set(None, t);
        assert_eq!(p.next(t + CONFIRM_AFTER, call), Next::Idle);
    }
}
