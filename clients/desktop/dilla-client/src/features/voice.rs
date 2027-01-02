//! Area **voice** (Task 17): the voice-state roster, join and leave, mute and deafen, the speaking signal.
//!
//! Ports: packages/client-core/src/calls/voice.ts (`VoiceBook`), the voice_self rules of
//! packages/client-core/src/worker/controller.ts (`voiceSelf`, `ownVoiceState`), and the call lifecycle of
//! packages/web/src/call/session.ts and packages/web/src/screens/voice/useCall.tsx that is not media.
//!
//! Receives op 50 `voice_state` from the gateway (`crate::sync::route`), through [`AreaFrames`].
//!
//! The media itself (LiveKit, the `dilla-sframe/1` transform, the devices) is `dilla-media`'s, which this crate does not
//! link: a joined call hands the media layer a [`MediaLink`] (the room's URL and token, and every epoch's keys as the
//! call group moves) through [`Voice::media`], never through a slice. The media layer reports back what the person
//! should see ([`Voice::set_speaking`], [`Voice::set_notice`], [`Voice::set_share`]).
//!
//! `Inner` has no per-area storage, so what the area keeps between calls of its handle (the reads in flight, the live
//! call, the last `voice_self`) is held in a registry keyed by the client ([`runtime`]); an entry goes with its client.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

use crate::calls::{CallPhase, Calls, MediaEpoch};
use crate::client::{Client, ClientError, Inner};
use crate::features::ring::{
    GatedJoin, OnRefused, Ring, afk_notice_after, read_afk, read_afk_anew,
};
use crate::gateway::frames::{Frame, Op, Value, voice_state_of};
use crate::seams::Http;
use crate::state::ring::AfkSnapshot;
use crate::state::voice::{CameraStart, LocalShare, OwnCall, VoiceNotice, VoiceParticipant};
use crate::state::{AppState, ChannelId, CommunityId, DeviceId, UserId};
use crate::sync::route::AreaFrames;

/// controller.ts `VOICE_SELF_RESENDS`: how often per join the own `voice_self` is sent again while the instance's
/// `voice_state` lacks it.
pub const VOICE_SELF_RESENDS: u8 = 3;
/// controller.ts `VOICE_SELF_RECONNECT_SENDS`: how often the reconnect sends a `voice_self` made while offline.
pub const VOICE_SELF_RECONNECT_SENDS: u8 = 1;
/// How long the end of a call whose media did not start may take before the person is told: the reads after it wait long
/// for a connection that is gone.
const START_FAILED_SAID: Duration = Duration::from_secs(3);
/// routes.ts `COMMUNITY_CALLS_MAX`.
pub const COMMUNITY_CALLS_MAX: usize = 4096;
/// stats.ts `STATS_EVERY_MS`: one coarse report per call every 10 s, at most.
pub const STATS_EVERY: Duration = Duration::from_secs(10);
/// How often a joined call's epoch keys are read again from the core (the engine applies the group's commits).
pub const EPOCH_POLL: Duration = Duration::from_millis(250);
/// routes.ts `postCallRtt`: the most an RTT report says, in ms (the instance refuses more).
pub const RTT_MAX_MS: u32 = 5000;

/// What a joined call hands the media layer. The token and the keys are zeroized when the last holder drops them; none
/// of it is ever in a slice, a log or a `Debug`.
pub struct MediaLink {
    pub channel: ChannelId,
    pub call_id: [u8; 16],
    pub group_id: [u8; 16],
    /// The LiveKit URL as the instance answered it.
    pub url: String,
    pub token: Zeroizing<String>,
    /// `(urls, username, credential)`.
    pub ice_servers: Vec<(Vec<String>, String, Zeroizing<String>)>,
    /// The instance's share cap in b/s (`CallStarted::max_share_bitrate_bps`), for the media layer's
    /// `CallOptions::share_cap_bps`.
    pub max_share_bitrate_bps: Option<u64>,
    /// The call group's newest epoch keys; the first is the join epoch's.
    pub epochs: watch::Receiver<Option<Arc<MediaEpoch>>>,
}

impl std::fmt::Debug for MediaLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaLink")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// stats.ts `callStatsReport`: `[candidate_type, relay_protocol|null, rtt_ms, fraction_lost_permille,
/// decrypt_failures, frames_encrypted]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallStatsReport {
    pub candidate_type: u64,
    pub relay_protocol: Option<u64>,
    pub rtt_ms: u64,
    pub fraction_lost_permille: u64,
    pub decrypt_failures: u64,
    pub frames_encrypted: u64,
}

/// What the person last asked of the microphone, told the moment they ask.
///
/// The published state says the same a moment later: it goes through the client's publisher, which may be busy with
/// core reads first. It knows nothing of a moderator's mute, so an open ask alone never opens the microphone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicAsk {
    pub muted: bool,
    pub deafened: bool,
    pub ptt_held: bool,
}

/// A snapshot read in flight (voice.ts `Read`): the frames that arrived meanwhile, applied again after its snapshot.
struct Read {
    id: u64,
    frames: Vec<Frame>,
    overflow: bool,
}

/// The call this device is in.
#[derive(Clone)]
struct Live {
    channel: ChannelId,
    call_id: [u8; 16],
    group_id: [u8; 16],
}

/// What the area keeps for one client between calls of its handle.
struct Runtime {
    reads: Vec<Read>,
    started: bool,
    /// Bumped by every join and leave: a task of an older one stops.
    generation: u64,
    /// The join in flight: dropping it cancels the join.
    joining: Option<oneshot::Sender<()>>,
    /// Closes once the join in flight has answered, its teardown done (controller.ts `joining.done`).
    join_done: Option<oneshot::Receiver<()>>,
    /// Closes once the latest leave has finished: its self-Remove (built again after a catch-up when refused for its
    /// epoch) and the group's forget. A join waits for it: both work on the call group by id, so a rejoin of the same
    /// call landing meanwhile would get a self-Remove of its new leaf and lose the group to the forget.
    leave_done: Option<watch::Receiver<()>>,
    /// A test's hold on the next leave with a call: it says when it got there, then waits to be let go.
    #[cfg(feature = "testing")]
    leave_hold: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
    /// As `leave_hold`, on the next [`Voice::set_share`].
    #[cfg(feature = "testing")]
    share_hold: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
    live: Option<Live>,
    /// The state does not say whether a slot is held: a camera shows as off from the press on ([`Voice::share_stopped`]).
    share_slot: ShareSlot,
    /// What this device shares, and in which join (`generation`): the state shows it a moment later ([`Voice::share`]).
    share: (u64, LocalShare),
    link: watch::Sender<Option<Arc<MediaLink>>>,
    /// What was last asked of the microphone ([`press`] is its only writer).
    mic_ask: watch::Sender<MicAsk>,
    /// The last `voice_self` sent: `(call, flags)`.
    last_self: Option<([u8; 16], u8)>,
    own_in_call: HashSet<[u8; 16]>,
    resends: Option<([u8; 16], u8)>,
    /// controller.ts `selfOffline`: a `voice_self` made while offline, owed to the instance: the reconnect sends it
    /// (at most [`VOICE_SELF_RECONNECT_SENDS`] times), apart from the re-send rule's own budget.
    self_offline: Option<([u8; 16], u8)>,
    last_stats: Option<std::time::Instant>,
    /// The platform holds the call ([`Voice::set_platform_hold`]): the others are told this device is muted and deafened,
    /// whatever its own switches say.
    platform_hold: bool,
    /// The newest AFK read seq of each community whose moderator move was acted on: a move is followed once per read
    /// that announces it.
    moved_seq: std::collections::HashMap<CommunityId, u64>,
}

impl Runtime {
    /// What this device shares in the join it is in.
    fn share(&self) -> LocalShare {
        let (join, share) = self.share;
        if join == self.generation {
            share
        } else {
            LocalShare::default()
        }
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            reads: Vec::new(),
            started: false,
            generation: 0,
            joining: None,
            join_done: None,
            leave_done: None,
            #[cfg(feature = "testing")]
            leave_hold: None,
            #[cfg(feature = "testing")]
            share_hold: None,
            live: None,
            share_slot: ShareSlot::default(),
            share: Default::default(),
            link: watch::channel(None).0,
            mic_ask: watch::channel(MicAsk::default()).0,
            last_self: None,
            own_in_call: HashSet::new(),
            resends: None,
            self_offline: None,
            last_stats: None,
            platform_hold: false,
            moved_seq: std::collections::HashMap::new(),
        }
    }
}

type Registry = Mutex<Vec<(Weak<Inner>, Arc<Mutex<Runtime>>)>>;

/// The join this device's voice area is in now: bumped by every join and leave, so a task of an older one can tell
/// ([`crate::features::call_send`]: an old press never lands in a rejoined call of the same group).
pub(crate) fn join_generation(inner: &Arc<Inner>) -> u64 {
    lock(&runtime(inner)).generation
}

/// A leave and a rejoin of the same call, as [`join_generation`] sees them (a test of a send that outlives its join).
#[cfg(test)]
pub(crate) fn leave_and_rejoin_for_test(inner: &Arc<Inner>) {
    lock(&runtime(inner)).generation += 2;
}

/// The area's runtime for `inner`'s client (created on first use; entries of stopped clients are dropped).
fn runtime(inner: &Arc<Inner>) -> Arc<Mutex<Runtime>> {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    let mut reg = REGISTRY
        .get_or_init(Registry::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reg.retain(|(w, _)| w.strong_count() > 0);
    let me = Arc::downgrade(inner);
    if let Some((_, rt)) = reg.iter().find(|(w, _)| w.ptr_eq(&me)) {
        return rt.clone();
    }
    let rt = Arc::new(Mutex::new(Runtime::default()));
    reg.push((me, rt.clone()));
    rt
}

fn lock(rt: &Mutex<Runtime>) -> std::sync::MutexGuard<'_, Runtime> {
    rt.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

static READ_IDS: AtomicU64 = AtomicU64::new(1);

/// The voice area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Voice {
    inner: Arc<Inner>,
    calls: Calls,
    states: watch::Receiver<Arc<AppState>>,
}

impl Client {
    /// The [`Voice`] handle.
    pub fn voice(&self) -> Voice {
        Voice {
            inner: self.inner().clone(),
            calls: self.calls(),
            states: self.state(),
        }
    }
}

impl AreaFrames for Voice {
    /// controller.ts `ownVoiceState` and voice.ts `frame`.
    fn on_frame(inner: &Arc<Inner>, f: &Frame) {
        let Ok(v) = voice_state_of(f) else {
            return;
        };
        let rt = runtime(inner);
        let own = inner.snapshot().account.device_id.map(|d| d.0);
        {
            let mut r = lock(&rt);
            for read in &mut r.reads {
                if read.frames.len() >= crate::state::voice::VOICE_MAX {
                    read.overflow = true;
                } else {
                    read.frames.push(f.clone());
                }
            }
            if own == Some(v.device_id) {
                own_voice_state(inner, &mut r, v.call_id, v.flags);
            }
        }
        let f = f.clone();
        inner.publish(move |s| {
            apply_frame(s, &f, own);
        });
    }
}

/// voice.ts `apply` against the published state: the frame lands in the channel whose call it is.
fn apply_frame(s: &mut AppState, f: &Frame, own: Option<[u8; 16]>) {
    let Ok(v) = voice_state_of(f) else {
        return;
    };
    let channels: HashSet<ChannelId> = s.channels.iter().map(|c| c.id).collect();
    let own_channel = s.voice.call.channel;
    let Some(channel) = s.voice.channel_of(v.call_id, |c| {
        channels.contains(&c) || own_channel == Some(c)
    }) else {
        return;
    };
    s.voice.apply(
        channel,
        v.call_id,
        VoiceParticipant {
            user_id: UserId(v.user_id),
            device_id: DeviceId(v.device_id),
            flags: v.flags,
            own: own == Some(v.device_id),
        },
    );
}

/// controller.ts `ownVoiceState`: while this device's own `voice_state` for its call lacks the self bits of the last
/// `voice_self`, it is sent again, at most [`VOICE_SELF_RESENDS`] times per join.
fn own_voice_state(inner: &Arc<Inner>, r: &mut Runtime, call: [u8; 16], flags: u8) {
    if flags & 1 == 0 {
        r.own_in_call.remove(&call);
        return;
    }
    if r.own_in_call.insert(call) {
        r.resends = Some((call, VOICE_SELF_RESENDS));
    }
    let Some((last_call, last)) = r.last_self else {
        return;
    };
    if last_call != call || (flags >> 1) & 3 == last {
        return;
    }
    match &mut r.resends {
        Some((c, left)) if *c == call && *left > 0 => *left -= 1,
        _ => return,
    }
    send_voice_self(inner, call, last);
}

fn send_voice_self(inner: &Arc<Inner>, call: [u8; 16], flags: u8) -> bool {
    let frame = Frame {
        op: Op::VOICE_SELF,
        n: 0,
        group_id: None,
        payload: vec![
            Value::Bytes(call.to_vec()),
            Value::Uint(u64::from(flags & 3)),
        ],
    };
    crate::gateway::frames::encode(&frame).is_ok_and(|b| inner.engine().send_gateway_frame(b))
}

fn rows(raw: &Value) -> Option<&[Value]> {
    match raw {
        Value::Array(a) => Some(a),
        _ => None,
    }
}

fn id16(v: &Value) -> Option<[u8; 16]> {
    match v {
        Value::Bytes(b) => <[u8; 16]>::try_from(b.as_slice()).ok(),
        _ => None,
    }
}

/// One live call of a community (L-HTTP-101): its channel, its id and who is in it.
pub type CommunityCall = (ChannelId, [u8; 16], Vec<crate::calls::CallParticipant>);

/// routes.ts `getCommunityCalls`: `[[channel_id, call_id, [[user, device, flags], ...]], ...]`.
pub fn decode_community_calls(body: &[u8]) -> Result<Vec<CommunityCall>, String> {
    let v = crate::gateway::frames::Value::decode(body).map_err(|e| format!("{e:?}"))?;
    let calls = rows(&v).ok_or("calls")?;
    if calls.len() > COMMUNITY_CALLS_MAX {
        return Err("calls: more than the bound".into());
    }
    let mut out = Vec::with_capacity(calls.len());
    for call in calls {
        let a = rows(call).filter(|a| a.len() >= 3).ok_or("call row")?;
        let channel = id16(&a[0]).ok_or("channel id")?;
        let call_id = id16(&a[1]).ok_or("call id")?;
        let people = rows(&a[2]).ok_or("participants")?;
        if people.len() > crate::calls::wire::CALL_PARTICIPANTS_MAX {
            return Err("participants: more than the bound".into());
        }
        let mut list = Vec::with_capacity(people.len());
        for p in people {
            let r = rows(p).filter(|r| r.len() >= 3).ok_or("participant")?;
            let flags = match r[2] {
                Value::Uint(f) if f <= 31 => f as u8,
                _ => return Err("voice flags".into()),
            };
            list.push(crate::calls::CallParticipant {
                user_id: id16(&r[0]).ok_or("user id")?,
                device_id: id16(&r[1]).ok_or("device id")?,
                flags,
            });
        }
        out.push((ChannelId(channel), call_id, list));
    }
    Ok(out)
}

fn participant_rows(
    people: &[crate::calls::CallParticipant],
    own: Option<[u8; 16]>,
) -> Vec<VoiceParticipant> {
    people
        .iter()
        .map(|p| VoiceParticipant {
            user_id: UserId(p.user_id),
            device_id: DeviceId(p.device_id),
            flags: p.flags,
            own: own == Some(p.device_id),
        })
        .collect()
}

/// The microphone state a toggle asks for (`true`: muted), from the device's own switches: a deafened device counts as
/// muted (the toggle then unmutes, which undeafens it too). While a moderator muted this user it is `E_MODERATOR_MUTED`
/// and nothing changes.
pub fn mute_after_toggle(
    self_mute: bool,
    self_deaf: bool,
    moderator_muted: bool,
) -> Result<bool, ClientError> {
    if moderator_muted {
        return Err(ClientError::Sync(
            crate::features::voice_moderation::E_MODERATOR_MUTED.to_owned(),
        ));
    }
    Ok(!(self_mute || self_deaf))
}

