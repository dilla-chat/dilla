//! Wire 10's call state (share quality badge Task 1b): a screen share's quality travels to the call's other devices as
//! an MLS application message in the call's own group, upload class 6 (`ClientCore::call_state_send`, protocol/04 §
//! Call state payload). Nothing of it goes into LiveKit metadata, attributes or track names.
//!
//! - **Receiving** ([`receive`]): a call state the core accepted (well formed, from a validated non-Bot leaf of the call
//!   group, naming the sender's own stream) lands in [`VoiceState::share_settings`] when it is the own call's group.
//!   The entry goes when its device stops sharing, leaves the call's roster, or this device leaves the call
//!   ([`prune_stopped`], [`prune_roster`]). Each stream keeps its newest by the sender's counter. What a joining
//!   device reads before its call is in is kept ([`MAX_PENDING`] at most) and taken once it is ([`take_pending`]).
//! - **Sending** ([`Pacer`]): the device that shares says its published quality when the share starts, when its quality
//!   changes, and whenever the call group's epoch moves while it shares (anyone who joined can read only the epochs
//!   from their join on). A repeat follows a start, and each new epoch, by [`CONFIRM_AFTER`]: for a viewer whose stream
//!   restarted after the first one landed, or whose first read raced its own join. Sends keep under the instance's limit of [`BURST`] per [`WINDOW`] with a bucket of their own.
//!
//! Nothing here logs a height, a rate, an id or a name.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::calls::CallPhase;
use crate::client::Inner;
use crate::gateway::frames::Value;
use crate::state::voice::{PendingCallState, ReceivedShare, ShareSetting, VoiceState};
use crate::state::{AppState, DeviceId};
use crate::sync::assets::upload_of;
use crate::sync::timeline::CallStateRow;

/// The call state's only kind: a screen share's quality.
pub const KIND_SHARE_QUALITY: u64 = 1;
/// The instance's limit: this many call states per device ([`WINDOW`]).
pub const BURST: u32 = 4;
pub const WINDOW: Duration = Duration::from_secs(10);
/// A started share says its quality again after this long.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(3);
/// The highest height and rate a receiver takes (the core refuses more already).
const MAX_HEIGHT: u64 = 8640;
const MAX_FPS: u64 = 240;
/// The most call states kept while the own call joins.
pub const MAX_PENDING: usize = 16;

/// Takes a call state the core accepted from `group` into `v`, the `n`th taken: only for the own call's group, from the
/// stream's owner, of the share-quality kind, within the limits, and newer than the stream's newest. Whether it was
/// taken. One that comes while the own call is joining is kept for it ([`take_pending`]).
pub fn receive(v: &mut VoiceState, group: [u8; 16], row: &CallStateRow, n: u64) -> bool {
    if row.kind != KIND_SHARE_QUALITY
        || row.stream != row.sender_device
        || !(1..=MAX_HEIGHT).contains(&row.height)
        || !(1..=MAX_FPS).contains(&row.fps)
    {
        return false;
    }
    let pending = PendingCallState {
        group,
        device: DeviceId(row.sender_device),
        setting: ShareSetting {
            height: row.height as u16,
            fps: row.fps as u8,
        },
        seq: row.seq,
        received: n,
    };
    let call = &v.call;
    if call.phase == CallPhase::In && call.group_id == Some(group) {
        return take(v, &pending);
    }
    if matches!(call.phase, CallPhase::Joining | CallPhase::WaitingForRemove) {
        if v.pending_call_states.len() >= MAX_PENDING {
            v.pending_call_states.remove(0);
        }
        v.pending_call_states.push(pending);
    }
    false
}

