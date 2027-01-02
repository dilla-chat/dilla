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
//! - **Lines** of the call's chat ([`crate::features::call_chat`]) go out by the same loop and from the same bucket, one
//!   at a time, after a due quality or watched set. Mute, deafen and push to talk are no call states: they go to the
//!   instance on the gateway's own frame (`voice_self`), so no number of lines holds them back.
//! - **In a timeout** the instance takes no call state in a community's call ([`Pacer::hold`]). The share itself goes on
//!   without its quality, and this device's watching is not counted, until the timeout is over or lifted: then what
//!   holds is said.
//!
//! Nothing here logs a height, a rate, an id, a name or who watches.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use crate::calls::CallPhase;
use crate::client::Inner;
use crate::features::call_chat::{self, ChatText};
use crate::features::call_send::{self, SendError};
use crate::features::moderation::Moderation;
use crate::gateway::frames::Value;
use crate::state::voice::{PendingCallState, ReceivedShare, ShareSetting, VoiceState};
use crate::state::{AppState, CommunityId, DeviceId, UserId};
use crate::sync::requests::ENDS_WITH_CALLER;
use crate::sync::timeline::{CallStateBody, CallStateRow};

/// The call state's kind for a screen share's quality.
pub const KIND_SHARE_QUALITY: u64 = 1;
/// The instance's limit: this many call states per device ([`WINDOW`]).
pub const BURST: u32 = 4;
pub const WINDOW: Duration = Duration::from_secs(10);
/// A started share says its quality again after this long; a watched set is said again this long after a new epoch.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(3);
/// In a timeout, it is asked again after this long at most whether it still lasts: it may be lifted.
pub const ASK_AGAIN: Duration = Duration::from_secs(60);
/// The longest one post, or one question about a timeout, may take: a dead connection holds nothing else back.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// A quality or a watched set that is not taken now ([`Refused::NotNow`]) is tried again after this, doubling per try
/// up to [`NOT_NOW_MAX`] in one call epoch ([`Pacer::not_now`]): each try may read the group's leaves again.
const NOT_NOW_FIRST: Duration = Duration::from_secs(1);
const NOT_NOW_MAX: Duration = Duration::from_secs(30);
/// The highest height and rate a receiver takes (the core refuses more already).
const MAX_HEIGHT: u64 = 8640;
const MAX_FPS: u64 = 240;
/// The most call states kept while the own call joins; lines are counted apart, so that many do not push out a quality.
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
        let line = |b: &CallStateBody| matches!(b, CallStateBody::Chat { .. });
        let kept = &mut v.pending_call_states;
        let same = |p: &PendingCallState| line(&p.row.body) == line(&row.body);
        if kept.iter().filter(|p| same(p)).count() >= MAX_PENDING
            && let Some(oldest) = kept.iter().position(same)
        {
            kept.remove(oldest);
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
        CallStateBody::Chat { .. } => return call_chat::take(v, row),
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
    at: std::time::Instant,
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

/// What one send says. Its `Debug` says the kind.
#[derive(Clone, PartialEq, Eq)]
pub enum What {
    /// Kind 1: the own share's quality.
    Quality(ShareSetting),
    /// Kind 2: the screen streams this device watches, ascending.
    Watching(Vec<[u8; 16]>),
    /// Kind 3: a line of the call's chat.
    Chat { line: [u8; 16], text: ChatText },
}

impl std::fmt::Debug for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Quality(_) => "Quality",
            Self::Watching(_) => "Watching",
            Self::Chat { .. } => "Chat",
        })
    }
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
    /// Nothing until it is known whether the timeout met in this call group still lasts ([`Pacer::hold`] again, or
    /// [`Pacer::release`]).
    Ask([u8; 16]),
}