/// A press on the microphone's switches: told at once to whoever listens ([`Voice::mic_ask`]), and applied to the state
/// by the publisher when it gets to it. `ask` starts from what was asked before it, so a toggle turns the last press
/// around, published or not; it answers what `apply` puts in the state, or refuses, and then nothing is asked. The ask and
/// the queueing are one step under one lock, so two presses made at once end the same way in both. A moderator's mute is
/// read from the snapshot before that lock: one that lands in between does not refuse the press, but the state still
/// closes the microphone.
fn press<T: Send + 'static, E>(
    inner: &Arc<Inner>,
    ask: impl FnOnce(&mut MicAsk) -> Result<T, E>,
    apply: impl FnOnce(&mut AppState, T) + Send + 'static,
) -> Result<(), E> {
    let rt = runtime(inner);
    let r = lock(&rt);
    let mut asked = *r.mic_ask.borrow();
    let to = ask(&mut asked)?;
    r.mic_ask.send_replace(asked);
    inner.publish(move |s| apply(s, to));
    Ok(())
}

/// [`Voice::mic_ask`].
fn mic_asks(inner: &Arc<Inner>) -> watch::Receiver<MicAsk> {
    lock(&runtime(inner)).mic_ask.subscribe()
}

/// Asks for the mute that `to` makes of the last ask, or refuses as `to` does. Unmuting undeafens too.
fn press_muted(
    inner: &Arc<Inner>,
    to: impl FnOnce(MicAsk) -> Result<bool, ClientError>,
) -> Result<(), ClientError> {
    press(
        inner,
        |a| {
            a.muted = to(*a)?;
            a.deafened &= a.muted;
            Ok(a.muted)
        },
        |s, muted| {
            s.voice.self_mute = muted;
            s.voice.self_deaf &= muted;
        },
    )
}

/// [`Voice::set_muted`] without telling the call; `false`: refused, and nothing was asked.
fn ask_muted(inner: &Arc<Inner>, muted: bool) -> bool {
    if !muted && crate::features::voice_moderation::own_locked(&inner.snapshot()).0 {
        return false;
    }
    press_muted(inner, |_| Ok(muted)).is_ok()
}

/// [`Voice::toggle_mute`] without telling the call.
fn ask_toggle_mute(inner: &Arc<Inner>) -> Result<(), ClientError> {
    let locked = crate::features::voice_moderation::own_locked(&inner.snapshot()).0;
    press_muted(inner, |a| mute_after_toggle(a.muted, a.deafened, locked))
}

/// Asks for the deafen that `to` makes of the last ask; `false`: refused, and nothing was asked.
fn press_deafened(inner: &Arc<Inner>, to: impl FnOnce(MicAsk) -> bool) -> bool {
    let locked = crate::features::voice_moderation::own_locked(&inner.snapshot()).1;
    press(
        inner,
        |a| {
            a.deafened = to(*a);
            // A server-deafened user cannot undeafen: the instance holds the speaker closed.
            if locked && !a.deafened {
                return Err(());
            }
            Ok(a.deafened)
        },
        |s, deafened| s.voice.self_deaf = deafened,
    )
    .is_ok()
}

/// [`Voice::set_deafened`] without telling the call; `false`: refused, and nothing was asked.
fn ask_deafened(inner: &Arc<Inner>, deafened: bool) -> bool {
    press_deafened(inner, |_| deafened)
}

/// [`Voice::toggle_deafen`] without telling the call; `false`: refused, and nothing was asked.
fn ask_toggle_deafen(inner: &Arc<Inner>) -> bool {
    press_deafened(inner, |a| !a.deafened)
}

/// [`Voice::set_ptt_held`].
fn ask_ptt_held(inner: &Arc<Inner>, held: bool) {
    let _ = press(
        inner,
        |a| {
            a.ptt_held = held;
            Ok::<_, std::convert::Infallible>(held)
        },
        |s, held| s.voice.ptt_held = held,
    );
}

/// The join (its `generation`) in which this device was last given its sharing slot of a call, until it gave it back.
/// Locked for a request until its answer is in, so the requests keep their order over a rejoin of the same call too: a
/// late return of the join before never takes the slot, and with it the camera, of the join after.
type ShareSlot = Arc<tokio::sync::Mutex<Option<u64>>>;

/// Shares in the join `join`: asks for the slot (`ask(true)`) unless that join holds it, then shows the share (`place`,
/// which answers whether the join goes on). A slot for a join that was left meanwhile goes back at once. `hold` is a
/// test's.
async fn take_slot<A: Future<Output = Result<(), ClientError>>>(
    slot: &ShareSlot,
    join: u64,
    hold: impl Future<Output = ()>,
    ask: impl Fn(bool) -> A,
    place: impl FnOnce() -> bool,
) -> Result<bool, ClientError> {
    let mut slot = slot.lock().await;
    hold.await;
    if *slot != Some(join) {
        ask(true).await?;
        *slot = Some(join);
    }
    let placed = place();
    if !placed {
        let _ = ask(false).await;
        *slot = None;
    }
    Ok(placed)
}

/// Gives back the slot the join `join` holds, if it does.
async fn return_slot<A: Future<Output = Result<(), ClientError>>>(
    slot: &ShareSlot,
    join: u64,
    hold: impl Future<Output = ()>,
    ask: impl Fn(bool) -> A,
) {
    let mut slot = slot.lock().await;
    hold.await;
    if *slot == Some(join) {
        let _ = ask(false).await;
        *slot = None;
    }
}

/// Shows `share` as what this device publishes now.
fn show_share(s: &mut AppState, share: LocalShare) {
    // Share quality badge Task 3: the own share that ended leaves every watched set once it has been gone
    // more than 2 s; a quick restart keeps its watchers.
    if let Some(own) = s.account.device_id {
        let at = std::time::Instant::now();
        if s.voice.share.screen && !share.screen {
            crate::features::watching::stream_stopped(&mut s.voice, own, at);
        } else if !s.voice.share.screen && share.screen {
            crate::features::watching::stream_started(&mut s.voice, own, at);
        }
    }
    s.voice.share = share;
}

/// Places a share, only while this device is still in the join it was asked in (`generation`); whether it was placed.
/// `stopped` takes out what was stopped meanwhile. A leave counts itself first and resets the share after, so queued under
/// the same lock this comes before that reset, or not at all.
fn place_share(
    inner: &Arc<Inner>,
    generation: u64,
    mut share: LocalShare,
    stopped: impl FnOnce(&mut LocalShare),
) -> bool {
    let rt = runtime(inner);
    let mut r = lock(&rt);
    if r.generation != generation {
        return false;
    }
    // Under the lock that a stop takes after its press: one that is not seen here comes after this.
    stopped(&mut share);
    r.share = (generation, share);
    inner.publish(move |s| show_share(s, share));
    true
}

/// Takes the camera, or (`screen`) the screen share, out of what this device shares.
fn stop_share(inner: &Arc<Inner>, screen: bool) {
    let rt = runtime(inner);
    let mut r = lock(&rt);
    let mut share = r.share();
    if screen {
        share.screen = false;
        share.screen_audio = false;
    } else {
        share.camera = false;
    }
    r.share = (r.generation, share);
    inner.publish(move |s| {
        if !screen {
            s.voice.camera_start = CameraStart::Idle;
        }
        show_share(s, share);
    });
}

impl Voice {
    fn rt(&self) -> Arc<Mutex<Runtime>> {
        runtime(&self.inner)
    }

    fn inner_moderation(&self) -> crate::features::voice_moderation::VoiceModeration {
        crate::features::voice_moderation::VoiceModeration::new(self.inner.clone())
    }

    /// Whether the own user is server-muted (or deafened, which mutes) in `community` as the instance has it now: the
    /// moderation list is read again first. A mute that landed while a join was under way refuses the join's
    /// microphone publish, and the media session joins again with the microphone withheld (final review M3). A failed
    /// read answers the error.
    pub fn server_muted_now(
        &self,
        community: CommunityId,
    ) -> oneshot::Receiver<Result<bool, ClientError>> {
        let this = self.clone();
        self.inner.spawn(async move {
            this.inner_moderation()
                .load(community)
                .await
                .map_err(|_| ClientError::Stopped)??;
            // The list is placed by the publisher after the read answered: asked there.
            let (tx, rx) = oneshot::channel();
            this.inner.publish(move |s| {
                let locked = s.account.user_id.is_some_and(|own| {
                    crate::features::voice_moderation::moderated(s, community, own) != 0
                });
                let _ = tx.send(locked);
            });
            rx.await.map_err(|_| ClientError::Stopped)
        })
    }

    /// Starts following the instance: every community's calls are read on each ready (voice.ts `loadCommunity`, the
    /// worker's `loadCommunity` on ready), and again when a community is added. Idempotent.
    pub fn start(&self) {
        {
            let rt = self.rt();
            let mut r = lock(&rt);
            if r.started {
                return;
            }
            r.started = true;
        }
        let this = self.clone();
        let mut states = self.states.clone();
        drop(self.inner.spawn(async move {
            let mut seen: (u64, Vec<CommunityId>) = (u64::MAX, Vec::new());
            loop {
                let s = states.borrow_and_update().clone();
                let communities: Vec<CommunityId> = s.communities.iter().map(|c| c.id).collect();
                let online = s.connection.status == crate::state::ConnectionStatus::Online;
                if online && (s.connection.readies != seen.0 || communities != seen.1) {
                    let fresh: Vec<CommunityId> = if s.connection.readies == seen.0 {
                        communities
                            .iter()
                            .filter(|c| !seen.1.contains(c))
                            .copied()
                            .collect()
                    } else {
                        communities.clone()
                    };
                    if s.connection.readies != seen.0 {
                        this.send_offline_self();
                    }
                    seen = (s.connection.readies, communities);
                    for c in fresh {
                        // A failed read keeps what the frames show; the next ready reads again.
                        let _ = this.load_community(c).await;
                        let _ = this.inner_moderation().load(c).await;
                    }
                }
                if states.changed().await.is_err() {
                    return Ok(());
                }
            }
        }));
    }

    fn begin_read(&self) -> u64 {
        let id = READ_IDS.fetch_add(1, Ordering::Relaxed);
        let rt = self.rt();
        lock(&rt).reads.push(Read {
            id,
            frames: Vec::new(),
            overflow: false,
        });
        id
    }

    /// Ends read `id`: its frames, or `None` when more arrived than it keeps (its snapshot is then older than what the
    /// frames showed, and is not placed).
    fn end_read(&self, id: u64) -> Option<Vec<Frame>> {
        let rt = self.rt();
        let mut r = lock(&rt);
        let at = r.reads.iter().position(|x| x.id == id)?;
        let read = r.reads.remove(at);
        (!read.overflow).then_some(read.frames)
    }

    /// voice.ts `loadCommunity`: every live call of the community's voice channels (L-HTTP-101); a voice channel of
    /// the community it does not list has none.
    pub async fn load_community(&self, community: CommunityId) -> Result<(), ClientError> {
        use crate::http::routes::{GetCommunityCalls, NoBody};
        let id = self.begin_read();
        let answer = self
            .calls
            .routes()
            .0
            .call::<GetCommunityCalls>(&[&community.hex()], NoBody)
            .await;
        let frames = self.end_read(id);
        let raw = answer.map_err(|e| ClientError::Network(e.to_string()))?;
        let listed = decode_community_calls(&raw.0).map_err(ClientError::Sync)?;
        let Some(frames) = frames else {
            return Ok(());
        };
        let own = self.inner.snapshot().account.device_id.map(|d| d.0);
        self.inner.publish(move |s| {
            let listed_ids: HashSet<ChannelId> = listed.iter().map(|(c, _, _)| *c).collect();
            let voice_channels: Vec<ChannelId> = s
                .channels
                .iter()
                .filter(|c| c.community_id == community && c.kind == 1)
                .map(|c| c.id)
                .collect();
            for (channel, call, people) in &listed {
                s.voice
                    .place(*channel, Some(*call), participant_rows(people, own));
            }
            for ch in &voice_channels {
                if !listed_ids.contains(ch) {
                    s.voice.calls.remove(ch);
                }
            }
            let scope: HashSet<ChannelId> = listed_ids.into_iter().chain(voice_channels).collect();
            for f in &frames {
                if let Ok(v) = voice_state_of(f)
                    && s.voice
                        .channel_of(v.call_id, |c| scope.contains(&c))
                        .is_some_and(|c| scope.contains(&c))
                {
                    apply_frame(s, f, own);
                }
            }
        });
        Ok(())
    }

    /// voice.ts `loadChannel`: one channel's call (L-HTTP-100).
    pub async fn load_channel(&self, channel: ChannelId) -> Result<(), ClientError> {
        use crate::calls::CallRoutes;
        let id = self.begin_read();
        let answer = self.calls.routes().get_channel_call(&channel.0).await;
        let frames = self.end_read(id);
        let snap = answer.map_err(|e| ClientError::Sync(e.code.unwrap_or(e.detail)))?;
        let Some(frames) = frames else {
            return Ok(());
        };
        let own = self.inner.snapshot().account.device_id.map(|d| d.0);
        self.inner.publish(move |s| {
            s.voice.place(
                channel,
                snap.call_id,
                participant_rows(&snap.participants, own),
            );
            for f in &frames {
                if let Ok(v) = voice_state_of(f)
                    && s.voice.channel_of(v.call_id, |c| c == channel) == Some(channel)
                {
                    apply_frame(s, f, own);
                }
            }
        });
        Ok(())
    }

    /// The media layer's link to the joined call: `Some` while this device is in a call, `None` otherwise. The desktop
    /// joins the room when it turns `Some` and leaves it when it turns `None`.
    pub fn media(&self) -> watch::Receiver<Option<Arc<MediaLink>>> {
        lock(&self.rt()).link.subscribe()
    }

    /// What the person last asked of this device's microphone ([`Voice::set_muted`], [`Voice::toggle_mute`],
    /// [`Voice::set_deafened`], [`Voice::toggle_deafen`], [`Voice::set_ptt_held`]), told at the press: the published state
    /// follows once the publisher gets to it. A press that is refused asks nothing.
    ///
    /// Copy the value out in a statement of its own, `let ask = *voice.mic_ask().borrow();`. The borrow holds the channel,
    /// and each of those calls waits for it with the area's lock held: one made while a borrow lives, also a borrow in
    /// its own argument, waits for ever, and on the UI thread that is the whole window.
    ///
    /// The sender may outlive the client: `changed()` can wait for ever after the last ask, so whoever follows it ends
    /// with something else (the states, or the call).
    pub fn mic_ask(&self) -> watch::Receiver<MicAsk> {
        mic_asks(&self.inner)
    }

    /// Joins a voice channel's call (a channel of the published list: its community binds the call group). Leaves the
    /// call this device is in first. The phase moves in `AppState::voice.call` as the join goes ([`CallPhase`]); the
    /// answer comes once it has joined or ended without a call (its `E_*` code then also in `call.error`).
    pub fn join(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        self.join_after(channel, None)
    }

    /// [`Voice::join`]; with `ended`, as what follows by itself on the end of the call that was numbered so: a press on
    /// Leave or Join since then is the person's word, and this is `E_CANCELLED`.
    fn join_after(
        &self,
        channel: ChannelId,
        ended: Option<u64>,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        self.inner.spawn_holding(done_tx, async move {
            let community = this
                .inner
                .snapshot()
                .channel(channel)
                .map(|c| c.community_id)
                .ok_or(ClientError::UnknownChannel)?;
            this.join_inner(channel, Some(community), None, done_rx, ended)
                .await
        })
    }

    /// Joins a DM's or group DM's call (no community). Task 18's ring and DM call flows use it.
    pub fn join_dm(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        self.inner.spawn_holding(done_tx, async move {
            this.join_inner(channel, None, None, done_rx, None).await
        })
    }