/// Puts one call state of the own call's group in, unless its stream has a newer one.
fn take(v: &mut VoiceState, p: &PendingCallState) -> bool {
    if v.share_settings
        .get(&p.device)
        .is_some_and(|had| had.seq >= p.seq)
    {
        return false;
    }
    v.share_settings.insert(
        p.device,
        ReceivedShare {
            setting: p.setting,
            received: p.received,
            seq: p.seq,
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
        take(v, p);
    }
}

/// The devices whose screen stream stopped arriving (in `before`, not in `now`) lose their setting: a share that
/// restarts says its quality again, and none of the old one stays.
pub fn prune_stopped(v: &mut VoiceState, before: &BTreeSet<DeviceId>, now: &BTreeSet<DeviceId>) {
    for d in before.difference(now) {
        v.share_settings.remove(d);
    }
}

/// Only devices in the call group's roster keep a setting.
pub fn prune_roster(v: &mut VoiceState) {
    let roster: BTreeSet<DeviceId> = v.call.roster.iter().map(|(_, d, _)| *d).collect();
    v.share_settings.retain(|d, _| roster.contains(d));
}

/// A send the pacer asks for: this quality into this call group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Send {
    pub group: [u8; 16],
    pub setting: ShareSetting,
}

/// What the pacer wants next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Send(Send),
    /// Nothing until then (or until something changes).
    Wait(Instant),
    /// Nothing until something changes.
    Idle,
}

/// When the own share's quality is sent ([`Pacer::next`]): on a start or a change, on each new epoch of the call group
/// while sharing, once more [`CONFIRM_AFTER`] a start; never faster than the instance's limit.
#[derive(Debug)]
pub struct Pacer {
    want: Option<ShareSetting>,
    /// What was sent last: the call group, its epoch then, the setting.
    sent: Option<([u8; 16], u64, ShareSetting)>,
    confirm_at: Option<Instant>,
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

    /// What to do at `now` in the call `call` (its group and epoch; `None`: not in a call). A [`Next::Send`] is taken
    /// as sent; [`Pacer::failed`] undoes that.
    pub fn next(&mut self, now: Instant, call: Option<([u8; 16], u64)>) -> Next {
        let (Some(setting), Some((group, epoch))) = (self.want, call) else {
            return Next::Idle;
        };
        let confirm = self.confirm_at.is_some_and(|at| now >= at);
        let due = confirm || self.sent != Some((group, epoch, setting));
        if !due {
            return self.confirm_at.map_or(Next::Idle, Next::Wait);
        }
        self.refill(now);
        let cost = Self::cost_ms();
        if self.level_ms < cost {
            return Next::Wait(now + Duration::from_millis(cost - self.level_ms));
        }
        self.level_ms -= cost;
        // A new epoch of the same call (someone joined): confirmed once more, after the joiner's first read.
        let joined = self.sent.is_some_and(|(g, e, _)| g == group && e != epoch);
        self.sent = Some((group, epoch, setting));
        if joined {
            self.confirm_at = Some(now + CONFIRM_AFTER);
        } else if confirm {
            self.confirm_at = None;
        }
        Next::Send(Send { group, setting })
    }

    /// The last send did not go out: it is owed again (its credit is spent: the instance may have counted it).
    pub fn failed(&mut self) {
        self.sent = None;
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

/// The own share's published quality changed (`None`: it stopped).
pub(crate) fn set_own(inner: &Arc<Inner>, want: Option<ShareSetting>) {
    let (s, new) = sender(inner);
    lock(&s.pacer).set(want, Instant::now());
    if new {
        let weak = Arc::downgrade(inner);
        let states = inner.states();
        let s2 = s.clone();
        inner.runtime().spawn(run(weak, states, s2));
    }
    s.wake.notify_one();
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
    let Send { group, setting } = send;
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
    let raw = crate::features::soundboard::core_call(inner, move |core| {
        core.call_state_send(
            &group,
            u32::from(setting.height),
            u32::from(setting.fps),
            seq,
        )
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

/// A call state the core accepted in `group` (the sync engine's hook).
pub(crate) fn on_call_state(inner: &Arc<Inner>, group: [u8; 16], row: CallStateRow) {
    static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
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
            kind: 1,
            stream: device,
            height,
            fps,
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
        prune_stopped(&mut v, &[DeviceId(ALICE)].into(), &BTreeSet::new());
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
        other.stream = ALICE;
        assert!(!receive(&mut v, GROUP, &other, 1));
        let mut kind = row(ALICE, 1080, 60);
        kind.kind = 2;
        for bad in [
            row(ALICE, 8641, 60),
            row(ALICE, 1080, 241),
            row(ALICE, 0, 60),
            kind,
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
        prune_stopped(&mut v, &both, &bob);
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
            Next::Send(s) => Some(s.setting),
            _ => None,
        }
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