/// When to ask about a timeout that lasts until `expires`, at `now`, which is `server_now` by the instance's clock (both
/// in Unix seconds): once it is over, and after [`ASK_AGAIN`] at the latest.
pub fn ask_at(now: Instant, expires: u64, server_now: u64) -> Instant {
    let left = Duration::from_secs(expires.saturating_sub(server_now).saturating_add(1));
    now + left.min(ASK_AGAIN)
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
    /// The oldest line that waits, for this [`Pacer::next`] only: the lines themselves are in the state.
    line: Option<([u8; 16], ChatText)>,
    /// Which kind the last send was ([`Pacer::failed`]).
    last: Last,
    /// The last watched set did not go out: it is said again, an empty one too.
    watch_owed: bool,
    /// What went before the lines did not go out: the next line has its turn first, so that a quality refused again and
    /// again does not take every token.
    line_first: bool,
    /// The bucket: the milliseconds of credit held (a full bucket is [`WINDOW`]; a send costs `WINDOW / BURST`), as of
    /// `at`.
    level_ms: u64,
    at: Option<Instant>,
    /// The call group whose instance refuses this person for a timeout, and when to ask about it.
    held: Option<([u8; 16], Instant)>,
    /// The call group and epoch a refusal that no timeout explains came in, and when to try again.
    refused: Option<([u8; 16], u64, Instant)>,
    /// When the instance said that something changed, since the last question about the timeout started: that
    /// question's answer may be older.
    changed: Option<Instant>,
    /// The instance's limit was met (429): nothing is sent before this.
    limited: Option<Instant>,
    /// The call group and epoch a quality or a watched set was not taken now in, and when to try again
    /// ([`Pacer::not_now`]); and how many tries in a row were not taken.
    not_now: Option<([u8; 16], u64, Instant)>,
    not_now_streak: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    Quality,
    Watching,
    Line,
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
            line: None,
            last: Last::Quality,
            watch_owed: false,
            line_first: false,
            level_ms: WINDOW.as_millis() as u64,
            at: None,
            held: None,
            refused: None,
            changed: None,
            limited: None,
            not_now: None,
            not_now_streak: 0,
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

    /// The oldest line of the own call's chat that waits to be sent.
    pub fn set_line(&mut self, line: Option<([u8; 16], ChatText)>) {
        self.line = line;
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
            self.held = None;
            self.refused = None;
            self.line = None;
            return Next::Idle;
        };
        match self.held {
            Some((g, at)) if g == group => {
                return if now < at {
                    Next::Wait(at)
                } else {
                    self.asking();
                    Next::Ask(group)
                };
            }
            // Another call: its instance or community may know of no timeout.
            _ => self.held = None,
        }
        // An unexplained refusal holds back what is said by itself, and not a line, which somebody just wrote.
        let refused = match self.refused {
            Some((g, e, at)) if (g, e) == (group, epoch) && now < at => Some(at),
            _ => {
                self.refused = None;
                None
            }
        };
        // A quality or a watched set not taken now waits out its back-off in the same epoch; a new epoch tries at once.
        let backed = match self.not_now {
            Some((g, e, at)) if (g, e) == (group, epoch) => (now < at).then_some(at),
            Some(_) => {
                self.not_now = None;
                self.not_now_streak = 0;
                None
            }
            None => None,
        };
        let refused = match (refused, backed) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let quality = refused.is_none() && self.quality_due(now, group, epoch);
        let watching = refused.is_none() && self.watching_due(now, group, epoch);
        let line_first = self.line_first && self.line.is_some();
        // When something is due though nothing changes.
        let due_at = refused.or_else(|| {
            let quality_at = self.want.and(self.confirm_at);
            quality_at.into_iter().chain(self.watch_confirm_at).min()
        });
        if !quality && !watching && self.line.is_none() {
            return due_at.map_or(Next::Idle, Next::Wait);
        }
        self.refill(now);
        let cost = Self::cost_ms();
        let token_at = now + Duration::from_millis(cost.saturating_sub(self.level_ms));
        let free_at = self.limited.map_or(token_at, |at| at.max(token_at));
        if now < free_at {
            // Something may be due before a line that waits: the quality then has its turn first.
            return Next::Wait(
                due_at
                    .filter(|at| *at > now)
                    .map_or(free_at, |at| at.min(free_at)),
            );
        }
        self.level_ms -= cost;
        if (line_first || !quality && !watching)
            && let Some((line, text)) = self.line.take()
        {
            self.last = Last::Line;
            self.line_first = false;
            return Next::Send(Send {
                group,
                what: What::Chat { line, text },
            });
        }
        self.last = if quality {
            Last::Quality
        } else {
            Last::Watching
        };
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

    /// The last send did not go out: it is owed again (its credit is spent: the instance may have counted it). Never a
    /// line: whether it is tried again is its own state's to say, and after a refusal only the person's.
    pub fn failed(&mut self) {
        match self.last {
            // Owed as it was, the empty set ("stopped watching") too.
            Last::Watching => self.watch_owed = true,
            Last::Quality => self.sent = None,
            Last::Line => return,
        }
        self.line_first = true;
    }

    /// The last quality or watched set was not taken now (a commit in between, a joiner's leaf still pending) in the call
    /// `group` at `epoch`: it is owed ([`Pacer::failed`]) and tried again after [`NOT_NOW_FIRST`], doubling per try in a
    /// row up to [`NOT_NOW_MAX`]. A line is not held back by it.
    pub fn not_now(&mut self, group: [u8; 16], epoch: u64, now: Instant) {
        let wait = NOT_NOW_FIRST
            .saturating_mul(1 << self.not_now_streak.min(5))
            .min(NOT_NOW_MAX);
        self.not_now_streak = self.not_now_streak.saturating_add(1);
        self.not_now = Some((group, epoch, now + wait));
    }

    /// A send was taken: the back-off of [`Pacer::not_now`] starts over.
    pub fn taken(&mut self) {
        self.not_now = None;
        self.not_now_streak = 0;
    }

    /// The instance's limit is met: nothing of any kind is sent before `until`.
    pub fn limited(&mut self, until: Instant) {
        self.limited = Some(until);
    }

    /// Whether a timeout holds back the sends into the call `group`.
    pub fn holds(&self, group: [u8; 16]) -> bool {
        self.held.is_some_and(|(g, _)| g == group)
    }

    /// A question about the timeout starts: its answer knows of every change so far.
    pub fn asking(&mut self) {
        self.changed = None;
    }

    /// This person is in a timeout in the call `group`: nothing is sent into it, and the timeout is asked about at
    /// `at`, or at once when something changed while the question was out.
    pub fn hold(&mut self, group: [u8; 16], at: Instant) {
        self.held = Some((group, self.changed.unwrap_or(at)));
    }

    /// The instance refused this person in the call `group` at `epoch`, and no timeout is known that says why: it is
    /// tried again at `at`, or once the call, its epoch or something else ([`Pacer::ask_now`]) changed.
    pub fn refused(&mut self, group: [u8; 16], epoch: u64, at: Instant) {
        self.refused = Some((group, epoch, self.changed.unwrap_or(at)));
    }

    /// Something changed for this person at `now`, perhaps a timeout: what holds the sends back is asked about, or
    /// tried, again.
    pub fn ask_now(&mut self, now: Instant) {
        self.changed = Some(now);
        self.refused = None;
        if let Some((_, at)) = &mut self.held {
            *at = now;
        }
    }

    /// The timeout is over: the current quality and watched set are owed, also when they were said before it, as somebody
    /// may have joined since.
    pub fn release(&mut self) {
        self.held = None;
        self.sent = None;
        self.watch_owed |= !self.watch_want.is_empty();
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
    /// The instance's answers in the loop's own test.
    #[cfg(test)]
    script: Option<tests::Script>,
}

type Registry = Mutex<Vec<(Weak<Inner>, Arc<Sender>)>>;

/// The senders of the clients that live.
fn registry() -> std::sync::MutexGuard<'static, Vec<(Weak<Inner>, Arc<Sender>)>> {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    let mut reg = REGISTRY
        .get_or_init(Registry::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reg.retain(|(w, _)| w.strong_count() > 0);
    reg
}

/// `inner`'s sender, and whether it was just made (its loop is then started).
fn sender(inner: &Arc<Inner>) -> (Arc<Sender>, bool) {
    let mut reg = registry();
    let me = Arc::downgrade(inner);
    if let Some((_, s)) = reg.iter().find(|(w, _)| w.ptr_eq(&me)) {
        return (s.clone(), false);
    }
    let s = Arc::new(Sender {
        pacer: Mutex::new(Pacer::default()),
        wake: Notify::new(),
        seq: std::sync::atomic::AtomicU64::new(0),
        #[cfg(test)]
        script: None,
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

/// A line waits: the loop runs, and looks.
pub(crate) fn start(inner: &Arc<Inner>) {
    with_pacer(inner, |_| {});
}

/// The own share's published quality changed (`None`: it stopped).
pub(crate) fn set_own(inner: &Arc<Inner>, want: Option<ShareSetting>) {
    with_pacer(inner, |p| p.set(want, Instant::now()));
}

/// The screen streams this device watches now (already steady: the caller waited out its own changes).
pub(crate) fn set_watching(inner: &Arc<Inner>, streams: Vec<[u8; 16]>) {
    with_pacer(inner, |p| p.set_watching(streams));
}

/// Op 54 for `community`: the instance sends it to a person whose timeout there was set or lifted, among other things.
pub(crate) fn on_community_changed(inner: &Arc<Inner>, community: CommunityId) {
    if inner.snapshot().voice.call.community != Some(community) {
        return;
    }
    let me = Arc::downgrade(inner);
    let found = registry().iter().find(|(w, _)| w.ptr_eq(&me)).cloned();
    if let Some((_, s)) = found {
        lock(&s.pacer).ask_now(Instant::now());
        s.wake.notify_one();
    }
}

/// When this person's timeout in the call's community is to be asked about next; `None` when they are in none, and an
/// error when that is not known. A DM call is in no community.
async fn timeout_ask(inner: &Arc<Inner>) -> Result<Option<Instant>, crate::sync::api::ApiError> {
    let Some(community) = inner.snapshot().voice.call.community else {
        return Ok(None);
    };
    let moderation = Moderation::of(inner);
    let asked = tokio::time::timeout(ANSWER_WITHIN, moderation.own_timeout(community)).await;
    let late = |_| crate::sync::api::ApiError::local(0, "E_NETWORK", "no answer in time");
    let expires = asked.map_err(late)??;
    Ok(expires.map(|at| ask_at(Instant::now(), at, inner.api().server_now_s())))
}

/// Why a call state was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    /// The instance refuses this person (403), without saying why.
    Forbidden,
    /// The instance's limit (429): not before then.
    Limited(Duration),
    /// It would be refused again.
    Never,
    /// It was not taken, and may be in a moment: a commit in between, no connection.
    NotNow,
    /// Nobody knows whether it was taken: no answer, or one that does not say.
    Lost,
    /// This device left the call meanwhile.
    Left,
}

impl Refused {
    /// The instance's answer. What it says of an epoch that moved on (409, 425) is passed by the next try, sealed anew.
    fn of_answer(status: u16, code: &str, retry_after_ms: Option<u64>) -> Self {
        match status {
            403 => Self::Forbidden,
            429 => Self::Limited(
                retry_after_ms
                    .map_or(WINDOW / BURST, Duration::from_millis)
                    .min(ASK_AGAIN),
            ),
            400 | 404 | 410 | 413 | 422 => Self::Never,
            409 | 425 => Self::NotNow,
            // Never written (protocol: the socket's own refusal).
            0 if code == "E_NETWORK" => Self::NotNow,
            _ => Self::Lost,
        }
    }

    /// The instance's refusal, after the send's one rebuild ([`call_send`]). A send sealed for the epoch before a join
    /// whose catch-up did not pass it (422 rule `"epoch"`) is passed by the next try, sealed anew, as 409 and 425 are.
    fn of_refusal(e: &crate::sync::api::ApiError) -> Self {
        if call_send::epoch_refused(e) {
            return Self::NotNow;
        }
        Self::of_answer(e.status, &e.code, e.retry_after_ms)
    }

    /// The core's refusal to seal, after the send's one rebuild ([`call_send`]). `E_CORE_STATE`: a commit or a proposal
    /// is pending, as when somebody joins or leaves. A pending leaf or a leaf's verdict ([`call_send::gate_pending`]):
    /// somebody's new device, whose signed list is being read; a changed identity is none, and stays.
    fn of_core(code: &str) -> Self {
        if code == "E_CORE_STATE" || call_send::gate_pending(code) {
            Self::NotNow
        } else {
            Self::Never
        }
    }
}

/// The instance refused this person in the call `group`: whether it is a timeout, which then holds the sends back.
async fn ask_why(inner: &Arc<Inner>, s: &Sender, group: [u8; 16]) -> bool {
    lock(&s.pacer).asking();
    let asked = timeout_ask(inner).await;
    if let Ok(Some(at)) = asked {
        lock(&s.pacer).hold(group, at);
        return true;
    }
    false
}

/// The sender's loop: it lives as long as its client. Every wait in it ends when a line runs out of time.
async fn run(
    inner: Weak<Inner>,
    mut states: tokio::sync::watch::Receiver<Arc<AppState>>,
    s: Arc<Sender>,
) {
    loop {
        let snap = states.borrow_and_update().clone();
        let call = own_call(&snap);
        let ends = call_chat::first_end(&snap.voice);
        let line = call_chat::waiting(&snap.voice).next();
        let line = line.map(|l| (l.id, l.text.clone()));
        drop(snap);
        let now = Instant::now();
        // In a timeout nothing waits for its end: a line fails, and only its writer sends it again.
        let held = call.is_some_and(|(group, _)| lock(&s.pacer).holds(group));
        if line.is_some() && (held || ends.is_some_and(|at| at <= now)) {
            let Some(inner) = inner.upgrade() else { return };
            let over = move |s: &mut AppState| {
                if held {
                    call_chat::failed(&mut s.voice, None);
                } else {
                    call_chat::expire(&mut s.voice, now);
                }
            };
            // Answered once the snapshot says so: the loop reads what waits from it.
            if inner.publish_settled(over).await.is_err() {
                return;
            }
            continue;
        }
        let next = {
            let mut pacer = lock(&s.pacer);
            pacer.set_line(line);
            pacer.next(now, call)
        };
        let wait = match next {
            Next::Send(send) => {
                let Some(inner) = inner.upgrade() else { return };
                let limit = ends.map_or(now + ANSWER_WITHIN, |at| at.min(now + ANSWER_WITHIN));
                if one(&inner, &s, &mut states, send, call, limit)
                    .await
                    .is_err()
                {
                    return;
                }
                continue;
            }
            Next::Ask(group) => {
                let Some(inner) = inner.upgrade() else { return };
                let asked = timeout_ask(&inner).await;
                let mut pacer = lock(&s.pacer);
                match asked {
                    Ok(None) => pacer.release(),
                    Ok(Some(at)) => pacer.hold(group, at),
                    // Not known: it lasts until the instance says otherwise.
                    Err(_) => pacer.hold(group, Instant::now() + ASK_AGAIN),
                }
                continue;
            }
            Next::Wait(at) => Some(at),
            Next::Idle => None,
        };
        let until = wait.into_iter().chain(ends).min();
        tokio::select! {
            () = sleep_until(until) => {}
            () = s.wake.notified() => {}
            r = states.changed() => if r.is_err() { return },
        }
        if inner.strong_count() == 0 {
            return;
        }
    }
}

/// Until `at`; `None`: for ever.
async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Posts one call state of the loop, until `limit` at most and while this device is in its call, and takes the answer.
/// An error: the client stopped.
async fn one(
    inner: &Arc<Inner>,
    s: &Sender,
    states: &mut tokio::sync::watch::Receiver<Arc<AppState>>,
    send: Send,
    call: Option<([u8; 16], u64)>,
    limit: Instant,
) -> Result<(), crate::client::ClientError> {
    let group = send.group;
    let line = match &send.what {
        What::Chat { line, .. } => Some(*line),
        What::Quality(_) | What::Watching(_) => None,
    };
    // Set while an upload of this send is out: given up on before one was (a rebuild's read of the leaves or of the
    // group still running, or the upload still waiting for its turn on the group's lane), it cannot have gone, so it is
    // not taken now rather than lost (M1).
    let in_flight = std::sync::atomic::AtomicBool::new(false);
    let answer = tokio::select! {
        r = post(inner, s, send, &in_flight) => r,
        () = tokio::time::sleep_until(limit) => Err(
            if in_flight.load(std::sync::atomic::Ordering::Acquire) {
                Refused::Lost
            } else {
                Refused::NotNow
            },
        ),
        () = left(states, group) => Err(Refused::Left),
    };
    if answer.is_ok() {
        lock(&s.pacer).taken();
    }
    let refused = match (answer, line) {
        (Ok((log_seq, recv_ts)), Some(line)) => {
            let ts_ms = recv_ts.saturating_mul(1000);
            let taken = move |s: &mut AppState| call_chat::sent(&mut s.voice, line, log_seq, ts_ms);
            return inner.publish_settled(taken).await;
        }
        (Ok(_), None) => return Ok(()),
        (Err(refused), _) => refused,
    };
    // Not a line: see `Pacer::failed`.
    lock(&s.pacer).failed();
    match (refused, line) {
        (Refused::Left, _) => {}
        (Refused::Limited(wait), _) => lock(&s.pacer).limited(Instant::now() + wait),
        (Refused::Forbidden, Some(_)) => {
            // Every line that waits, not this one alone: none is to be sent once a timeout is over.
            let all = |s: &mut AppState| call_chat::failed(&mut s.voice, None);
            inner.publish_settled(all).await?;
            ask_why(inner, s, group).await;
        }
        (Refused::Forbidden, None) => {
            if !ask_why(inner, s, group).await
                && let Some((_, epoch)) = call
            {
                lock(&s.pacer).refused(group, epoch, Instant::now() + ASK_AGAIN);
            }
        }
        (Refused::Never, Some(line)) => {
            let it = move |s: &mut AppState| call_chat::failed(&mut s.voice, Some(line));
            inner.publish_settled(it).await?;
        }
        // Review I-B: not every second, as a line is (it has its 30 s), but backed off in the pacer, lines unheld.
        (Refused::NotNow, None) => {
            if let Some((_, epoch)) = call {
                lock(&s.pacer).not_now(group, epoch, Instant::now());
            }
        }
        (Refused::Never | Refused::NotNow | Refused::Lost, _) => {
            if let (Refused::Lost, Some(line)) = (refused, line) {
                let it = move |s: &mut AppState| call_chat::unanswered(&mut s.voice, line);
                inner.publish_settled(it).await?;
            }
            // It waits for the next change, or a second.
            let again = Instant::now() + Duration::from_secs(1);
            let _ = tokio::time::timeout_at(again.min(limit), s.wake.notified()).await;
        }
    }
    Ok(())
}

/// Ends when the own call is no longer in `group`.
async fn left(states: &mut tokio::sync::watch::Receiver<Arc<AppState>>, group: [u8; 16]) {
    let gone = |s: &Arc<AppState>| own_call(s).is_none_or(|(g, _)| g != group);
    if states.wait_for(gone).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Seals and posts one call state. Answers its place in the group's log and the instance's receive time (Unix seconds).
/// Dropped, it is not sent later: a line that failed, or whose call this device left, stays unsent.
async fn post(
    inner: &Arc<Inner>,
    s: &Sender,
    send: Send,
    in_flight: &std::sync::atomic::AtomicBool,
) -> Result<(u64, u64), Refused> {
    use std::sync::atomic::Ordering;
    #[cfg(test)]
    if let Some(script) = &s.script {
        return script.answer(&send, in_flight).await;
    }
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
    // Built again once per cause a join outran ([`call_send`]): a line just after a join is delivered, not failed.
    let build = move || {
        let what = what.clone();
        move |core: &mut dilla_core::client::ClientCore| match what {
            What::Quality(setting) => core.call_state_send(
                &group,
                u32::from(setting.height),
                u32::from(setting.fps),
                seq,
            ),
            What::Watching(streams) => core.call_watching_send(&group, &streams, seq),
            What::Chat { line, text } => core.call_chat_send(&group, &line, text.as_str(), seq),
        }
    };
    let answer = ENDS_WITH_CALLER
        .scope((), call_send::send(inner, group, Some(in_flight), build))
        .await;
    match answer {
        // `[seq, franking_tag, recv_ts]` (protocol/02).
        Ok(body) => Value::decode(&body)
            .ok()
            .and_then(|v| {
                let a = v.as_array()?;
                Some((a.first()?.as_uint()?, a.get(2)?.as_uint()?))
            })
            .ok_or(Refused::Lost),
        Err(SendError::Core(code)) => Err(Refused::of_core(&code)),
        Err(SendError::Undecodable) => Err(Refused::Never),
        Err(SendError::Api(e)) => {
            log::debug!(
                "calls: a call state was not taken ({})",
                call_send::api_code(&e.code)
            );
            Err(Refused::of_refusal(&e))
        }
        Err(SendError::Left) => Err(Refused::Left),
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
            std::time::Instant::now(),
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
        prune_stopped(&mut v, &both, &bob, std::time::Instant::now());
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

    /// The instance takes nothing from a person in a timeout. After its 403 nothing is sent, whatever changes: the
    /// timeout is asked about after a minute, or at once when the instance says that something changed. Once it is over
    /// or lifted, what holds then goes out, once each.
    #[test]
    fn a_refusal_for_a_timeout_waits_for_its_end() {
        for lifted in [true, false] {
            let t = Instant::now();
            let at = |s| t + Duration::from_secs(s);
            let mut p = Pacer::default();
            p.set(Some(q(1080, 60)), t);
            p.set_watching(vec![BOB]);
            assert!(sent(p.next(t, Some((GROUP, 3)))).is_some());
            p.failed();
            p.hold(GROUP, at(60));
            for s in 0..60 {
                if s == 10 {
                    p.set(Some(q(720, 30)), at(s));
                    p.set_watching(vec![ALICE]);
                }
                let epoch = 3 + s / 20;
                assert_eq!(p.next(at(s), Some((GROUP, epoch))), Next::Wait(at(60)));
            }
            let call = Some((GROUP, 5));
            assert_eq!(p.next(at(60), call), Next::Ask(GROUP));
            p.hold(GROUP, at(120));
            assert_eq!(p.next(at(61), call), Next::Wait(at(120)), "it goes on");
            let end = if lifted { at(70) } else { at(120) };
            if lifted {
                p.ask_now(end);
            }
            assert_eq!(p.next(end, call), Next::Ask(GROUP));
            p.release();
            assert_eq!(sent(p.next(end, call)), Some(q(720, 30)));
            assert_eq!(watched(p.next(end, call)), Some(vec![ALICE]));
            assert_eq!(p.next(end, call), Next::Idle, "once each");
        }
    }

    /// What was said before the timeout is said again after it: who joined meanwhile has not read it.
    #[test]
    fn what_was_said_before_a_timeout_is_said_again_after_it() {
        let t = Instant::now();
        let mut p = Pacer::default();
        let call = Some((GROUP, 3));
        p.set_watching(vec![BOB]);
        assert!(watched(p.next(t, call)).is_some());
        p.set(Some(q(1080, 60)), t);
        assert!(sent(p.next(t, call)).is_some());
        p.failed();
        p.hold(GROUP, t);
        // The share ended in the timeout.
        p.set(None, t);
        p.release();
        assert_eq!(watched(p.next(t, call)), Some(vec![BOB]));
        assert_eq!(p.next(t, call), Next::Idle);
        // With nothing to say, nothing is said.
        p.set_watching(Vec::new());
        assert!(watched(p.next(t, call)).is_some());
        p.hold(GROUP, t);
        p.release();
        assert_eq!(p.next(t, call), Next::Idle);
    }

    /// A timeout holds back the call it was met in: another call asks the instance itself, and may be in no server.
    #[test]
    fn a_timeout_holds_back_its_own_call_only() {
        let t = Instant::now();
        let later = t + Duration::from_secs(60);
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        p.hold(GROUP, later);
        assert_eq!(p.next(t, Some((GROUP, 3))), Next::Wait(later));
        assert!(sent(p.next(t, Some(([8; 16], 1)))).is_some());
        assert_ne!(p.next(t, Some((GROUP, 3))), Next::Wait(later), "forgotten");
        p.hold(GROUP, later);
        assert_eq!(p.next(t, None), Next::Idle);
        assert!(sent(p.next(t, Some((GROUP, 4)))).is_some());
        // Not in a timeout, there is nothing to ask.
        p.ask_now(t);
        assert_ne!(p.next(t, Some((GROUP, 4))), Next::Ask(GROUP));
    }

    /// 3.2's review, M1: op 54 may come while the question is out, or before the first answer. That answer may be from
    /// before the lift, so it is asked again at once, and only once.
    #[test]
    fn a_lift_that_comes_while_the_question_is_out_is_asked_about() {
        let t = Instant::now();
        let later = t + Duration::from_secs(60);
        let call = Some((GROUP, 3));
        // The first question, after a 403: nothing is held yet.
        let mut p = Pacer::default();
        p.set(Some(q(1080, 60)), t);
        assert!(sent(p.next(t, call)).is_some());
        p.failed();
        p.asking();
        p.ask_now(t);
        p.hold(GROUP, later);
        assert_eq!(p.next(t, call), Next::Ask(GROUP), "the first question");
        // A later one.
        p.ask_now(t);
        p.hold(GROUP, later);
        assert_eq!(p.next(t, call), Next::Ask(GROUP), "a later question");
        p.hold(GROUP, later);
        assert_eq!(p.next(t, call), Next::Wait(later), "asked and answered");
        // What came before the question is answered by it.
        let mut p = Pacer::default();
        p.ask_now(t);
        p.asking();
        p.hold(GROUP, later);
        assert_eq!(p.next(t, call), Next::Wait(later));
    }

    /// 3.2's review, M2: a 403 that no timeout explains is not tried again every few seconds, but after a minute, or
    /// when the call, its epoch or the person's place in the server changed.
    #[test]
    fn a_refusal_without_a_timeout_waits_longer() {
        let t = Instant::now();
        let later = t + ASK_AGAIN;
        let refused = || {
            let mut p = Pacer::default();
            p.set(Some(q(1080, 60)), t);
            assert!(sent(p.next(t, Some((GROUP, 3)))).is_some());
            p.failed();
            p.asking();
            p.refused(GROUP, 3, later);
            p
        };
        let mut p = refused();
        p.set(Some(q(720, 30)), t);
        assert_eq!(p.next(t, Some((GROUP, 3))), Next::Wait(later));
        assert_eq!(sent(p.next(later, Some((GROUP, 3)))), Some(q(720, 30)));
        assert!(sent(refused().next(t, Some((GROUP, 4)))).is_some(), "epoch");
        assert!(
            sent(refused().next(t, Some(([8; 16], 3)))).is_some(),
            "call"
        );
        let mut p = refused();
        p.ask_now(t);
        assert!(sent(p.next(t, Some((GROUP, 3)))).is_some(), "op 54");
        let mut p = refused();
        assert_eq!(p.next(t, None), Next::Idle);
        assert!(sent(p.next(t, Some((GROUP, 3)))).is_some(), "joined again");
    }

    fn line(n: u8) -> Option<([u8; 16], ChatText)> {
        Some(([n; 16], ChatText::new("supper is ready".into())))
    }

    fn said(n: Next) -> Option<u8> {
        match n {
            Next::Send(Send {
                what: What::Chat { line, .. },
                ..
            }) => Some(line[0]),
            _ => None,
        }
    }

    /// A flood of lines holds back neither a share's quality nor a watched set: with one token left they go first. The
    /// lines keep the instance's limit: four at once, then one as each token returns.
    #[test]
    fn quality_and_watching_go_before_lines() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        for n in 1..=3 {
            p.set_line(line(n));
            assert_eq!(said(p.next(t, call)), Some(n));
        }
        p.set_line(line(4));
        p.set(Some(q(1080, 60)), t);
        p.set_watching(vec![BOB]);
        assert!(sent(p.next(t, call)).is_some(), "the last token");
        let token = Duration::from_millis(2_500);
        assert_eq!(p.next(t, call), Next::Wait(t + token));
        assert!(watched(p.next(t + token, call)).is_some(), "the next one");
        // The quality's repeat is due after 3 s: before the line, which waits for 5 s.
        let repeat = t + CONFIRM_AFTER;
        assert_eq!(p.next(t + token, call), Next::Wait(repeat));
        assert_eq!(p.next(repeat, call), Next::Wait(t + token * 2));
        assert!(sent(p.next(t + token * 2, call)).is_some());
        assert_eq!(said(p.next(t + token * 3, call)), Some(4));

        // Six at once.
        let mut p = Pacer::default();
        let (mut left, mut gone) = (1..=6, Vec::new());
        let mut next = left.next();
        for ms in (0..=10_000).step_by(100) {
            let at = t + Duration::from_millis(ms);
            while let Some(n) = next {
                p.set_line(line(n));
                if said(p.next(at, call)) != Some(n) {
                    break;
                }
                gone.push(ms);
                next = left.next();
            }
        }
        assert_eq!(gone, [0, 0, 0, 0, 2_500, 5_000]);
    }

    /// After a refusal a line is never owed by the pacer: who wrote it sends it again. A 429 is a wait for everything,
    /// and a line's time runs from its first try.
    #[test]
    fn a_refused_line_is_not_sent_by_itself() {
        let t = Instant::now();
        let call = Some((GROUP, 3));
        let mut p = Pacer::default();
        p.set_line(line(1));
        assert_eq!(said(p.next(t, call)), Some(1));
        p.failed();
        p.hold(GROUP, t + ASK_AGAIN);
        assert!(p.holds(GROUP) && !p.holds([8; 16]));
        p.release();
        assert_eq!(p.next(t, call), Next::Idle);
        // An unexplained refusal of a quality does not hold a line back.
        p.set(Some(q(1080, 60)), t);
        p.refused(GROUP, 3, t + ASK_AGAIN);
        p.set_line(line(2));
        assert_eq!(said(p.next(t, call)), Some(2));
        let mut p = Pacer::default();
        p.limited(t + Duration::from_secs(4));
        p.set_line(line(3));
        assert_eq!(p.next(t, call), Next::Wait(t + Duration::from_secs(4)));
        assert_eq!(said(p.next(t + Duration::from_secs(4), call)), Some(3));
        // It goes with the call.
        p.set_line(line(4));
        assert_eq!(p.next(t, None), Next::Idle);
        assert_eq!(p.next(t + ASK_AGAIN, call), Next::Idle);

        use Refused::*;
        assert_eq!(Refused::of_answer(403, "", None), Forbidden);
        let wait = Duration::from_millis(1_700);
        assert_eq!(Refused::of_answer(429, "", Some(1_700)), Limited(wait));
        assert_eq!(Refused::of_answer(413, "", None), Never);
        for (soon, code) in [(0, "E_NETWORK"), (409, ""), (425, "")] {
            assert_eq!(Refused::of_answer(soon, code, None), NotNow);
        }
        for (lost, code) in [(0, "E_OUTCOME_UNKNOWN"), (500, ""), (503, "")] {
            assert_eq!(Refused::of_answer(lost, code, None), Lost);
        }
        for soon in ["E_CORE_STATE", "E_DEVICE_UNLISTED", "E_DEVICE_LIST_STALE"] {
            assert_eq!(Refused::of_core(soon), NotNow, "{soon}");
        }
        assert_eq!(Refused::of_core("E_UMK_CHANGED"), Never);
        // A send sealed for the epoch before a join (the one rebuild's catch-up did not pass it): the next try is
        // sealed anew, so a line is not failed for good. Any other 422 rule is.
        let epoch = crate::sync::api::ApiError {
            extra: vec![Value::Text("epoch".into())],
            ..crate::sync::api::ApiError::local(422, "E_COMMIT_INVALID", "")
        };
        assert_eq!(Refused::of_refusal(&epoch), NotNow);
        let rule = crate::sync::api::ApiError {
            extra: vec![Value::Text("content_type".into())],
            ..crate::sync::api::ApiError::local(422, "E_COMMIT_INVALID", "")
        };
        assert_eq!(Refused::of_refusal(&rule), Never);
        let limited = crate::sync::api::ApiError {
            retry_after_ms: Some(1_700),
            ..crate::sync::api::ApiError::local(429, "E_RATE_LIMITED", "")
        };
        assert_eq!(Refused::of_refusal(&limited), Limited(wait));
    }

    /// The timeout is asked about when it ends by the instance's clock, and at least once a minute: it may be lifted.
    #[test]
    fn a_timeout_is_asked_about_at_its_end_and_each_minute() {
        let t = Instant::now();
        let after = |expires| ask_at(t, expires, 1_000).duration_since(t).as_secs();
        assert_eq!(after(1_010), 11);
        assert_eq!(after(4_600), 60);
        // It ran out while it was read: never at once, so no answer makes this spin.
        assert_eq!(after(1_000), 1);
        assert_eq!(after(900), 1);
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

    /// The lines posted so far, and what each is answered with; `None`: no answer comes.
    type Answer = Option<Result<(u64, u64), Refused>>;

    #[derive(Clone)]
    pub(super) struct Script {
        posted: Arc<Mutex<Vec<(u8, Instant)>>>,
        answers: Arc<dyn Fn(u8, usize) -> Answer + std::marker::Send + Sync>,
        /// Every send hangs before its upload is out (a rebuild's read of the leaves or of the group that never ends).
        unposted: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Script {
        /// A quality is line 0 here, a watched set line 100.
        pub(super) async fn answer(
            &self,
            send: &Send,
            in_flight: &std::sync::atomic::AtomicBool,
        ) -> Result<(u64, u64), Refused> {
            if self.unposted.load(std::sync::atomic::Ordering::Relaxed) {
                return std::future::pending().await;
            }
            in_flight.store(true, std::sync::atomic::Ordering::Release);
            let line = match &send.what {
                What::Quality(_) => 0,
                What::Watching(_) => 100,
                What::Chat { line, .. } => line[0],
            };
            let n = {
                let mut posted = self.posted.lock().unwrap();
                posted.push((line, Instant::now()));
                posted.len()
            };
            match (self.answers)(line, n) {
                Some(answer) => answer,
                None => std::future::pending().await,
            }
        }
    }

    /// The loop itself, over a scripted instance and a paused clock.
    struct Loop {
        script: Script,
        state: Arc<tokio::sync::watch::Sender<Arc<AppState>>>,
        since: Instant,
        _inner: Arc<Inner>,
        _dir: tempfile::TempDir,
    }

    impl Loop {
        fn start(
            state: AppState,
            answers: impl Fn(u8, usize) -> Answer + std::marker::Send + Sync + 'static,
        ) -> Self {
            Self::sharing(state, None, answers)
        }

        /// [`Loop::start`] of a device whose share has the quality `own`.
        fn sharing(
            state: AppState,
            own: Option<ShareSetting>,
            answers: impl Fn(u8, usize) -> Answer + std::marker::Send + Sync + 'static,
        ) -> Self {
            let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
            // Its snapshot has no community, so a refusal is no timeout.
            let (inner, published, dir) =
                crate::client::tests::offline_inner(store, AppState::default());
            let (tx, rx) = tokio::sync::watch::channel(Arc::new(state));
            let state = Arc::new(tx);
            tokio::spawn(published.serve(state.clone()));
            let script = Script {
                posted: Arc::default(),
                answers: Arc::new(answers),
                unposted: Arc::default(),
            };
            let sender = Arc::new(Sender {
                pacer: Mutex::new(Pacer::default()),
                wake: Notify::new(),
                seq: std::sync::atomic::AtomicU64::new(0),
                script: Some(script.clone()),
            });
            lock(&sender.pacer).set(own, Instant::now());
            tokio::spawn(run(Arc::downgrade(&inner), rx, sender));
            Self {
                script,
                state,
                since: Instant::now(),
                _inner: inner,
                _dir: dir,
            }
        }

        /// From now on every send hangs before its upload is out.
        fn script_unposted(&self) {
            self.script
                .unposted
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }

        /// Each line posted `at` seconds after the start and what became of the lines, `secs` after the start.
        async fn at(&self, secs: f32) -> (Vec<(u8, u64)>, Vec<(u8, call_chat::LineState)>) {
            tokio::time::sleep_until(self.since + Duration::from_secs_f32(secs)).await;
            let posted = self.script.posted.lock().unwrap();
            let posted = posted.iter();
            let posted = posted.map(|(l, at)| (*l, (*at - self.since).as_secs()));
            let lines = self.state.borrow().voice.chat.lines.clone();
            (
                posted.collect(),
                lines.iter().map(|l| (l.id[0], l.state)).collect(),
            )
        }
    }

    /// In the call `group`, with the lines `lines` to send.
    fn writing(group: [u8; 16], lines: &[u8]) -> AppState {
        let mut s = AppState::default();
        s.voice.call = crate::state::voice::OwnCall {
            phase: CallPhase::In,
            community: Some(CommunityId([5; 16])),
            group_id: Some(group),
            epoch: Some(3),
            ..Default::default()
        };
        s.voice.chat.lines = lines
            .iter()
            .map(|n| call_chat::CallLine {
                id: [*n; 16],
                user: UserId(ALICE),
                device: DeviceId(ALICE),
                text: call_chat::ChatText::new("hi".into()),
                ts_ms: 0,
                state: call_chat::LineState::Pending,
                log_seq: None,
                written: Some(Instant::now()),
                may_have_gone: false,
            })
            .collect();
        s
    }

    use call_chat::LineState::{Failed, Pending, Sent};

    #[tokio::test(start_paused = true)]
    async fn the_loop_fails_every_line_at_a_403_and_sends_none_by_itself() {
        let l = Loop::start(writing(GROUP, &[1, 2, 3]), |_, _| {
            Some(Err(Refused::Forbidden))
        });
        let failed = vec![(1, Failed), (2, Failed), (3, Failed)];
        assert_eq!(l.at(0.5).await, (vec![(1, 0)], failed.clone()));
        assert_eq!(l.at(200.5).await, (vec![(1, 0)], failed));
    }

    /// Eight lines written while there is no connection: all fail 30 s after they were written, and none goes out later.
    #[tokio::test(start_paused = true)]
    async fn the_loop_fails_every_line_30_s_after_it_was_written() {
        let all: Vec<u8> = (1..=8).collect();
        let l = Loop::start(writing(GROUP, &all), |_, _| None);
        assert!(l.at(29.5).await.1.iter().all(|(_, s)| *s == Pending));
        let (posted, lines) = l.at(30.1).await;
        assert!(lines.iter().all(|(_, s)| *s == Failed), "{lines:?}");
        assert_eq!(l.at(100.0).await.0, posted);
        // The answer that it cannot be taken now, each time.
        let l = Loop::start(writing(GROUP, &[1]), |_, _| Some(Err(Refused::NotNow)));
        assert_eq!(l.at(29.5).await.1, [(1, Pending)]);
        let (posted, lines) = l.at(30.1).await;
        assert!(posted.len() > 4, "{posted:?}");
        assert_eq!(lines, [(1, Failed)]);
        assert_eq!(l.at(100.0).await.0, posted);
    }

    /// One lost answer: the line is sent again under its id, and the next one still goes.
    #[tokio::test(start_paused = true)]
    async fn the_loop_sends_a_line_again_whose_answer_was_lost() {
        let l = Loop::start(writing(GROUP, &[1, 2]), |_, n| {
            (n > 1).then_some(Ok((n as u64, 1)))
        });
        let (posted, lines) = l.at(15.0).await;
        assert_eq!(posted[..2].iter().map(|p| p.0).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(lines, [(1, Sent), (2, Sent)]);
    }

    /// "Not sent" is said only of a line the instance cannot have.
    #[tokio::test(start_paused = true)]
    async fn the_loop_knows_which_failed_line_may_have_gone() {
        for (answer, may) in [
            (None, true),
            (Some(Err(Refused::Lost)), true),
            (Some(Err(Refused::NotNow)), false),
            (Some(Err(Refused::Never)), false),
            (Some(Err(Refused::Forbidden)), false),
        ] {
            let l = Loop::start(writing(GROUP, &[1]), move |_, _| answer);
            assert_eq!(l.at(30.1).await.1, [(1, Failed)]);
            let line = l.state.borrow().voice.chat.lines[0].clone();
            assert_eq!(line.may_have_gone, may, "{answer:?}");
        }
        // M1: given up on before its upload was out, it cannot have arrived.
        let l = Loop::start(writing(GROUP, &[1]), |_, _| None);
        l.script_unposted();
        assert_eq!(l.at(30.1).await.1, [(1, Failed)]);
        assert!(!l.state.borrow().voice.chat.lines[0].may_have_gone);
        // Refused at the second try: the first may have arrived.
        let l = Loop::start(writing(GROUP, &[1]), |_, n| {
            Some(Err(if n == 1 {
                Refused::Lost
            } else {
                Refused::Forbidden
            }))
        });
        assert_eq!(l.at(5.0).await.1, [(1, Failed)]);
        assert!(l.state.borrow().voice.chat.lines[0].may_have_gone);
    }

    /// A 429 is a wait and no failure, but it cannot keep a line past its time.
    #[tokio::test(start_paused = true)]
    async fn the_loop_waits_a_429_out_for_30_s_at_most() {
        let l = Loop::start(writing(GROUP, &[1]), |_, n| {
            Some(match n {
                1 => Err(Refused::Limited(Duration::from_secs(20))),
                _ => Ok((7, 1)),
            })
        });
        assert_eq!(l.at(19.5).await, (vec![(1, 0)], vec![(1, Pending)]));
        assert_eq!(l.at(20.5).await, (vec![(1, 0), (1, 20)], vec![(1, Sent)]));
        let l = Loop::start(writing(GROUP, &[1]), |_, _| {
            Some(Err(Refused::Limited(Duration::from_secs(12))))
        });
        assert_eq!(l.at(29.5).await.1, [(1, Pending)]);
        let (posted, lines) = l.at(30.1).await;
        assert_eq!(lines, [(1, Failed)]);
        assert_eq!(l.at(100.0).await.0, posted);
    }

    /// A share's quality that gets no answer, or is refused again and again, does not hold the lines back, and is still
    /// said once it is taken.
    #[tokio::test(start_paused = true)]
    async fn the_loop_sends_lines_past_a_quality_that_does_not_go() {
        let l = Loop::sharing(writing(GROUP, &[1, 2]), Some(q(720, 30)), |line, n| {
            (line != 0 || n > 4).then_some(Ok((n as u64, 1)))
        });
        let (posted, lines) = l.at(29.0).await;
        assert_eq!(posted[0], (0, 0), "the quality first");
        assert_eq!(lines, [(1, Sent), (2, Sent)], "{posted:?}");
        let l = Loop::sharing(writing(GROUP, &[1, 2]), Some(q(720, 30)), |line, n| {
            Some(if line != 0 {
                Ok((n as u64, 1))
            } else {
                Err(Refused::NotNow)
            })
        });
        let (posted, lines) = l.at(10.0).await;
        assert_eq!(lines, [(1, Sent), (2, Sent)], "{posted:?}");
        assert!(posted.iter().filter(|p| p.0 == 0).count() > 1, "{posted:?}");
    }

    /// Review I-B: a quality that is not taken now, again and again (a joiner's leaf that stays pending), is tried at
    /// doubling waits, not every second: each try reads the group's leaves again. A line still goes at once.
    #[tokio::test(start_paused = true)]
    async fn the_loop_backs_off_a_quality_that_is_never_taken_now() {
        let l = Loop::sharing(writing(GROUP, &[]), Some(q(720, 30)), |_, _| {
            Some(Err(Refused::NotNow))
        });
        let (posted, _) = l.at(60.0).await;
        let tries: Vec<u64> = posted.iter().filter(|p| p.0 == 0).map(|p| p.1).collect();
        assert!(tries.len() <= 7, "{tries:?}");
        assert!(tries.len() >= 4, "{tries:?}");
        let l = Loop::sharing(writing(GROUP, &[1]), Some(q(720, 30)), |line, n| {
            Some(if line == 0 {
                Err(Refused::NotNow)
            } else {
                Ok((n as u64, 1))
            })
        });
        let (posted, lines) = l.at(40.0).await;
        assert_eq!(lines, [(1, Sent)], "{posted:?}");
        let line_at = posted.iter().find(|p| p.0 == 1).map(|p| p.1);
        assert!(line_at.is_some_and(|at| at <= 2), "{posted:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn the_loop_drops_a_line_whose_call_ended() {
        let l = Loop::start(writing(GROUP, &[1]), |line, _| {
            (line == 2).then_some(Ok((1, 1)))
        });
        assert_eq!(l.at(2.5).await.0, [(1, 0)]);
        l.state.send_replace(Arc::new(writing([8; 16], &[2])));
        assert_eq!(
            l.at(3.5).await,
            (vec![(1, 0), (2, 2)], vec![(2, Sent)]),
            "the next call's line does not wait for the last one's answer"
        );
    }
}