    /// Takes over a join the ring area's gate already let through ([`Ring::join`]'s [`GatedJoin`]): this device follows
    /// it as its own call, as [`Voice::join`] does (the phases, then the media, the dock and the stage). The desktop
    /// answers a ring with [`Voice::join_dm`], which leaves this device's call before the gate posts anything; this entry
    /// is for a caller that already holds a gated join (`join_gated_follows_the_handed_join` in tests/ring.rs).
    pub fn join_gated(
        &self,
        channel: ChannelId,
        community: Option<CommunityId>,
        join: GatedJoin,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        self.inner.spawn_holding(done_tx, async move {
            this.join_inner(channel, community, Some(join), done_rx, None)
                .await
        })
    }

    /// The ring area's handle on this client (Task 18): every join goes through its gate, a mid-call block is recorded
    /// with it.
    fn ring(&self) -> Ring {
        Ring::of(self.inner.clone(), self.calls.clone())
    }

    async fn join_inner(
        &self,
        channel: ChannelId,
        community: Option<CommunityId>,
        given: Option<GatedJoin>,
        done_rx: oneshot::Receiver<()>,
        ended: Option<u64>,
    ) -> Result<(), ClientError> {
        let rt = self.rt();
        let still = |r: &Runtime| match ended {
            Some(g) if g != r.generation => Err(ClientError::Sync("E_CANCELLED".into())),
            _ => Ok(()),
        };
        let snap = self.inner.snapshot();
        // The state still shows a call that was left just now: whether there is one is asked of the area itself.
        let in_call = {
            let r = lock(&rt);
            still(&r)?;
            snap.voice.in_call() && (r.live.is_some() || r.joining.is_some())
        };
        if in_call && snap.voice.call.channel == Some(channel) {
            // Already in it: a handed-over join is dropped, which cancels it.
            drop(given);
            return Ok(());
        }
        if in_call && let Err(e) = self.leave_inner(Some(channel)).await {
            // The join never starts: the move is over, and the leave sounds.
            self.settle_move();
            return Err(e);
        }
        let (abort_tx, mut abort_rx) = oneshot::channel::<()>();
        // `done_rx` closes once this join has answered (its sender is held by the spawned task until the answer is sent:
        // [`Inner::spawn_holding`]): a leave meanwhile waits for it (controller.ts `joining.done`), so the cancelled
        // join's answer is in before the leave's.
        let generation = {
            let mut r = lock(&rt);
            still(&r)?;
            r.generation += 1;
            r.joining = Some(abort_tx);
            r.join_done = Some(done_rx);
            r.last_self = None;
            r.generation
        };
        self.inner
            .publish(move |s| begin_join(s, channel, community));
        // An earlier leave still in flight finishes first (its self-Remove and forget work on the group by id: see
        // `Runtime::leave_done`). A leave or a newer join meanwhile cancels this join as it would later.
        let leaving = lock(&rt).leave_done.clone();
        if let Some(mut leaving) = leaving {
            tokio::select! {
                _ = leaving.changed() => {}
                _ = &mut abort_rx => return Err(ClientError::Sync("E_CANCELLED".into())),
            }
        }
        let refusal = |inner: Arc<Inner>| -> OnRefused {
            let rt = rt.clone();
            Box::new(move |code: &str| {
                // A leave or a newer join came first: a cancelled join's end publishes nothing over theirs.
                if lock(&rt).generation != generation {
                    return;
                }
                let code = code.to_owned();
                inner.publish(move |s| {
                    if s.voice.call.channel == Some(channel) {
                        s.voice.end_call(OwnCall {
                            error: Some(code),
                            ..OwnCall::default()
                        });
                    }
                });
            })
        };
        let refused = |code: String| refusal(self.inner.clone())(&code);
        // Every join goes through the ring area's gate (Task 18, decision 4): a DM whose text group is send-blocked is
        // refused before anything reaches the instance (its block published for the stage), and the outcome ends a ring
        // of the channel. An answered ring hands its join over already gated. The gate runs `refusal` before it
        // publishes a block, so a published block never sits beside this call still joining; the `refused` calls
        // below are then no-ops (the call already left `channel`), and cover the answers the gate has no hook for.
        let join = match given {
            Some(mut join) => {
                join.on_refused(refusal(self.inner.clone()));
                join
            }
            None => match self
                .ring()
                .join_then(
                    channel,
                    community,
                    String::new(),
                    Some(refusal(self.inner.clone())),
                )
                .await
            {
                Ok(Ok(Ok(join))) => join,
                Ok(Ok(Err(block))) => {
                    log::warn!("voice: the join was blocked by its DM gate: {}", block.code);
                    refused(block.code.clone());
                    return Err(ClientError::Sync(block.code));
                }
                Ok(Err(e)) => {
                    log::warn!("voice: the join's gate failed ({})", e.code());
                    refused(e.to_string());
                    return Err(e);
                }
                Err(_) => {
                    log::warn!("voice: the join's gate did not answer (client stopped)");
                    return Err(ClientError::Stopped);
                }
            },
        };
        let mut phase = join.phase();
        let publish_phase = {
            let inner = self.inner.clone();
            async move {
                while phase.changed().await.is_ok() {
                    let p = *phase.borrow_and_update();
                    if p == CallPhase::Idle || p == CallPhase::In {
                        continue;
                    }
                    inner.publish(move |s| {
                        if s.voice.call.channel == Some(channel)
                            && s.voice.call.phase != CallPhase::Idle
                        {
                            s.voice.call.phase = p;
                        }
                    });
                }
                // The join ended (its phase sender went with it): the outcome branch answers.
                std::future::pending::<()>().await;
            }
        };
        let cancel = join.cancel_handle();
        let answer = join.outcome();
        tokio::pin!(answer);
        let outcome = tokio::select! {
            o = &mut answer => Some(o),
            _ = abort_rx => None,
            () = publish_phase => None,
        };
        if outcome.is_none() {
            // Left (or another join) while joining: the join is cancelled, and its own task leaves what it holds (a
            // call it started, its group: `leave_if_cancelled`) before it answers. That answer is awaited, so a leave
            // waiting on this join answers only after the teardown (controller.ts `leave`: `await joining.done`).
            cancel();
            let _ = answer.await;
        }
        {
            let mut r = lock(&rt);
            if r.generation == generation {
                r.joining = None;
                // Settled: a later leave has nothing of this join to wait for.
                r.join_done = None;
            }
        }
        let joined = match outcome {
            // Left (or another join) while joining: cancelled and torn down above.
            None => return Err(ClientError::Sync("E_CANCELLED".into())),
            Some(Err(e)) => {
                log::warn!("voice: the join's task failed ({})", e.code());
                refused(e.to_string());
                return Err(e);
            }
            Some(Ok(Err(r))) => {
                // join.rs logged the step, status and code that refused it.
                refused(r.code.clone());
                return Err(ClientError::Sync(r.code));
            }
            Some(Ok(Ok(j))) => j,
        };
        let live = Live {
            channel,
            call_id: joined.started.call_id,
            group_id: joined.group_id,
        };
        let first = Arc::new(joined.media);
        let (epochs_tx, epochs) = watch::channel(Some(first.clone()));
        let link = Arc::new(MediaLink {
            channel,
            call_id: live.call_id,
            group_id: live.group_id,
            url: joined.started.livekit_url.clone(),
            token: joined.started.token.clone(),
            ice_servers: joined.started.ice_servers.clone(),
            max_share_bitrate_bps: joined.started.max_share_bitrate_bps,
            epochs,
        });
        let current = {
            let mut r = lock(&rt);
            let current = r.generation == generation;
            if current {
                r.live = Some(live.clone());
                r.link.send_replace(Some(link));
            }
            current
        };
        if !current {
            // A leave raced the outcome: the call is left at once.
            let _ = self
                .calls
                .leave(live.group_id, live.call_id, joined.started.created)
                .await;
            return Err(ClientError::Sync("E_CANCELLED".into()));
        }
        let (epoch, code, roster) = epoch_fields(&first);
        let call_id = live.call_id;
        let group_id = live.group_id;
        let in_call: Vec<UserId> = roster.iter().map(|r| r.0).collect();
        self.inner.publish(move |s| {
            forget_media_failure(s);
            s.voice.call = OwnCall {
                phase: CallPhase::In,
                channel: Some(channel),
                next: None,
                community,
                call_id: Some(call_id),
                group_id: Some(group_id),
                epoch: Some(epoch),
                code: Some(code),
                error: None,
                changed_user: None,
                roster,
                ping_ms: None,
                rate_kbps: None,
                loss_pct: None,
            };
            // The list may not have been read when the join began; the call's roster names who was in before.
            s.voice.chat.joined_late |= others_in(s, community, in_call);
            // Wire 10: what was read while the call joined is taken now.
            crate::features::share_quality::take_pending(&mut s.voice);
        });
        // Product walk M5: a call started muted or deafened says so to the others at once.
        let flags = self.inner.snapshot().voice.self_flags();
        if flags != 0 || lock(&self.rt()).platform_hold {
            self.voice_self(call_id, flags);
        }
        self.follow_epochs(generation, live, epochs_tx, first.epoch);
        let _ = self.load_channel(channel).await;
        Ok(())
    }

    /// Reads the call group's keys again as its epoch moves, handing each new epoch to the media layer.
    fn follow_epochs(
        &self,
        generation: u64,
        live: Live,
        epochs: watch::Sender<Option<Arc<MediaEpoch>>>,
        mut last: u64,
    ) {
        let this = self.clone();
        drop(self.inner.spawn(async move {
            loop {
                tokio::time::sleep(EPOCH_POLL).await;
                if this.inner.engine().stopped() {
                    // The client stopped: the media goes with it.
                    let rt = this.rt();
                    let r = lock(&rt);
                    if r.generation == generation {
                        r.link.send_replace(None);
                    }
                    return Ok(());
                }
                if lock(&this.rt()).generation != generation {
                    return Ok(());
                }
                let judged = match this.calls.media_epoch(&live.group_id) {
                    // A leaf verdict is judged against the cached signed list of the leaf's user, which predates a
                    // device that user added since (a known contact's new device joining the call). Its leaf is
                    // unlisted only until a trust pass reads the newer list, which the engine starts on the epoch's
                    // apply but this poll can outrun. So, as controller.ts `sendWithTrustRetry` answers the same
                    // verdict, the group's leaves are read again and the gate judges once more; the core alone
                    // decides that second answer, and a device the fresh list leaves out or revokes still refuses.
                    // The media keys are dropped first, so nothing is sealed or opened while the refresh runs.
                    Err(e) if is_leaf_verdict(&e.code) => {
                        if epochs.borrow().is_some() {
                            epochs.send_replace(None);
                        }
                        // controller.ts `rekey`: the call is held (phase `paused`, the verdict's code, no changed
                        // contact) while the leaves are read again, so the stage says `voice.held` and hides its media.
                        let code = e.code.clone();
                        this.inner
                            .publish(move |s| hold_call(s, live.group_id, code, None));
                        let read =
                            crate::features::call_send::refresh_leaves(&this.inner, live.group_id)
                                .await;
                        if this.inner.engine().stopped()
                            || lock(&this.rt()).generation != generation
                        {
                            continue;
                        }
                        match this.calls.media_epoch(&live.group_id) {
                            // The lists could not be read again (or not in time): a verdict now is the cached list's,
                            // which may predate the device. It is no reason to leave: the call stays held, its keys
                            // dropped, and the next poll asks again (the shared read holds a failed list back for
                            // `WAIT_LIST`, so it is not read at every poll).
                            Err(e) if !read && is_leaf_verdict(&e.code) => continue,
                            judged => judged,
                        }
                    }
                    other => other,
                };
                match judged {
                    Ok(m) if hands_on(m.epoch, last, epochs.borrow().is_none()) => {
                        last = m.epoch;
                        let m = Arc::new(m);
                        let (epoch, code, roster) = epoch_fields(&m);
                        epochs.send_replace(Some(m));
                        this.inner.publish(move |s| {
                            if s.voice.call.group_id == Some(live.group_id) {
                                s.voice.call.epoch = Some(epoch);
                                s.voice.call.code = Some(code);
                                s.voice.call.roster = roster;
                                s.voice.call.error = None;
                                s.voice.call.changed_user = None;
                                crate::features::share_quality::prune_roster(&mut s.voice);
                            }
                        });
                    }
                    Ok(_) => {}
                    // controller.ts `onGroupChanged`: this device's own leaf is gone (another member committed its
                    // Remove: a voice takeover, the instance's leave report) or the group's state is lost. A call group
                    // is never resynced, so the call ends here as removed, with no self-Remove.
                    Err(_) if this.calls.own_leaf_gone(&live.group_id) => {
                        this.removed(generation, live).await;
                        return Ok(());
                    }
                    Err(e) => {
                        // WB security I1 (session.ts `dropKeys`): the gate refused the group's newest epoch (an
                        // identity change, a stale or unlisted device list). Every media key is dropped (the epochs
                        // turn `None`), so nothing is sealed under the old epoch and a removed member stops hearing
                        // this device; the next epoch the gate passes is handed on. The error stands until then; the
                        // ring area (Task 18) owns the paused flows.
                        if epochs.borrow().is_some() {
                            epochs.send_replace(None);
                        }
                        let code = e.code;
                        // controller.ts `rekey`: a changed identity (E_UMK_CHANGED) pauses this device, which stays in the
                        // call; any other trust block (unlisted, revoked, credential, tier, binding) blocks the call and
                        // the device leaves, the block recorded for the stage's notice (Task 18, RV-3).
                        if refused_epoch(&code) == RefusedEpoch::Leave {
                            let participants: Vec<UserId> = this
                                .inner
                                .snapshot()
                                .voice
                                .participants(live.channel)
                                .iter()
                                .map(|p| p.user_id)
                                .collect();
                            let recorded = this.ring().record_block(
                                live.channel,
                                code,
                                crate::state::ring::BlockWhen::Left,
                                participants,
                            );
                            let _ = recorded.await;
                            let _ = this.leave_inner(None).await;
                            return Ok(());
                        }
                        // controller.ts `rekey`: a changed identity's pause names the changed contact
                        // (`changedUser`), read again at every refusal, as the web reads it at every rekey.
                        let changed = if code == "E_UMK_CHANGED" {
                            let roster: Vec<UserId> = this
                                .inner
                                .snapshot()
                                .voice
                                .call
                                .roster
                                .iter()
                                .map(|r| r.0)
                                .collect();
                            crate::features::ring::pause_changed_user(
                                &this.inner,
                                live.group_id,
                                live.channel,
                                roster,
                            )
                            .await
                        } else {
                            None
                        };
                        this.inner
                            .publish(move |s| hold_call(s, live.group_id, code, changed));
                    }
                }
            }
        }));
    }

    /// Leaves the call (or stops the join in flight). The media goes first: the link turns `None` at once, so the media
    /// layer stops sealing and leaves the room, then this device's self-Remove is posted, and the call ends when this
    /// device was alone in it. (The web posts the self-Remove before it disconnects; here the keys stop first, so
    /// nothing is sent while the Remove is in flight. The instance's own leave report covers a Remove that fails.)
    ///
    /// Review HL I2: it answers `Ok` only once the instance acknowledged the leave (it took the self-Remove, a Remove
    /// of this leaf stands there already or was committed by another member, or it ended the call this device was alone
    /// in), or when there was no call to leave; a Remove refused otherwise, or whose answer was lost, answers
    /// `E_LEAVE_UNACKNOWLEDGED` (the call is left here all the same).
    pub fn leave(&self) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        self.inner.spawn(async move {
            match this.leave_acknowledged(None).await? {
                true => Ok(()),
                false => Err(ClientError::Sync("E_LEAVE_UNACKNOWLEDGED".into())),
            }
        })
    }

    /// Holds the next leave of a call after it has left the call here (media cut, Idle published) and before its
    /// self-Remove: the first receiver fires when it gets there, and it goes on once the sender is used or dropped.
    /// Never in a shipping build.
    #[cfg(feature = "testing")]
    pub fn hold_next_leave(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        lock(&self.rt()).leave_hold = Some((reached_tx, release_rx));
        (reached, release)
    }

    /// Holds the next [`Voice::set_share`] of a call, just before its request for or return of a sharing slot (it may need
    /// neither: a camera beside a screen share does not): the first receiver fires when it gets there, and it goes on once
    /// the sender is used or dropped. Never in a shipping build.
    #[cfg(feature = "testing")]
    pub fn hold_next_share(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        lock(&self.rt()).share_hold = Some((reached_tx, release_rx));
        (reached, release)
    }

    /// [`Voice::leave`] for a caller that moves on whatever the instance answered (a join's own leave, a trust block,
    /// a lost room).
    async fn leave_inner(&self, next: Option<ChannelId>) -> Result<(), ClientError> {
        self.leave_acknowledged(next).await.map(|_| ())
    }

    /// [`Voice::leave`] for a move: the call is left to join `next`, and the Idle it publishes says so
    /// ([`OwnCall::next`]), so a move does not sound as a leave. The join that follows, or the leave that undoes it,
    /// ends the pending state.
    pub fn leave_to(&self, next: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        self.inner.spawn(async move {
            match this.leave_acknowledged(Some(next)).await? {
                true => Ok(()),
                false => Err(ClientError::Sync("E_LEAVE_UNACKNOWLEDGED".into())),
            }
        })
    }

    /// Ends a pending move ([`OwnCall::next`]) that no join will follow: the call stays `Idle`, and the leave it
    /// stands for sounds. A call that is joining or joined is left alone.
    pub fn settle_move(&self) {
        self.inner.publish(|s| {
            if s.voice.call.phase == CallPhase::Idle {
                s.voice.call.next = None;
            }
        });
    }

    /// The leave; answers whether the instance acknowledged it (no call to leave: yes). `next` is the channel a move
    /// goes on to join, if any.
    async fn leave_acknowledged(&self, next: Option<ChannelId>) -> Result<bool, ClientError> {
        let rt = self.rt();
        // Closed once this leave and every earlier one have finished: `_leaving` is held until this returns (however it
        // returns), and this returns only after the earlier leave's receiver closed. A second leave (a double click, a
        // window handover beside the voice screen's leave, sign-out) finds no call, yet it answers, and a join waiting
        // on it goes on, only after the first leave's self-Remove and forget. Only backwards: a leave never waits on a
        // later one, so the chain has no cycle.
        let (_leaving, leave_done) = watch::channel(());
        let (live, joining, earlier) = {
            let mut r = lock(&rt);
            let earlier = r.leave_done.replace(leave_done);
            r.generation += 1;
            r.link.send_replace(None);
            r.last_self = None;
            r.self_offline = None;
            r.resends = None;
            r.own_in_call.clear();
            (
                r.live.take(),
                (r.joining.take(), r.join_done.take()),
                earlier,
            )
        };
        let answer: Result<bool, ClientError> = async {
            let (joining, join_done) = joining;
            drop(joining);
            let own = self.inner.snapshot().account.device_id;
            let snap = self.inner.snapshot();
            self.inner.publish(move |s| {
                if let (Some(ch), Some(d)) = (s.voice.call.channel, own) {
                    s.voice.drop_device(ch, d);
                }
                s.voice.end_call(OwnCall {
                    next,
                    ..OwnCall::default()
                });
            });
            // A join in flight was cancelled just above: this answers once it has torn down (its self-Remove posted, a
            // call it started left), as controller.ts `leave` awaits `joining.done`.
            if let Some(done) = join_done {
                let _ = done.await;
            }
            let Some(live) = live else {
                return Ok(true);
            };
            #[cfg(feature = "testing")]
            {
                let hold = lock(&rt).leave_hold.take();
                if let Some((reached, release)) = hold {
                    let _ = reached.send(());
                    let _ = release.await;
                }
            }
            let alone = leave_is_alone(&snap, live.channel, own);
            let left = self
                .calls
                .leave(live.group_id, live.call_id, alone)
                .await
                .map_err(|_| ClientError::Stopped)??;
            Ok(left.proposed || left.ended)
        }
        .await;
        if let Some(mut earlier) = earlier {
            let _ = earlier.changed().await;
        }
        answer
    }

    /// session.ts `onRoomEnd` → `leave('lost')`: the call's LiveKit room ended on its own (a newer device of this user
    /// took voice over, the room closed, the connection gave up for good). The call is left as a leave leaves it (its
    /// self-Remove posted; one the instance already holds is fine), `call.error` says why (`code`: `E_REMOVED`,
    /// `E_CALL_ENDED`, `E_DISCONNECTED`), and the community's AFK snapshot is read again, so a takeover's notice ("Voice
    /// moved to your other device.") shows. Only the call `call` ends: a newer call of this device is left alone.
    pub fn lost(&self, call: [u8; 16], code: &str) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        let code = code.to_owned();
        self.inner.spawn(async move {
            this.end_lost(call, code, None).await;
            Ok(())
        })
    }

    /// Watches for a cut of this device while the media of `channel`'s call joins ([`CutWatch`]).
    pub fn watch_cuts(&self, channel: ChannelId) -> CutWatch {
        let snap = self.inner.snapshot();
        let community = snap.channel(channel).map(|c| c.community_id);
        let held = community.and_then(|c| snap.ring.afk.get(&c).cloned());
        if let (Some(c), None) = (community, &held) {
            drop(read_afk(&self.inner, c, true));
        }
        CutWatch {
            inner: self.inner.clone(),
            channel,
            community,
            held,
        }
    }

    /// The media of `call` did not start (`code`). It ends as [`lost`](Voice::lost) ends it, but it is never started again:
    /// a start that always fails would not stop. `cuts` were watched since before the start: a person a moderator moved
    /// after that follows the move, an older one is not followed again. The person is told
    /// ([`VoiceNotice::MediaFailed`]) unless they are in a call again, or the instance says that it cut them meanwhile.
    pub fn start_failed(
        &self,
        call: [u8; 16],
        code: &str,
        cuts: &CutWatch,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        let code = code.to_owned();
        let cuts = cuts.clone();
        self.inner.spawn(async move {
            let say = || {
                let cuts = cuts.clone();
                this.inner.publish(move |s| {
                    if s.voice.call.phase == CallPhase::Idle && !cuts.told(s) {
                        s.voice.notice = Some(VoiceNotice::MediaFailed);
                    }
                });
            };
            let mut end = std::pin::pin!(this.end_lost(call, code, Some(&cuts)));
            let ended = match tokio::time::timeout(START_FAILED_SAID, &mut end).await {
                Ok(ended) => ended,
                Err(_) => {
                    say();
                    end.await
                }
            };
            if ended {
                say();
            }
            Ok(())
        })
    }

    /// Ends `call` ([`Voice::lost`]), if this device is still in it: whether it was. `starting`: its media had not started
    /// ([`Voice::start_failed`]). Any other call of a deafened member that the room gave up is started again.
    async fn end_lost(&self, call: [u8; 16], code: String, starting: Option<&CutWatch>) -> bool {
        let restarts = starting.is_none() && code == "E_DISCONNECTED";
        let ended = {
            let rt = self.rt();
            let r = lock(&rt);
            if r.live.as_ref().is_none_or(|l| l.call_id != call) {
                return false;
            }
            // The leave below is the next.
            r.generation + 1
        };
        let snap = self.inner.snapshot();
        let (community, channel) = (snap.voice.call.community, snap.voice.call.channel);
        // A given-up room may start the call again: the leave is a move until the rejoin decision below. Any other
        // end is a plain leave, which sounds at once.
        let _ = self.leave_inner(channel.filter(|_| restarts)).await;
        // The /rtc gate refuses a deafened member's old token, even on a signalling resume: the room gave up
        // (`E_DISCONNECTED`), and the call is started again with a token of the grant as it is now. The list is read
        // first: the nudge that says "deafened" may not have landed yet.
        if restarts && let (Some(community), Some(channel)) = (community, channel) {
            // The AFK snapshot too: a pending cut of this device (a moderator's disconnect or move, a takeover, an AFK
            // cut) is why the room gave up, and the call is not started again (M1, R30).
            let _ = self.inner_moderation().load(community).await;
            // Only a snapshot read now can say that nothing cut this device: one held from before may be older than the cut.
            let afk_read = matches!(read_afk_anew(&self.inner, community).await, Ok(Ok(())));
            // The list and the snapshot are placed by the publisher after the reads answered: asked there.
            let (tx, rx) = oneshot::channel();
            self.inner.publish(move |s| {
                // The call's community is read before the leave cleared it.
                let _ = tx.send(rejoin_after_give_up(s, community, afk_read));
            });
            if rx.await.unwrap_or(false) {
                let _ = self.join_after(channel, Some(ended)).await;
                return true;
            }
        }
        // No rejoin: the call is over for good, and it sounds as a leave now, not after the reads below.
        self.settle_move();
        self.after_end(community, Some(code), ended, starting).await;
        true
    }

    /// controller.ts `lost`: this device's own leaf is gone from the call group of `live` (generation `generation`), so
    /// the call ends with no self-Remove: the media's link goes, the group is forgotten, the own entry leaves the room,
    /// and the AFK snapshot is read again (a takeover's notice).
    async fn removed(&self, generation: u64, live: Live) {
        let ended = generation + 1;
        {
            let rt = self.rt();
            let mut r = lock(&rt);
            if r.generation != generation {
                return;
            }
            r.generation = ended;
            r.link.send_replace(None);
            r.live = None;
            r.last_self = None;
            r.self_offline = None;
            r.resends = None;
            r.own_in_call.clear();
        }
        self.calls.forget(&live.group_id);
        let snap = self.inner.snapshot();
        let (own, community) = (snap.account.device_id, snap.voice.call.community);
        self.inner
            .publish(move |s| ended_removed(s, live.channel, own));
        self.after_end(community, None, ended, None).await;
    }

    /// After a call ended on its own: its reason stands in `call.error` (unless a newer call started meanwhile), and the
    /// community's AFK snapshot is read again, so the takeover or AFK move it announces shows. `ended`: see
    /// [`Voice::join_after`]; `starting`: see [`Voice::end_lost`].
    async fn after_end(
        &self,
        community: Option<CommunityId>,
        error: Option<String>,
        ended: u64,
        starting: Option<&CutWatch>,
    ) {
        if error.is_some() {
            self.inner.publish(move |s| {
                if s.voice.call.phase == CallPhase::Idle {
                    s.voice.call.error = error;
                }
            });
        }
        if let Some(c) = community {
            let _ = read_afk_anew(&self.inner, c).await;
            self.follow_move(c, ended, starting).await;
        }
        // No join followed: the call is over for good, and it sounds as a leave.
        self.inner.publish(|s| {
            if s.voice.call.phase == CallPhase::Idle {
                s.voice.call.next = None;
            }
        });
    }

    /// A moderator moved this device (AFK reason 4 with `moved_to`): the call it left ended, so it joins the destination,
    /// once per landed read (as Move to does). The device sees the same pending entry in every community's snapshot, so
    /// only the call's own community is read, and only a destination in it counts. Reason 5 (disconnected) joins nothing.
    /// A call that was still `starting` follows only a move newer than its start.
    async fn follow_move(&self, community: CommunityId, ended: u64, starting: Option<&CutWatch>) {
        let cuts = starting.cloned();
        let seen = lock(&self.rt()).moved_seq.get(&community).copied();
        // The read's snapshot is placed by the publisher, after `read_afk_anew` answered: it is read there.
        let (tx, rx) = oneshot::channel();
        self.inner.publish(move |s| {
            let newer = cuts.is_none_or(|c| c.told(s));
            let _ = tx.send(move_to_follow(s, community, seen).filter(|_| newer));
        });
        let Ok(Some((to, seq))) = rx.await else {
            return;
        };
        lock(&self.rt()).moved_seq.insert(community, seq);
        let _ = self.join_after(to, Some(ended)).await;
    }

    /// controller.ts `voiceSelf`: kept as the last one for the call (before the online check, so the re-send rule
    /// covers a press made offline), and sent only while online; one made offline is owed to the reconnect.
    fn voice_self(&self, call: [u8; 16], flags: u8) {
        let online =
            self.inner.snapshot().connection.status == crate::state::ConnectionStatus::Online;
        let rt = self.rt();
        let mut r = lock(&rt);
        // The platform's hold is read under the same lock it is set under ([`Voice::set_platform_hold`]), so no send made
        // around a change says the other: while held the others are told muted and deafened (`voice_self`'s two bits).
        let flags = if r.platform_hold { flags | 0b11 } else { flags };
        r.last_self = Some((call, flags));
        if !online {
            r.self_offline = Some((call, VOICE_SELF_RECONNECT_SENDS));
            return;
        }
        r.self_offline = None;
        drop(r);
        send_voice_self(&self.inner, call, flags);
    }

    /// controller.ts `sendOfflineSelf`: the reconnect sends the `voice_self` made while offline, for the call it was
    /// made in, at most [`VOICE_SELF_RECONNECT_SENDS`] times.
    fn send_offline_self(&self) {
        let rt = self.rt();
        let mut r = lock(&rt);
        let (Some((owed_call, left)), Some((call, flags))) = (r.self_offline, r.last_self) else {
            r.self_offline = None;
            return;
        };
        if owed_call != call || left == 0 {
            r.self_offline = None;
            return;
        }
        r.self_offline = (left > 1).then_some((call, left - 1));
        drop(r);
        send_voice_self(&self.inner, call, flags);
    }

    /// The platform holds the call (`true`: another call or the system took the audio; a phone's call session closes the
    /// media) or lets it go. While held, the call's others are told this device is muted and deafened (`voice_self`), and
    /// its own switches stay as the person left them: the release tells them those again.
    pub fn set_platform_hold(&self, on: bool) {
        let changed = {
            let rt = self.rt();
            let mut r = lock(&rt);
            std::mem::replace(&mut r.platform_hold, on) != on
        };
        if changed {
            self.self_changed();
        }
    }

    /// The flags changed: the call this device is in is told (`voice_self`).
    fn self_changed(&self) {
        let rt = self.rt();
        let call = lock(&rt).live.as_ref().map(|l| l.call_id);
        let inner = self.inner.clone();
        let this = self.clone();
        // The flags are read after the publisher applied the press.
        inner.publish(move |s| {
            if let Some(call) = call
                && s.voice.call.phase == CallPhase::In
            {
                this.voice_self(call, s.voice.self_flags());
            }
        });
    }

    /// Mutes or unmutes this device's microphone in the current call (and before one: a join starts muted). Unmuting
    /// a deafened device undeafens it too (session.ts `setMuted`). The user panel (Task 8) calls it.
    /// While a moderator muted or deafened this user in the call's community the toggle changes nothing
    /// ([`Voice::toggle_mute`] says why).
    pub fn set_muted(&self, muted: bool) {
        if ask_muted(&self.inner, muted) {
            self.self_changed();
        }
    }

    /// Flips this device's microphone mute. While a moderator muted (or deafened) this user it answers
    /// `E_MODERATOR_MUTED` and `self_mute` stays as it is. It turns around what was last asked ([`Voice::mic_ask`]), not
    /// what is published yet: unmute and mute pressed one after the other end muted.
    pub fn toggle_mute(&self) -> Result<(), ClientError> {
        ask_toggle_mute(&self.inner)?;
        self.self_changed();
        Ok(())
    }

    /// Deafens or undeafens this device. A deafened device is muted too; undeafening restores the mute it had before
    /// (session.ts `setDeafened`). The user panel (Task 8) calls it.
    pub fn set_deafened(&self, deafened: bool) {
        if ask_deafened(&self.inner, deafened) {
            self.self_changed();
        }
    }

    /// Flips this device's deafen, from what was last asked as [`Voice::toggle_mute`] does. While a moderator deafened
    /// this user it never undeafens.
    pub fn toggle_deafen(&self) {
        if ask_toggle_deafen(&self.inner) {
            self.self_changed();
        }
    }

    /// Push to talk is held (`true`) or released.
    pub fn set_ptt_held(&self, held: bool) {
        ask_ptt_held(&self.inner, held);
    }

    /// The devices heard speaking now (the media layer's speaking detector).
    pub fn set_speaking(&self, devices: std::collections::BTreeSet<DeviceId>) {
        self.inner.publish(move |s| {
            // session.ts: nobody is heard speaking while the call is paused (its keys are dropped).
            if s.voice.call.paused() {
                s.voice.speaking.clear();
            } else if s.voice.speaking != devices {
                s.voice.speaking = devices;
            }
        });
    }

    /// The remote devices whose media is connected, and those a screen stream arrives from (the media layer's peers: what
    /// the web's `call.state.tiles` lists).
    pub fn set_media_peers(
        &self,
        remotes: Vec<crate::state::voice::SfuRemote>,
        verified: std::collections::BTreeSet<DeviceId>,
        screens: std::collections::BTreeSet<DeviceId>,
    ) {
        self.inner.publish(move |s| {
            if s.voice.sfu_remotes != remotes {
                s.voice.sfu_remotes = remotes;
            }
            if s.voice.verified_peers != verified {
                s.voice.verified_peers = verified;
            }
            if s.voice.screen_streams != screens {
                // A sharer whose stream stopped loses its quality (wire 10): a restarted share says it again.
                let before = std::mem::replace(&mut s.voice.screen_streams, screens.clone());
                crate::features::share_quality::prune_stopped(
                    &mut s.voice,
                    &before,
                    &screens,
                    std::time::Instant::now(),
                );
            }
        });
    }

    /// Wire 10: the quality this device's screen share is published at now (`None`: no screen share runs). The call is
    /// told on a start and on each change, and again whenever its group's epoch moves while the share runs
    /// ([`crate::features::share_quality`]).
    pub fn set_share_quality(&self, quality: Option<crate::state::voice::ShareSetting>) {
        crate::features::share_quality::set_own(&self.inner, quality);
    }

    /// Wire 10: the screen streams (their devices) this device is watching now, steady for a while already (the
    /// desktop waits out its own redraws). The call is told when the set changes, and again after each new epoch while
    /// it is not empty ([`crate::features::watching`]). The own stream is never counted, so it need not be left out.
    pub fn set_watching(&self, streams: &std::collections::BTreeSet<DeviceId>) {
        let streams = streams.iter().map(|d| d.0).collect();
        crate::features::share_quality::set_watching(&self.inner, streams);
    }

    /// The link's ping the media read for the call `call` (`None`: none measured now). A call left meanwhile, or
    /// another call, takes nothing.
    pub fn set_ping(&self, call: [u8; 16], ms: Option<u32>) {
        self.inner.publish(move |s| {
            let c = &mut s.voice.call;
            if c.call_id == Some(call) && c.phase == CallPhase::In && c.ping_ms != ms {
                c.ping_ms = ms;
            }
        });
    }

    /// The link's rate, `(up, down)` kb/s (session.ts `linkTick`'s sample), for the dock and the call bar; ignored unless it
    /// is this device's live call.
    pub fn set_rate(&self, call: [u8; 16], kbps: Option<(u32, u32)>) {
        self.inner.publish(move |s| {
            let c = &mut s.voice.call;
            if c.call_id == Some(call) && c.phase == CallPhase::In && c.rate_kbps != kbps {
                c.rate_kbps = kbps;
            }
        });
    }

    /// The link's packet loss in percent (stats.ts `linkSample`'s `lossPct`), for the dock's quality; ignored unless it
    /// is this device's live call.
    pub fn set_loss(&self, call: [u8; 16], pct: Option<f32>) {
        self.inner.publish(move |s| {
            let c = &mut s.voice.call;
            if c.call_id == Some(call) && c.phase == CallPhase::In && c.loss_pct != pct {
                c.loss_pct = pct;
            }
        });
    }

    /// What the media layer reported, or `None` to dismiss it.
    pub fn set_notice(&self, notice: Option<VoiceNotice>) {
        self.inner.publish(move |s| s.voice.notice = notice);
    }

    /// The camera on its way up ([`CameraStart`]), for the camera button; nothing when `still` says no as it is published
    /// (the camera was stopped meanwhile, which showed already).
    pub fn set_camera_start(
        &self,
        start: CameraStart,
        still: impl FnOnce() -> bool + Send + 'static,
    ) {
        self.inner.publish(move |s| {
            if still() {
                s.voice.camera_start = start;
            }
        });
    }

    /// The person stopped the camera, or (`screen`) the screen share: it shows as off from the press on, whatever the call
    /// waits for. The [`Voice::set_share`] that follows gives the sharing slot back.
    pub fn share_stopped(&self, screen: bool) {
        stop_share(&self.inner, screen);
    }

    /// What this device shares now, with what the state does not show yet: whoever changes a part of it starts from this,
    /// or the change takes back what was placed just before.
    pub fn share(&self) -> LocalShare {
        lock(&self.rt()).share()
    }

    /// What this device publishes besides its microphone. Starting a camera or screen share asks the instance for a
    /// sharing slot first (`POST /v1/calls/{id}/share`); stopping the last one shows it as off, then frees the slot. An
    /// answer that comes once this device has left that join is `E_NO_CALL` and changes nothing here, not even after a
    /// rejoin of the same call, and a slot it grants goes back.
    pub fn set_share(&self, share: LocalShare) -> oneshot::Receiver<Result<(), ClientError>> {
        self.set_share_unless(share, |_| {})
    }

    /// [`Voice::set_share`], where `stopped` takes out what the person stopped meanwhile, as `share` is placed: it
    /// showed as off at the press ([`Voice::share_stopped`]) and stays so.
    pub fn set_share_unless(
        &self,
        share: LocalShare,
        stopped: impl FnOnce(&mut LocalShare) + Send + 'static,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let this = self.clone();
        self.inner.spawn(async move {
            use crate::http::routes::{NoBody, Raw, ShareCall, UnshareCall};
            let no_call = || Err(ClientError::Sync("E_NO_CALL".into()));
            let (call, generation, slot) = {
                let rt = this.rt();
                let r = lock(&rt);
                let Some(live) = &r.live else {
                    return no_call();
                };
                (live.call_id, r.generation, r.share_slot.clone())
            };
            let hex = crate::state::hex(&call);
            let ask = |on: bool| {
                let (calls, hex) = (this.calls.clone(), hex.clone());
                async move {
                    let http = &calls.routes().0;
                    let answer = if on {
                        let asked = http.call::<ShareCall>(&[&hex], Raw(vec![0x80])).await;
                        asked.map(drop)
                    } else {
                        http.call::<UnshareCall>(&[&hex], NoBody).await.map(drop)
                    };
                    answer.map_err(|e| ClientError::Sync(code_of(&e)))
                }
            };
            let place = || place_share(&this.inner, generation, share, stopped);
            #[cfg(feature = "testing")]
            let hold = this.held_share();
            #[cfg(not(feature = "testing"))]
            let hold = std::future::ready(());
            let placed = if share.camera || share.screen {
                take_slot(&slot, generation, hold, ask, place).await?
            } else {
                let placed = place();
                return_slot(&slot, generation, hold, ask).await;
                placed
            };
            if placed { Ok(()) } else { no_call() }
        })
    }

    /// Whether this device holds a sharing slot of its call, as far as it was told.
    pub async fn holds_share_slot(&self) -> bool {
        let (slot, generation) = self.share_slot();
        *slot.lock().await == Some(generation)
    }

    /// The instance took the sharing slot back by itself (this device's last camera or screen track went): the next
    /// [`Voice::set_share`] asks for one again.
    pub async fn share_slot_withdrawn(&self) {
        *self.share_slot().0.lock().await = None;
    }

    fn share_slot(&self) -> (ShareSlot, u64) {
        let rt = self.rt();
        let r = lock(&rt);
        (r.share_slot.clone(), r.generation)
    }

    /// Waits where [`Voice::hold_next_share`] holds.
    #[cfg(feature = "testing")]
    async fn held_share(&self) {
        let hold = lock(&self.rt()).share_hold.take();
        if let Some((reached, release)) = hold {
            let _ = reached.send(());
            let _ = release.await;
        }
    }

    /// controller.ts `rtt` (Signal task 8c): this device's RTT to the SFU in ms (0..=5000, clamped), or `None` to clear it,
    /// for the others' per-person ping: `POST /v1/calls/{id}/rtt` `[ms]` or `[]`, which the instance writes as this
    /// device's `dilla.rtt` attribute (no call token may write its own attributes). `true` once stored; `false` when the
    /// instance refused it by rate (429) or by room (404, a reconnect not landed yet), so the caller does not count it as
    /// sent and its next sample tries again. `E_NO_CALL` with no call.
    pub fn report_rtt(&self, ms: Option<u32>) -> oneshot::Receiver<Result<bool, ClientError>> {
        let this = self.clone();
        self.inner.spawn(async move {
            use crate::http::routes::{PostCallRtt, Raw};
            let call = lock(&this.rt()).live.as_ref().map(|l| l.call_id);
            let Some(call) = call else {
                return Err(ClientError::Sync("E_NO_CALL".into()));
            };
            let body = match ms {
                Some(ms) => Value::Array(vec![Value::Uint(u64::from(ms.min(RTT_MAX_MS)))]).encode(),
                None => vec![0x80],
            };
            let hex = crate::state::hex(&call);
            match this
                .calls
                .routes()
                .0
                .call::<PostCallRtt>(&[&hex], Raw(body))
                .await
            {
                Ok(()) => Ok(true),
                Err(crate::seams::HttpError::Status {
                    status: 429 | 404, ..
                }) => Ok(false),
                Err(e) => Err(ClientError::Sync(code_of(&e))),
            }
        })
    }

    /// controller.ts `stats`: one coarse report of `call` (op 58), at most every [`STATS_EVERY`]; `false` when it was
    /// not sent (`call` is not the one this device is in, throttled, offline).
    pub fn send_stats(&self, call: [u8; 16], report: CallStatsReport) -> bool {
        let rt = self.rt();
        let mut r = lock(&rt);
        if r.live.as_ref().is_none_or(|l| l.call_id != call) {
            return false;
        }
        if r.last_stats.is_some_and(|t| t.elapsed() < STATS_EVERY) {
            return false;
        }
        let sent =
            stats_frame(call, &report).is_ok_and(|b| self.inner.engine().send_gateway_frame(b));
        if sent {
            r.last_stats = Some(std::time::Instant::now());
        }
        sent
    }
}

/// The gateway frame of one coarse report of `call` (op 58, `n` 0: a fire-and-forget frame on the open socket, never a
/// request and never HTTP).
pub fn stats_frame(
    call: [u8; 16],
    report: &CallStatsReport,
) -> Result<Vec<u8>, crate::gateway::frames::FrameError> {
    crate::gateway::frames::encode(&Frame {
        op: Op::CALL_STATS,
        n: 0,
        group_id: None,
        payload: vec![
            Value::Bytes(call.to_vec()),
            Value::Array(vec![
                Value::Uint(report.candidate_type),
                report.relay_protocol.map_or(Value::Null, Value::Uint),
                Value::Uint(report.rtt_ms),
                Value::Uint(report.fraction_lost_permille),
                Value::Uint(report.decrypt_failures),
                Value::Uint(report.frames_encrypted),
            ]),
        ],
    })
}

/// The destination of a moderator's move this device follows after `community`'s call ended: the community's AFK read
/// says reason 4 with `moved_to`, the destination is a voice channel of that community (the device sees the same pending
/// entry in every community's snapshot, so a snapshot of another community never counts), the read is newer than the
/// last one acted on (`seen`), and this device is not already in another call. With the read's seq.
/// Whether a call the room gave up on (`E_DISCONNECTED`) is started again: only for a member a moderator deafened (the
/// /rtc gate refused its old token, even on a signalling resume), and never while the community's AFK snapshot holds a
/// pending cut of this device (final review M1, ruling R30): a moderator's disconnect or move, a takeover or an AFK cut
/// is why it left, and joining again would undo it. Nor when that snapshot could not be read anew (`afk_read`): the one
/// held may be from before the cut. A move is followed by [`Voice::after_end`] instead.
fn rejoin_after_give_up(s: &AppState, community: CommunityId, afk_read: bool) -> bool {
    let cut = !afk_read
        || s.ring
            .afk
            .get(&community)
            .is_some_and(|a| a.pending || a.pending_reason != 0);
    !cut && s.account.user_id.is_some_and(|own| {
        crate::features::voice_moderation::moderated(s, community, own)
            & crate::state::voice::moderation::DEAFENED
            != 0
    })
}

/// What a call's media join watches for: the instance cut this device meanwhile (a moderator's move or disconnect, a
/// takeover, an AFK cut). LiveKit's join does not know why it lost the room, and would try again with the same token,
/// which undoes the cut. Made before the join ([`Voice::watch_cuts`]).
#[derive(Clone)]
pub struct CutWatch {
    inner: Arc<Inner>,
    /// Where the media joins.
    channel: ChannelId,
    /// `None`: a DM's call, which nobody is cut from.
    community: Option<CommunityId>,
    /// The community's AFK snapshot as the join began: its pending cut, if any, is an older one.
    held: Option<AfkSnapshot>,
}

impl CutWatch {
    /// Resolves once a cut newer than the join is announced.
    pub async fn cut(&self) {
        match self.community {
            Some(c) => {
                announced_cut(self.inner.states(), c, self.channel, self.held.clone()).await;
            }
            None => std::future::pending().await,
        }
    }

    /// Whether `s` holds a cut that is newer than the join ([`newer_cut`]).
    fn told(&self, s: &AppState) -> bool {
        self.community
            .and_then(|c| Some((c, s.ring.afk.get(&c)?)))
            .is_some_and(|(c, now)| newer_cut(self.held.as_ref(), c, now, self.channel))
    }

    /// The media joined: the instance forgot the older cut as it let this device in, so the next one is told even if it
    /// is the same again.
    pub fn joined(&self) {
        let (Some(community), Some(held)) = (self.community, &self.held) else {
            return;
        };
        let seq = held.seq;
        self.inner.publish(move |s| {
            if let Some(afk) = s.ring.afk.get_mut(&community).filter(|a| a.seq == seq) {
                afk.pending = false;
                afk.pending_reason = 0;
                afk.moved_to = None;
            }
        });
    }
}

/// Whether `now` announces a cut from the call in `channel` that `held`, read before its media joined, does not
/// ([`afk_notice_after`]). The instance keeps a cut until it lets the device into a room, so an older one stands there
/// through any number of joins that fail. A move to `channel` itself is no cut from it.
fn newer_cut(
    held: Option<&AfkSnapshot>,
    community: CommunityId,
    now: &AfkSnapshot,
    channel: ChannelId,
) -> bool {
    let here = now.pending_reason == 4 && now.moved_to == Some(channel);
    !here && afk_notice_after(held, community, now).is_some()
}

/// Resolves once `states` hold a snapshot of `community` with a [`newer_cut`] than `held`.
async fn announced_cut(
    mut states: watch::Receiver<Arc<AppState>>,
    community: CommunityId,
    channel: ChannelId,
    mut held: Option<AfkSnapshot>,
) {
    loop {
        let now = states.borrow_and_update().ring.afk.get(&community).cloned();
        if let Some(now) = now
            && held.as_ref().is_none_or(|h| h.seq != now.seq)
        {
            // With none held, the first one cannot say whether its cut is older than the join.
            if held.is_some() && newer_cut(held.as_ref(), community, &now, channel) {
                return;
            }
            held = Some(now);
        }
        if states.changed().await.is_err() {
            // The client stopped: its end is somebody else's.
            return std::future::pending().await;
        }
    }
}

fn move_to_follow(
    s: &AppState,
    community: CommunityId,
    seen: Option<u64>,
) -> Option<(ChannelId, u64)> {
    let read = s.ring.afk.get(&community)?;
    let to = read.moved_to.filter(|_| read.pending_reason == 4)?;
    // The AFK channel never hosts a call (the instance answers 403): a move there joins nothing, the user shows as away (the instance marks them, op 55).
    if read.channel == Some(to) {
        return None;
    }
    let channel = s.channel(to)?;
    if channel.community_id != community
        || channel.kind != 1
        || seen.is_some_and(|seen| seen >= read.seq)
        || s.voice.in_call()
    {
        return None;
    }
    Some((to, read.seq))
}

fn code_of(e: &crate::seams::HttpError) -> String {
    match e {
        crate::seams::HttpError::Status {
            code: Some(code), ..
        } => code.clone(),
        other => other.to_string(),
    }
}

/// What a call does when the gate refuses its group's newest epoch mid-call (controller.ts `rekey`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedEpoch {
    /// The media keys are dropped and the call stays, its error shown, until an epoch passes again (ruling R24): a
    /// changed identity (`E_UMK_CHANGED`) and any refusal that is not a trust block.
    Pause,
    /// A trust block other than a changed identity (unlisted, revoked, credential, tier, binding): the block is recorded
    /// for the stage's notice (`BlockWhen::Left`) and this device leaves.
    Leave,
}

/// controller.ts `rekey`'s choice for a refused epoch's `code`.
pub fn refused_epoch(code: &str) -> RefusedEpoch {
    if code != "E_UMK_CHANGED" && crate::calls::join::is_trust_block(code) {
        RefusedEpoch::Leave
    } else {
        RefusedEpoch::Pause
    }
}

/// Whether a refused epoch's `code` is one of the core's leaf verdicts (errors.ts `LEAF_VERDICTS`): judged against a
/// cached signed list, so the follower reads the group's leaves again before it acts on it.
pub fn is_leaf_verdict(code: &str) -> bool {
    crate::sync::trust::LEAF_VERDICTS.contains(&code)
}

/// Whether an epoch the gate passed goes to the media: a newer one, or (ruling R24) the same one again after a refusal
/// suspended it (the person re-trusted with no commit between), which resumes the call.
pub fn hands_on(epoch: u64, last: u64, suspended: bool) -> bool {
    epoch > last || (suspended && epoch == last)
}

/// The call of `group` held (controller.ts `rekey`'s `phase: 'paused'`): the refusal's `code` stands as its error with the
/// changed contact it names, and nobody is heard speaking (session.ts: the detector is off while paused). A newer call's
/// state is left alone.
fn hold_call(s: &mut AppState, group: [u8; 16], code: String, changed: Option<UserId>) {
    if s.voice.call.group_id == Some(group) {
        s.voice.call.error = Some(code);
        s.voice.call.changed_user = changed;
        s.voice.speaking.clear();
    }
}

fn epoch_fields(m: &MediaEpoch) -> (u64, String, Vec<(UserId, DeviceId, u16)>) {
    (
        m.epoch,
        m.code.clone(),
        m.roster
            .iter()
            .map(|(leaf, device, user)| (UserId(*user), DeviceId(*device), *leaf))
            .collect(),
    )
}

/// Whether a leave of `channel`'s call leaves it with no person in it, so the leave ends the call (`DELETE ?if_alone=1`):
/// every other participant is a managed Bot. A Bot never commits another member's Remove (the gateway does not elect
/// it), so a call left to it would keep the dropped person's leaf pending removal and refuse their rejoin
/// `E_REMOVE_PENDING` (a production instance, 2026-11-25). The instance's `CloseIfAlone` checks the same over the group's leaves, so
/// a wrong answer here only costs a refused end. A Bot is known only by its member row's `kind` in the channel's
/// community, which the instance asserts from the account (`GET /v1/communities/{id}/members`): a participant with no
/// such row, and every participant of a DM call (no community), counts as a person.
fn leave_is_alone(s: &AppState, channel: ChannelId, own: Option<DeviceId>) -> bool {
    let Some(own) = own else {
        return false;
    };
    let community = s.channels.iter().find(|c| c.id == channel);
    let bot = |user| community.is_some_and(|c| is_bot_of(s, c.community_id, user));
    s.voice
        .participants(channel)
        .iter()
        .all(|p| p.device_id == own || bot(p.user_id))
}

/// The state a call whose own leaf is gone ends in (controller.ts `lost`: `phase: 'removed'`): idle, with the removal
/// said in `call.error` (`E_REMOVED`, the code a takeover's lost room says too) in the same snapshot, so the stage never
/// shows a silent idle; the own entry leaves the room, and the speaking set and the share go.
fn ended_removed(s: &mut AppState, channel: ChannelId, own: Option<DeviceId>) {
    if let Some(d) = own {
        s.voice.drop_device(channel, d);
    }
    s.voice.end_call(OwnCall {
        next: Some(channel),
        error: Some("E_REMOVED".into()),
        ..OwnCall::default()
    });
}

/// A join starts: the call is joining, and an earlier attempt's "the call's media did not start" is no longer the news
/// (live bug 2026-12-04: the banner stayed over a call that had joined). Device notices stay until dismissed.
fn begin_join(s: &mut AppState, channel: ChannelId, community: Option<CommunityId>) {
    forget_media_failure(s);
    s.voice.end_call(OwnCall {
        phase: CallPhase::Joining,
        channel: Some(channel),
        community,
        ..OwnCall::default()
    });
    let listed = s.voice.participants(channel).iter().map(|p| p.user_id);
    let listed: Vec<UserId> = listed.collect();
    s.voice.chat.joined_late = others_in(s, community, listed);
}

/// Whether somebody else is among the `users` of a call in `community`: they may have written before this device came
/// ([`crate::features::call_chat::CallChat::joined_late`]). A Bot writes no lines, and what this person wrote on another
/// device of theirs is no news to them.
fn others_in(s: &AppState, community: Option<CommunityId>, users: Vec<UserId>) -> bool {
    users
        .iter()
        .any(|u| Some(*u) != s.account.user_id && !community.is_some_and(|c| is_bot_of(s, c, *u)))
}

/// Whether `user` is a Bot by its member row in `community`.
fn is_bot_of(s: &AppState, community: CommunityId, user: UserId) -> bool {
    let members = s.members.get(&community);
    members.is_some_and(|ms| ms.iter().any(|m| m.user_id == user && m.kind == 1))
}

/// Drops a media-failure notice (and only that one).
fn forget_media_failure(s: &mut AppState) {
    if s.voice.notice == Some(VoiceNotice::MediaFailed) {
        s.voice.notice = None;
    }
}

#[cfg(test)]
mod tests {
    /// Live bug 2026-12-04: an earlier join's media failure stayed on the stage over a later, working call.
    #[test]
    fn a_successful_join_clears_an_earlier_media_failure() {
        let mut s = AppState::default();
        s.voice.notice = Some(VoiceNotice::MediaFailed);
        begin_join(&mut s, ChannelId([1; 16]), None);
        assert_eq!(s.voice.notice, None, "a new join starts clean");
        s.voice.notice = Some(VoiceNotice::MediaFailed);
        forget_media_failure(&mut s);
        assert_eq!(s.voice.notice, None, "the call coming up clears it too");
        s.voice.notice = Some(VoiceNotice::MicDenied);
        begin_join(&mut s, ChannelId([1; 16]), None);
        forget_media_failure(&mut s);
        assert_eq!(
            s.voice.notice,
            Some(VoiceNotice::MicDenied),
            "a device notice stays"
        );
    }

    #[test]
    fn the_mute_toggle_is_the_old_flip_and_a_moderator_mute_refuses_it() {
        assert!(mute_after_toggle(false, false, false).unwrap());
        assert!(!mute_after_toggle(true, false, false).unwrap());
        // A deafened device counts as muted: the toggle unmutes it (and so undeafens it).
        assert!(!mute_after_toggle(false, true, false).unwrap());
        assert!(!mute_after_toggle(true, true, false).unwrap());
        for (m, d) in [(false, false), (true, false), (false, true)] {
            match mute_after_toggle(m, d, true) {
                Err(ClientError::Sync(c)) => assert_eq!(c, "E_MODERATOR_MUTED"),
                other => panic!("{other:?}"),
            }
        }
    }

    use super::*;
    use crate::gateway::frames::Value as V;

    fn frame(user: u8, device: u8, call: [u8; 16], flags: u64) -> Frame {
        Frame {
            op: Op::VOICE_STATE,
            n: 0,
            group_id: None,
            payload: vec![
                V::Bytes(vec![user; 16]),
                V::Bytes(vec![device; 16]),
                V::Bytes(call.to_vec()),
                V::Uint(flags),
            ],
        }
    }

    /// w2-fix2 re-review (controller.ts `lost`: `phase: 'removed'`): a call whose own leaf is gone ends idle with the
    /// removal said (`E_REMOVED`) in the same snapshot, never as a silent idle; the own entry, the speaking set and the
    /// share go with it.
    #[test]
    fn a_removed_call_ends_saying_so() {
        let ch = ChannelId([7; 16]);
        let own = DeviceId([2; 16]);
        let mut s = AppState::default();
        s.voice.call = OwnCall {
            phase: CallPhase::In,
            channel: Some(ch),
            call_id: Some([9; 16]),
            ..OwnCall::default()
        };
        s.voice.share.camera = true;
        s.voice
            .sfu_remotes
            .push(crate::state::voice::SfuRemote::Device(DeviceId([3; 16])));
        s.voice.verified_peers.insert(DeviceId([3; 16]));
        s.voice.screen_streams.insert(DeviceId([3; 16]));
        ended_removed(&mut s, ch, Some(own));
        assert!(
            s.voice.sfu_remotes.is_empty()
                && s.voice.verified_peers.is_empty()
                && s.voice.screen_streams.is_empty(),
            "the call's media peers go with it"
        );
        assert_eq!(s.voice.call.phase, CallPhase::Idle);
        assert_eq!(s.voice.call.error.as_deref(), Some("E_REMOVED"));
        assert_eq!(s.voice.call.call_id, None);
        assert!(!s.voice.share.camera);
        assert!(s.voice.participants(ch).iter().all(|p| p.device_id != own));
    }

    /// Somebody else was in when the join began: there may be lines this device cannot read. Another device of this person
    /// is nobody else, a Bot writes none, and an earlier call's answer does not stay.
    #[test]
    fn joined_late_is_true_only_for_a_running_call() {
        let ch = ChannelId([7; 16]);
        let home = CommunityId([5; 16]);
        let (me, mira, bot) = (UserId([1; 16]), UserId([2; 16]), UserId([3; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.account.device_id = Some(DeviceId([1; 16]));
        let row = |user: UserId, kind| crate::state::Member {
            user_id: user,
            username: String::new(),
            display: String::new(),
            kind,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members
            .insert(home, vec![row(me, 0), row(mira, 0), row(bot, 1)]);
        let person = |user: UserId, device| crate::state::voice::VoiceParticipant {
            user_id: user,
            device_id: DeviceId([device; 16]),
            flags: 1,
            own: device == 1,
        };
        let late = |s: &mut AppState, ch, people| {
            s.voice.place(ch, Some([9; 16]), people);
            begin_join(s, ch, Some(home));
            s.voice.chat.joined_late
        };
        assert!(!late(&mut s, ch, vec![]), "nobody was in");
        let own = vec![person(me, 1), person(me, 4)];
        assert!(!late(&mut s, ch, own), "two devices of one person");
        assert!(!late(&mut s, ch, vec![person(bot, 5)]), "a Bot alone");
        assert!(late(&mut s, ch, vec![person(bot, 5), person(mira, 3)]));
        assert!(!late(&mut s, ChannelId([8; 16]), vec![]), "another channel");
        // The list was not read yet: the call's roster says it.
        assert!(others_in(&s, Some(home), vec![me, mira]));
        assert!(!others_in(&s, Some(home), vec![me, bot]));
        assert!(others_in(&s, None, vec![me, mira]));
    }

    fn state_with_channel(ch: [u8; 16]) -> AppState {
        let mut s = AppState::default();
        s.channels.push(crate::state::Channel {
            id: ChannelId(ch),
            community_id: CommunityId([1; 16]),
            kind: 1,
            mode: 0,
            name: "Lounge".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: crate::state::ChannelGroupState::Unsupported,
            private: false,
        });
        s
    }

    #[test]
    fn a_moderator_move_is_followed_once_and_only_in_the_destinations_community() {
        use crate::state::ring::AfkSnapshot;
        let (c1, c2) = (CommunityId([1; 16]), CommunityId([2; 16]));
        let to = ChannelId([4; 16]);
        let mut s = state_with_channel(to.0);
        // The device sees the one pending entry in every community's snapshot.
        for c in [c1, c2] {
            s.ring.afk.insert(
                c,
                AfkSnapshot {
                    pending: true,
                    pending_reason: 4,
                    moved_to: Some(to),
                    seq: 3,
                    ..AfkSnapshot::default()
                },
            );
        }
        assert_eq!(
            move_to_follow(&s, c2, None),
            None,
            "another community's read"
        );
        assert_eq!(move_to_follow(&s, c1, None), Some((to, 3)));
        assert_eq!(move_to_follow(&s, c1, Some(3)), None, "once per read");
        s.ring.afk.get_mut(&c1).unwrap().seq = 4;
        assert_eq!(
            move_to_follow(&s, c1, Some(3)),
            Some((to, 4)),
            "a newer read"
        );
        // A move into the community's AFK channel joins nothing.
        s.ring.afk.get_mut(&c1).unwrap().channel = Some(to);
        assert_eq!(
            move_to_follow(&s, c1, Some(3)),
            None,
            "the AFK channel hosts no call"
        );
        s.ring.afk.get_mut(&c1).unwrap().channel = None;
        s.ring.afk.get_mut(&c1).unwrap().pending_reason = 5;
        assert_eq!(
            move_to_follow(&s, c1, Some(3)),
            None,
            "a disconnect joins nothing"
        );
    }

    /// A call that ended may go on somewhere: where a moderator moved this device, or in a new room after the old one
    /// gave up. A press on Leave while that is being read is the last word, and nothing is joined. A given-up room is
    /// never joined again while the AFK snapshot cannot be read anew, as here: the one held may be older than a cut
    /// (`tests/voice.rs` has the new room after a read that answered).
    #[tokio::test]
    async fn a_leave_while_an_ended_call_moves_on_joins_nothing() {
        use crate::state::ring::AfkSnapshot;
        let (user, device) = (UserId([2; 16]), DeviceId([7; 16]));
        let (here, to, community) = (ChannelId([1; 16]), ChannelId([4; 16]), CommunityId([1; 16]));
        for (moved, leaves) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut state = state_with_channel(to.0);
            let mut channel = state.channels[0].clone();
            channel.id = here;
            state.channels.push(channel);
            state.account.user_id = Some(user);
            state.account.device_id = Some(device);
            state.voice.call = OwnCall {
                phase: CallPhase::In,
                channel: Some(here),
                community: Some(community),
                ..OwnCall::default()
            };
            if moved {
                let read = AfkSnapshot {
                    pending: true,
                    pending_reason: 4,
                    moved_to: Some(to),
                    seq: 1,
                    ..AfkSnapshot::default()
                };
                state.ring.afk.insert(community, read);
            } else {
                let deafened = crate::state::voice::moderation::DEAFENED;
                let of_community = state.voice.moderation.entry(community).or_default();
                of_community.insert(user, deafened);
            }
            let (inner, mut published, _dir) = busy_client(state.clone());
            // The reads fail at once: the state holds what they would have brought.
            inner.socket_requests().close();
            let voice = Voice {
                calls: Calls::offline(inner.clone()),
                states: watch::channel(Arc::default()).1,
                inner: inner.clone(),
            };
            let live = Live {
                channel: here,
                call_id: [2; 16],
                group_id: [3; 16],
            };
            let rt = runtime(&inner);
            {
                let mut r = lock(&rt);
                r.generation = 1;
                r.live = Some(live.clone());
            }
            let ended = tokio::spawn({
                let voice = voice.clone();
                async move {
                    if moved {
                        voice.removed(1, live).await;
                    } else {
                        let _ = voice.lost([2; 16], "E_DISCONNECTED").await;
                    }
                }
            });
            // The end of the call is known here; what comes after it waits for the publisher.
            while lock(&rt).live.is_some() {
                tokio::task::yield_now().await;
            }
            if leaves {
                let _ = voice.leave().await;
            }
            let mut joined = false;
            loop {
                let over = ended.is_finished();
                published.apply_each(&mut state, |s| {
                    joined |= s.voice.call.phase == CallPhase::Joining;
                });
                if over {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert_eq!(
                joined,
                moved && !leaves,
                "moved {moved}, a leave pressed {leaves}"
            );
        }
    }

    /// A call whose media did not start is said to have failed, and never starts by itself again, not even for a deafened
    /// member, whose given-up call does. A person who is in another call by then is told nothing.
    #[tokio::test]
    async fn a_start_that_failed_is_said_and_not_repeated() {
        let (user, device) = (UserId([2; 16]), DeviceId([7; 16]));
        let (here, community) = (ChannelId([1; 16]), CommunityId([1; 16]));
        for live_call in [[2; 16], [9; 16]] {
            let mut state = state_with_channel(here.0);
            state.account.user_id = Some(user);
            state.account.device_id = Some(device);
            state.voice.call = OwnCall {
                phase: CallPhase::In,
                channel: Some(here),
                community: Some(community),
                ..OwnCall::default()
            };
            let of_community = state.voice.moderation.entry(community).or_default();
            of_community.insert(user, crate::state::voice::moderation::DEAFENED);
            let (inner, mut published, _dir) = busy_client(state.clone());
            inner.socket_requests().close();
            let voice = Voice {
                calls: Calls::offline(inner.clone()),
                states: watch::channel(Arc::default()).1,
                inner: inner.clone(),
            };
            lock(&runtime(&inner)).live = Some(Live {
                channel: here,
                call_id: live_call,
                group_id: [3; 16],
            });
            let cuts = voice.watch_cuts(here);
            let mut failed = voice.start_failed([2; 16], "E_ROOM", &cuts);
            let mut joined = false;
            loop {
                let over = failed.try_recv().is_ok();
                published.apply_each(&mut state, |s| {
                    joined |= s.voice.call.phase == CallPhase::Joining;
                });
                if over {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert!(!joined);
            let this_one = live_call == [2; 16];
            let phase = if this_one {
                CallPhase::Idle
            } else {
                CallPhase::In
            };
            assert_eq!(state.voice.call.phase, phase);
            let said = this_one.then_some(VoiceNotice::MediaFailed);
            assert_eq!(state.voice.notice, said);
        }
    }

    /// What ends a media join: a cut announced after it began, and neither the older one it answers, read again
    /// meanwhile, nor the first list this client reads.
    #[tokio::test]
    async fn a_join_ends_at_a_newer_cut_only() {
        let c = CommunityId([1; 16]);
        let afk = |seq: u64, reason: u8| AfkSnapshot {
            pending: reason != 0,
            pending_reason: reason,
            seq,
            ..AfkSnapshot::default()
        };
        // The snapshot held as the join began, the reads that land, and whether the last of them is a cut.
        for (held, reads, cut) in [
            (Some(afk(1, 0)), vec![afk(2, 5)], true),
            (Some(afk(1, 0)), vec![afk(2, 0)], false),
            (Some(afk(1, 5)), vec![], false),
            (Some(afk(1, 5)), vec![afk(2, 5)], false),
            (Some(afk(1, 5)), vec![afk(2, 0), afk(3, 5)], true),
            (Some(afk(1, 5)), vec![afk(2, 4)], true),
            (None, vec![afk(1, 5)], false),
            (None, vec![afk(1, 0), afk(2, 4)], true),
        ] {
            let mut state = AppState::default();
            state.ring.afk.extend(held.clone().map(|h| (c, h)));
            let (tx, states) = watch::channel(Arc::new(state));
            let here = ChannelId([9; 16]);
            let mut join = std::pin::pin!(announced_cut(states, c, here, held.clone()));
            let mut ended = futures_util::poll!(&mut join).is_ready();
            for read in &reads {
                assert!(!ended, "{held:?} {reads:?}: too early");
                let read = read.clone();
                tx.send_modify(|s| {
                    Arc::make_mut(s).ring.afk.insert(c, read);
                });
                ended = futures_util::poll!(&mut join).is_ready();
            }
            assert_eq!(ended, cut, "{held:?} {reads:?}");
        }
    }

    /// A start that failed before the instance let the device in leaves an older cut standing there. That one is neither
    /// followed again (a loop, when the destination's own start fails) nor a reason to say nothing.
    #[tokio::test]
    async fn a_start_that_failed_answers_a_newer_cut_only() {
        let community = CommunityId([1; 16]);
        let (here, there) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let afk = |seq: u64, reason: u8, to: Option<ChannelId>| AfkSnapshot {
            pending: reason != 0,
            pending_reason: reason,
            moved_to: to,
            seq,
            ..AfkSnapshot::default()
        };
        // What was held as the start of `here` began, what is read after it failed, whether that move is followed, and
        // whether the failure is said.
        for (held, now, follows, said) in [
            (afk(1, 4, Some(here)), afk(2, 4, Some(here)), false, true),
            (afk(1, 4, Some(there)), afk(2, 4, Some(there)), false, true),
            (afk(1, 5, None), afk(2, 5, None), false, true),
            (afk(1, 0, None), afk(2, 4, Some(here)), false, true),
            (afk(1, 0, None), afk(2, 4, Some(there)), true, false),
            (afk(1, 4, Some(here)), afk(2, 4, Some(there)), true, false),
            (afk(1, 0, None), afk(2, 5, None), false, false),
            (afk(1, 0, None), afk(2, 0, None), false, true),
        ] {
            let mut state = state_with_channel(here.0);
            let mut second = state.channels[0].clone();
            second.id = there;
            state.channels.push(second);
            state.voice.call = OwnCall {
                phase: CallPhase::In,
                channel: Some(here),
                community: Some(community),
                ..OwnCall::default()
            };
            state.ring.afk.insert(community, now.clone());
            let (inner, mut published, _dir) = busy_client(state.clone());
            // The reads fail at once: the state holds what they would have brought.
            inner.socket_requests().close();
            let voice = Voice {
                calls: Calls::offline(inner.clone()),
                states: watch::channel(Arc::default()).1,
                inner: inner.clone(),
            };
            lock(&runtime(&inner)).live = Some(Live {
                channel: here,
                call_id: [2; 16],
                group_id: [3; 16],
            });
            let cuts = CutWatch {
                inner,
                channel: here,
                community: Some(community),
                held: Some(held.clone()),
            };
            let mut failed = voice.start_failed([2; 16], "E_ROOM", &cuts);
            let mut joined = Vec::new();
            loop {
                let over = failed.try_recv().is_ok();
                published.apply_each(&mut state, |s| {
                    if s.voice.call.phase == CallPhase::Joining {
                        joined.extend(s.voice.call.channel);
                    }
                });
                if over {
                    break;
                }
                tokio::task::yield_now().await;
            }
            joined.dedup();
            let want: Vec<ChannelId> = follows.then_some(there).into_iter().collect();
            assert_eq!(joined, want, "{held:?} {now:?}");
            let notice = said.then_some(VoiceNotice::MediaFailed);
            assert_eq!(state.voice.notice, notice, "{held:?} {now:?}");
        }
    }

    /// Final review M1 (ruling R30): a deafened member's call the room gave up on is started again only when nothing
    /// cut it on purpose. A pending AFK entry of this device (a moderator's disconnect or move, a takeover, an AFK cut)
    /// says why it left: joining again would undo the cut.
    #[test]
    fn a_given_up_call_restarts_only_for_a_deafened_member_nothing_cut() {
        use crate::state::ring::AfkSnapshot;
        let community = CommunityId([1; 16]);
        let own = UserId([9; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(own);
        assert!(!rejoin_after_give_up(&s, community, true), "not deafened");
        s.voice.moderation.entry(community).or_default().insert(
            own,
            crate::state::voice::moderation::DEAFENED | crate::state::voice::moderation::MUTED,
        );
        assert!(
            rejoin_after_give_up(&s, community, true),
            "deafened, no snapshot held"
        );
        s.ring.afk.insert(community, AfkSnapshot::default());
        assert!(
            rejoin_after_give_up(&s, community, true),
            "deafened, nothing pending"
        );
        // The snapshot could not be read anew: the one held may be older than a moderator's cut, and a fresh token would
        // undo the cut. The call stays ended.
        assert!(
            !rejoin_after_give_up(&s, community, false),
            "deafened, the snapshot unread"
        );
        for reason in [1, 2, 3, 4, 5] {
            s.ring.afk.insert(
                community,
                AfkSnapshot {
                    pending: true,
                    pending_reason: reason,
                    ..AfkSnapshot::default()
                },
            );
            assert!(
                !rejoin_after_give_up(&s, community, true),
                "pending reason {reason} cut the call on purpose"
            );
        }
    }

    #[test]
    fn a_frame_for_a_known_channel_lands_there_and_marks_the_own_device() {
        let mut s = state_with_channel([4; 16]);
        apply_frame(&mut s, &frame(1, 1, [4; 16], 1), Some([1; 16]));
        apply_frame(&mut s, &frame(2, 2, [4; 16], 3), Some([1; 16]));
        let rows = s.voice.participants(ChannelId([4; 16]));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].own && !rows[1].own);
        assert!(rows[1].muted());
    }

    /// The own device (user 1) and one more participant (user 2, of `kind`) in community [1; 16]'s channel [4; 16].
    fn call_beside(kind: u8) -> AppState {
        let mut s = state_with_channel([4; 16]);
        apply_frame(&mut s, &frame(1, 1, [4; 16], 1), Some([1; 16]));
        apply_frame(&mut s, &frame(2, 2, [4; 16], 1), Some([1; 16]));
        s.members.insert(
            CommunityId([1; 16]),
            vec![crate::state::Member {
                user_id: UserId([2; 16]),
                username: "other".into(),
                display: String::new(),
                kind,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        s
    }

    /// A production instance, 2026-11-25: a leave with only the managed Bot left is alone (`DELETE ?if_alone=1`, which the instance's
    /// `CloseIfAlone` also answers ignoring bot leaves), so the call and its group end instead of leaving a Remove that
    /// only the Bot could commit.
    #[test]
    fn a_leave_with_only_the_bot_left_ends_the_call() {
        let s = call_beside(1);
        assert!(leave_is_alone(
            &s,
            ChannelId([4; 16]),
            Some(DeviceId([1; 16]))
        ));
    }

    #[test]
    fn a_leave_with_another_person_left_keeps_the_call() {
        let s = call_beside(0);
        assert!(!leave_is_alone(
            &s,
            ChannelId([4; 16]),
            Some(DeviceId([1; 16]))
        ));
        // A participant whose account kind this device has not read is company: only a known Bot is left out.
        let mut unknown = call_beside(1);
        unknown.members.clear();
        assert!(!leave_is_alone(
            &unknown,
            ChannelId([4; 16]),
            Some(DeviceId([1; 16]))
        ));
        // No own device known: never alone.
        assert!(!leave_is_alone(&call_beside(1), ChannelId([4; 16]), None));
    }

    /// A DM call has no community, so no member list says who is a Bot: everyone else stays company.
    #[test]
    fn a_dm_call_leave_counts_everyone_as_company() {
        let mut s = call_beside(1);
        s.channels.clear();
        assert!(!leave_is_alone(
            &s,
            ChannelId([4; 16]),
            Some(DeviceId([1; 16]))
        ));
    }

    #[test]
    fn a_frame_for_an_unknown_call_is_dropped() {
        let mut s = state_with_channel([4; 16]);
        apply_frame(&mut s, &frame(1, 1, [9; 16], 1), None);
        assert!(s.voice.calls.is_empty());
    }

    #[test]
    fn community_calls_decode_and_refuse_bad_flags() {
        let ok = V::Array(vec![V::Array(vec![
            V::Bytes(vec![4; 16]),
            V::Bytes(vec![4; 16]),
            V::Array(vec![V::Array(vec![
                V::Bytes(vec![1; 16]),
                V::Bytes(vec![2; 16]),
                V::Uint(17),
            ])]),
        ])]);
        let got = decode_community_calls(&ok.encode()).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].2[0].flags, 17);
        let bad = V::Array(vec![V::Array(vec![
            V::Bytes(vec![4; 16]),
            V::Bytes(vec![4; 16]),
            V::Array(vec![V::Array(vec![
                V::Bytes(vec![1; 16]),
                V::Bytes(vec![2; 16]),
                V::Uint(32),
            ])]),
        ])]);
        assert!(decode_community_calls(&bad.encode()).is_err());
    }

    /// Review I3 (controller.ts `rekey`): a changed identity pauses the call and the device stays; every other trust block
    /// (core-port.ts `TRUST_BLOCKS`, E_BINDING included) leaves it; any other refusal keeps R24's suspend and resume.
    #[test]
    fn a_refused_epoch_pauses_on_a_changed_identity_and_leaves_on_any_other_trust_block() {
        assert_eq!(refused_epoch("E_UMK_CHANGED"), RefusedEpoch::Pause);
        for code in [
            "E_CREDENTIAL",
            "E_DEVICE_UNLISTED",
            "E_DEVICE_REVOKED",
            "E_TIER_MISMATCH",
            "E_BINDING",
        ] {
            assert_eq!(refused_epoch(code), RefusedEpoch::Leave, "{code}");
        }
        for code in ["E_NETWORK", "E_EPOCH_STALE", "E_CORE_DECODE", ""] {
            assert_eq!(refused_epoch(code), RefusedEpoch::Pause, "{code}");
        }
    }

    /// A leaf verdict (judged against a cached list) reads the group's leaves again before the follower acts on it; a
    /// changed identity, a binding refusal, a pending leaf or any other code is acted on as it stands.
    #[test]
    fn only_a_leaf_verdict_refreshes_the_leaves_before_judging_again() {
        for code in [
            "E_DEVICE_UNLISTED",
            "E_DEVICE_REVOKED",
            "E_CREDENTIAL",
            "E_TIER_MISMATCH",
        ] {
            assert!(is_leaf_verdict(code), "{code}");
        }
        for code in [
            "E_UMK_CHANGED",
            "E_BINDING",
            "E_DEVICE_LIST_STALE",
            "E_NETWORK",
            "",
        ] {
            assert!(!is_leaf_verdict(code), "{code}");
        }
    }

    fn leaf(group: u8, user: u8, reason: &str) -> crate::sync::trust::PendingLeaf {
        crate::sync::trust::PendingLeaf {
            group_id: [group; 16],
            leaf_index: u32::from(user),
            user_id: [user; 16],
            cached_version: 1,
            reason: reason.to_owned(),
        }
    }

    /// controller.ts `changedUser`: a contact who changed identity and joins a running call is in the refused epoch, not
    /// in the last keyed roster; the core's changed pending leaf of the call group names them first (never the own user,
    /// never a leaf of another group or one pending for another reason).
    #[test]
    fn a_joiner_not_in_the_last_keyed_roster_is_named() {
        use crate::features::ring::pause_names;
        let (call, other) = ([7; 16], [8; 16]);
        let own = Some(UserId([1; 16]));
        let roster = [UserId([1; 16]), UserId([2; 16])];
        let leaves = [
            leaf(7, 1, "changed"),
            leaf(8, 3, "changed"),
            leaf(7, 4, "unknown"),
            leaf(7, 5, "changed"),
        ];
        assert_eq!(
            pause_names(&leaves, &[call], &[UserId([5; 16])], own, &roster),
            Some(UserId([5; 16])),
            "the joiner, through its pending leaf"
        );
        assert_eq!(
            pause_names(&leaves, &[call, other], &[], own, &roster),
            Some(UserId([3; 16])),
            "the first by id over the call group and the DM's text group"
        );
        assert_eq!(
            pause_names(&[], &[call], &[UserId([5; 16])], own, &roster),
            None
        );
    }

    /// controller.ts `changedUser`'s candidates for a DM call are the DM's members (`live.members`), so a DM peer the
    /// trust state holds as changed is named even when no pending leaf and no keyed roster lists them.
    #[test]
    fn a_dm_call_names_the_dm_peer() {
        use crate::features::ring::pause_names;
        let (me, peer) = (UserId([1; 16]), UserId([2; 16]));
        assert_eq!(
            pause_names(&[], &[[7; 16]], &[peer], Some(me), &[me, peer]),
            Some(peer)
        );
        assert_eq!(
            pause_names(&[], &[[7; 16]], &[me], Some(me), &[me, peer]),
            None
        );
    }

    /// Every refusal publishes the contact read at that refusal (the web reads `changedUser` at every rekey): a pause
    /// that named nobody names the contact on the next refusal once the core knows them, and a passed epoch's call is
    /// left alone by an older group's hold.
    #[test]
    fn a_none_is_retried_on_the_next_refusal() {
        let mut s = AppState::default();
        s.voice.call.phase = CallPhase::In;
        s.voice.call.group_id = Some([7; 16]);
        s.voice.speaking.insert(DeviceId([3; 16]));
        hold_call(&mut s, [7; 16], "E_UMK_CHANGED".into(), None);
        assert!(s.voice.call.paused() && s.voice.speaking.is_empty());
        assert_eq!(s.voice.call.changed_user, None);
        hold_call(
            &mut s,
            [7; 16],
            "E_UMK_CHANGED".into(),
            Some(UserId([5; 16])),
        );
        assert_eq!(s.voice.call.changed_user, Some(UserId([5; 16])));
        hold_call(&mut s, [9; 16], "E_UMK_CHANGED".into(), None);
        assert_eq!(
            s.voice.call.changed_user,
            Some(UserId([5; 16])),
            "another group's hold"
        );
    }

    /// controller.ts `rekey`: a leaf verdict holds the call (phase `paused`, its code, no changed contact) while the
    /// leaves are read again, so the stage says `voice.held`.
    #[test]
    fn a_leaf_verdict_s_reread_holds_the_call() {
        let mut s = AppState::default();
        s.voice.call.phase = CallPhase::In;
        s.voice.call.group_id = Some([7; 16]);
        s.voice.call.changed_user = Some(UserId([5; 16]));
        hold_call(&mut s, [7; 16], "E_DEVICE_UNLISTED".into(), None);
        assert!(s.voice.call.paused());
        assert_eq!(
            (s.voice.call.error.as_deref(), s.voice.call.changed_user),
            (Some("E_DEVICE_UNLISTED"), None)
        );
    }

    /// Ruling R24: a refusal, then the same epoch passing again, resumes; an older one never does.
    #[test]
    fn the_same_epoch_after_a_refusal_resumes_the_call() {
        assert!(hands_on(5, 4, false), "a newer epoch");
        assert!(
            !hands_on(4, 4, false),
            "the same epoch while running changes nothing"
        );
        assert!(
            hands_on(4, 4, true),
            "the same epoch after a refusal resumes"
        );
        assert!(!hands_on(3, 4, true), "an older one never");
    }

    /// An offline client whose snapshot is `initial`, and what it published. Its publisher is busy until the test
    /// applies that ([`crate::client::tests::Published::apply`]). Call it inside a tokio runtime.
    fn busy_client(
        initial: AppState,
    ) -> (
        Arc<Inner>,
        crate::client::tests::Published,
        tempfile::TempDir,
    ) {
        let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        crate::client::tests::offline_inner(store, initial)
    }

    /// The three switches of `s`, as an ask has them.
    fn switches(s: &AppState) -> MicAsk {
        MicAsk {
            muted: s.voice.self_mute,
            deafened: s.voice.self_deaf,
            ptt_held: s.voice.ptt_held,
        }
    }

    /// A share the instance answered late is placed only in the join it was asked in: not after a leave, not in another call,
    /// and not after a rejoin of the same call. A leave behind it in the queue still takes it away.
    #[tokio::test]
    async fn a_share_answered_after_the_leave_changes_nothing() {
        let (inner, mut published, _dir) = busy_client(AppState::default());
        let live = |call: u8| Live {
            channel: ChannelId([1; 16]),
            call_id: [call; 16],
            group_id: [3; 16],
        };
        let share = LocalShare {
            screen: true,
            ..LocalShare::default()
        };
        let own = DeviceId([7; 16]);
        let mut state = AppState::default();
        state.account.device_id = Some(own);
        let rt = runtime(&inner);
        let asked_in = {
            let mut r = lock(&rt);
            r.generation += 1;
            r.live = Some(live(2));
            r.generation
        };
        assert!(
            place_share(&inner, asked_in, share, |_| {}),
            "in its own join"
        );
        published.apply(&mut state);
        assert_eq!(state.voice.share, share);

        for (now, what) in [
            (None, "left"),
            (Some(live(4)), "in another call"),
            (Some(live(2)), "in the same call again"),
        ] {
            let mut state = AppState::default();
            state.account.device_id = Some(own);
            {
                let mut r = lock(&rt);
                r.generation += 1;
                r.live = now;
            }
            assert!(!place_share(&inner, asked_in, share, |_| {}), "{what}");
            published.apply(&mut state);
            assert_eq!(state.voice.share, LocalShare::default(), "{what}");
        }
    }

    /// What this device shares is known before the state shows it: a stop of the screen leaves a camera placed just before
    /// it, and a leave ends both at once.
    #[tokio::test]
    async fn what_is_shared_is_known_before_the_state_shows_it() {
        let (inner, mut published, _dir) = busy_client(AppState::default());
        let rt = runtime(&inner);
        let shared = || lock(&rt).share();
        let mut both = LocalShare {
            camera: true,
            screen: true,
            screen_audio: true,
        };
        let join = lock(&rt).generation;
        assert!(place_share(&inner, join, both, |_| {}));
        assert_eq!(shared(), both);
        stop_share(&inner, true);
        both.screen = false;
        both.screen_audio = false;
        assert_eq!(shared(), both, "the camera stays");
        let mut state = AppState::default();
        published.apply(&mut state);
        assert_eq!(state.voice.share, both);

        lock(&rt).generation += 1;
        assert_eq!(shared(), LocalShare::default(), "left");
    }

    /// Whether `work`, polled once, is not done.
    async fn waits<F: Future>(work: &mut std::pin::Pin<&mut F>) -> bool {
        std::future::poll_fn(|cx| std::task::Poll::Ready(work.as_mut().poll(cx).is_pending())).await
    }

    /// The requests for the sharing slot, in the order they went out; the first waits for its answer until it is let go.
    struct SlowSlot {
        asked: Mutex<Vec<&'static str>>,
        first: Mutex<Option<oneshot::Receiver<()>>>,
    }

    impl SlowSlot {
        fn new() -> (Self, oneshot::Sender<()>) {
            let (release, first) = oneshot::channel();
            let slow = Self {
                asked: Mutex::default(),
                first: Mutex::new(Some(first)),
            };
            (slow, release)
        }

        async fn ask(&self, on: bool) -> Result<(), ClientError> {
            let first = self.first.lock().unwrap().take();
            if let Some(first) = first {
                let _ = first.await;
            }
            // In the order they reach the instance.
            self.asked
                .lock()
                .unwrap()
                .push(if on { "take" } else { "return" });
            Ok(())
        }
    }

    /// Camera off, leave, a rejoin of the same call, camera on: the return of the first join is answered late, and the new
    /// join asks only after it, so the instance does not take the new camera's slot.
    #[tokio::test]
    async fn a_late_return_of_the_join_before_never_takes_the_new_slot() {
        let slot = ShareSlot::default();
        *slot.lock().await = Some(1);
        let (instance, release) = SlowSlot::new();
        let ask = |on: bool| instance.ask(on);
        let none = || std::future::ready(());
        let mut old = std::pin::pin!(return_slot(&slot, 1, none(), ask));
        let mut new = std::pin::pin!(take_slot(&slot, 2, none(), ask, || true));
        assert!(waits(&mut old).await, "it waits");
        assert!(waits(&mut new).await, "so does the new one");
        assert!(instance.asked.lock().unwrap().is_empty());
        let _ = release.send(());
        let ((), new) = tokio::join!(old, new);
        assert!(new.expect("a slot"), "the new camera shows");
        assert_eq!(*instance.asked.lock().unwrap(), ["return", "take"]);
        assert_eq!(*slot.lock().await, Some(2));
        // Another late one of the first join returns nothing: the slot is not its own.
        return_slot(&slot, 1, none(), ask).await;
        assert_eq!(instance.asked.lock().unwrap().len(), 2);
    }

    /// The slot is granted after the join that asked was left: it goes back, and the next join asks for its own.
    #[tokio::test]
    async fn a_slot_granted_after_the_leave_goes_back() {
        let slot = ShareSlot::default();
        let (instance, release) = SlowSlot::new();
        let ask = |on: bool| instance.ask(on);
        let none = || std::future::ready(());
        let mut old = std::pin::pin!(take_slot(&slot, 1, none(), ask, || false));
        assert!(waits(&mut old).await, "it waits");
        let _ = release.send(());
        assert!(!old.await.expect("granted"), "shown nowhere");
        assert_eq!(*instance.asked.lock().unwrap(), ["take", "return"]);
        assert_eq!(*slot.lock().await, None);
        assert!(take_slot(&slot, 2, none(), ask, || true).await.unwrap());
        assert_eq!(*instance.asked.lock().unwrap(), ["take", "return", "take"]);
    }

    /// The publisher may be busy with core reads for a while: the call hears the press all the same, and the state says
    /// the same once the publisher gets to it.
    #[tokio::test]
    async fn a_mute_is_asked_while_the_publisher_is_busy() {
        let (inner, mut published, _dir) = busy_client(AppState::default());
        let mut asks = mic_asks(&inner);
        let mut state = AppState::default();
        assert_eq!(*asks.borrow_and_update(), MicAsk::default());
        type Press = fn(&Arc<Inner>);
        let presses: [(Press, MicAsk); 6] = [
            (
                |i| assert!(ask_muted(i, true)),
                MicAsk {
                    muted: true,
                    ..MicAsk::default()
                },
            ),
            (
                |i| assert!(ask_deafened(i, true)),
                MicAsk {
                    muted: true,
                    deafened: true,
                    ptt_held: false,
                },
            ),
            (
                |i| ask_ptt_held(i, true),
                MicAsk {
                    muted: true,
                    deafened: true,
                    ptt_held: true,
                },
            ),
            (
                |i| ask_ptt_held(i, false),
                MicAsk {
                    muted: true,
                    deafened: true,
                    ptt_held: false,
                },
            ),
            // Undeafening keeps the mute it had; unmuting a deafened device undeafens it too.
            (
                |i| assert!(ask_deafened(i, false)),
                MicAsk {
                    muted: true,
                    ..MicAsk::default()
                },
            ),
            (
                |i| assert!(ask_deafened(i, true) && ask_muted(i, false)),
                MicAsk::default(),
            ),
        ];
        for (press, want) in presses {
            let before = switches(&state);
            press(&inner);
            assert!(asks.has_changed().unwrap(), "the press wakes who listens");
            assert_eq!(*asks.borrow_and_update(), want, "asked at the press");
            assert_eq!(*mic_asks(&inner).borrow(), want, "a later listener too");
            assert_eq!(switches(&state), before, "the state is still behind");
            assert_eq!(
                switches(&inner.snapshot()),
                MicAsk::default(),
                "nothing is published yet"
            );
            published.apply(&mut state);
            assert_eq!(switches(&state), want, "the state follows");
        }
    }

    /// A local unmute (or undeafen) never opens what a moderator closed, so it is not asked either.
    #[tokio::test]
    async fn a_refused_unmute_asks_nothing() {
        use crate::state::voice::moderation::{DEAFENED, MUTED};
        let (community, own) = (CommunityId([1; 16]), UserId([9; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(own);
        s.voice.call.community = Some(community);
        s.voice
            .moderation
            .insert(community, [(own, MUTED | DEAFENED)].into_iter().collect());
        let mut state = s.clone();
        let (inner, mut published, _dir) = busy_client(s);
        assert!(ask_muted(&inner, true) && ask_deafened(&inner, true));
        let mut asks = mic_asks(&inner);
        let asked = MicAsk {
            muted: true,
            deafened: true,
            ptt_held: false,
        };
        assert_eq!(*asks.borrow_and_update(), asked);
        assert!(!ask_muted(&inner, false), "the unmute is refused");
        assert!(!ask_deafened(&inner, false), "and the undeafen");
        assert!(!asks.has_changed().unwrap(), "nothing is asked");
        assert_eq!(*asks.borrow(), asked);
        published.apply(&mut state);
        assert_eq!(switches(&state), asked, "nor published");
    }

    /// A second press made before the first is published turns the first around: unmute, then mute, ends muted.
    #[tokio::test]
    async fn a_mute_toggled_twice_while_the_publisher_is_busy_ends_muted() {
        let mut state = AppState::default();
        state.voice.self_mute = true;
        let (inner, mut published, _dir) = busy_client(state.clone());
        assert!(ask_muted(&inner, true), "the ask starts as the state is");
        let asks = mic_asks(&inner);
        ask_toggle_mute(&inner).unwrap();
        assert!(!asks.borrow().muted, "the first press unmutes");
        ask_toggle_mute(&inner).unwrap();
        assert!(asks.borrow().muted, "the second mutes again");
        published.apply(&mut state);
        assert!(state.voice.self_mute, "and the state ends muted");
    }

    /// The same for the deafen, and across the two: a mute toggle after a deafen that is not published yet unmutes and
    /// undeafens, as it does once it is.
    #[tokio::test]
    async fn a_deafen_toggled_twice_while_the_publisher_is_busy_ends_deafened() {
        let mut state = AppState::default();
        state.voice.self_deaf = true;
        let (inner, mut published, _dir) = busy_client(state.clone());
        assert!(ask_deafened(&inner, true), "the ask starts as the state is");
        let asks = mic_asks(&inner);
        assert!(ask_toggle_deafen(&inner));
        assert!(!asks.borrow().deafened, "the first press undeafens");
        assert!(ask_toggle_deafen(&inner));
        assert!(asks.borrow().deafened, "the second deafens again");
        published.apply(&mut state);
        assert!(state.voice.self_deaf, "and the state ends deafened");
        ask_toggle_mute(&inner).unwrap();
        assert_eq!(*asks.borrow(), MicAsk::default());
        published.apply(&mut state);
        assert_eq!(switches(&state), MicAsk::default());
    }

    /// A toggle under a moderator's mute and deafen opens nothing: the mute's with the ask open and closed, the deafen's
    /// with it closed (with it open that toggle deafens).
    #[tokio::test]
    async fn a_toggle_under_a_moderators_mute_opens_nothing() {
        use crate::state::voice::moderation::{DEAFENED, MUTED};
        let (community, own) = (CommunityId([1; 16]), UserId([9; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(own);
        s.voice.call.community = Some(community);
        s.voice
            .moderation
            .insert(community, [(own, MUTED | DEAFENED)].into_iter().collect());
        let mut state = s.clone();
        let (inner, mut published, _dir) = busy_client(s);
        let mut asks = mic_asks(&inner);
        for muted in [false, true] {
            if muted {
                assert!(ask_muted(&inner, true) && ask_deafened(&inner, true));
                asks.mark_unchanged();
                assert!(!ask_toggle_deafen(&inner), "the undeafen is refused");
            }
            match ask_toggle_mute(&inner) {
                Err(ClientError::Sync(c)) => assert_eq!(c, "E_MODERATOR_MUTED"),
                other => panic!("{other:?}"),
            }
            assert!(!asks.has_changed().unwrap(), "nothing is asked");
        }
        published.apply(&mut state);
        assert!(state.voice.self_mute && state.voice.self_deaf, "nor opened");
    }

    #[test]
    fn the_media_link_debug_shows_no_token() {
        let (_tx, epochs) = watch::channel(None);
        let link = MediaLink {
            channel: ChannelId([1; 16]),
            call_id: [1; 16],
            group_id: [2; 16],
            url: "wss://sfu".into(),
            token: Zeroizing::new("secret-token".into()),
            ice_servers: vec![(
                vec!["turn:x".into()],
                "u".into(),
                Zeroizing::new("cred".into()),
            )],
            max_share_bitrate_bps: None,
            epochs,
        };
        let shown = format!("{link:?}");
        assert!(
            !shown.contains("secret-token") && !shown.contains("cred"),
            "{shown}"
        );
    }
}
