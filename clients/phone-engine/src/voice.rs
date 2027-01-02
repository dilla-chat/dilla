//! Voice, v1 (SURFACE.md, "Voice, v1", frozen 1 January 2027), behind the crate's `voice` feature: the voice channels'
//! calls and records, over the one call driver the desktop runs (`dilla-call-session`'s `CallSession`, without its share
//! and sounds). The call is the running client's ([`VoiceSlot`] in `PhoneClient`, no static); it joins only through
//! `Client::voice().join`, and `wind_up` ends it first ([`PhoneClient::end_voice`]).
//!
//! Nothing here is logged, and no record prints a name or an id in a log line: the phones' rules (SURFACE.md, "Rules
//! for every call") hold for voice too.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_call_session::{CallSession, Parts, Platform, PlatformControls};
use dilla_client::calls::CallPhase;
use dilla_client::features::voice_prefs::values::{Setting, VoiceValues};
use dilla_client::state::voice::{VoiceNotice, VoiceParticipant, moderation};
use dilla_client::state::{AppState, ChannelId};

use crate::engine::lock;
use crate::views::person;
use crate::{CALL_LIMIT, EngineError, PersonView, PhoneClient, client_code, id, refused};

/// A voice call that opens media before the phone's audio stack is ready (Android before `initAndroid`, task A2).
pub const VOICE_NOT_READY: &str = "E_VOICE_NOT_READY";

/// How long a leave's acknowledgement is waited for (`voiceLeave`, and `wind_up` before the client stops).
const LEAVE_WAIT: Duration = Duration::from_secs(2);
/// How long a call session that goes waits for its media to end ([`Platform::quit_wait`]).
const QUIT_WAIT: Duration = Duration::from_secs(2);
/// A ping at or above this many milliseconds is weak (the room's `Weak` banner).
const WEAK_PING_MS: u32 = 300;

/// Somebody in a voice channel (Android `chat.dilla.home.VoicePerson`, iPhone `VoicePerson`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoicePersonView {
    pub person: PersonView,
    /// This person (this device's own entry).
    pub is_you: bool,
    /// The ring is lit: this device's own only while its microphone sends; at most five changes a second reach
    /// `nextChange`.
    pub speaking: bool,
    /// The person muted themselves (a deafened person is muted too).
    pub muted: bool,
    pub deafened: bool,
    /// A moderator muted them (the iPhone's `mutedByModerator`, Android's microphone-off sign).
    pub muted_by_moderator: bool,
    /// Away for a while, as the instance says.
    pub idle: bool,
}

/// A voice channel with people, for Home (Android `HomeRow.Voice`, iPhone `VoiceRow`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceRowView {
    pub channel_id: String,
    pub server_id: String,
    pub name: String,
    /// In the order the instance lists them; empty while only the count is known.
    pub people: Vec<VoicePersonView>,
    /// "n in voice": known before the people may be.
    pub count: u32,
    /// The server's AFK channel.
    pub is_afk: bool,
}

/// Why joining a channel waits (Android `chat.dilla.model.TrustStop`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TrustStop {
    /// A person's safety number changed: compare it first.
    PersonChanged {
        name: String,
    },
    UnknownDevice,
    OtherIdentity,
    NothingToCompare,
    /// A device failed the identity check for another reason.
    LeafFailed,
}

/// Whether the person can join, and if not, why (Android `chat.dilla.voice.Door`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Door {
    /// `leaves`: the call that joining ends first, by its channel's name. `failed`: the last try did not work.
    Open {
        leaves: Option<String>,
        failed: bool,
    },
    Joining,
    /// `here` of `max` are in it.
    Full {
        here: u32,
        max: u32,
    },
    HeldBack {
        stop: TrustStop,
    },
    /// Calls do not get through on this network to `instance` (its host).
    NetworkBlocks {
        instance: String,
    },
    /// The channel is gone, or the person can no longer see it.
    Gone,
}

/// A voice channel before joining it (J1, Android `VoicePreviewState`): reading it sends nothing.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoicePreviewView {
    pub channel_id: String,
    pub room: String,
    pub server: String,
    /// `None` until the voice list has come.
    pub people: Option<Vec<VoicePersonView>>,
    pub door: Door,
}

/// The dock's microphone (Android `chat.dilla.model.Mic`). `Off`: the phone has no microphone, or Dilla may not use it
/// (a join with `micAllowed` false).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MicView {
    On,
    Muted,
    Off,
    MutedByModerator,
}

/// The dock (Android `DockState` without `output`: the audio route is the phone's own, never the engine's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DockView {
    pub mic: MicView,
    pub deafened: bool,
    /// A moderator deafened this person: Undeafen is locked.
    pub deafened_by_moderator: bool,
}

/// One banner at a time, under the header: v1's part of Android's fourteen (no share in v1).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RoomBanner {
    /// `ping` in milliseconds.
    Weak {
        ping: u32,
    },
    Rejoining,
    /// To this room by a moderator; `back`: the room one came from.
    Moved {
        back: Option<String>,
    },
    MutedByModerator,
    NoMicrophone,
    MicrophoneBlocked,
    /// `name`'s safety number changed: nothing is sent or played until it is compared, or they leave.
    PausedSafetyNumber {
        name: String,
    },
    PausedUncheckedDevice,
    /// `voiceInterrupted(true)`: another call (GSM, another app, CallKit's hold) has the audio.
    OnHoldForPhoneCall,
}

/// Why the call is over for this phone (Android `RoomEnd`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RoomEnd {
    /// The connection dropped: the only end with Rejoin.
    Lost,
    /// For a reason the engine does not give.
    Over,
    Closed,
    /// `device`: where the call goes on, by the name the person gave it.
    TakenOver {
        device: String,
    },
    Disconnected,
    Removed,
}

/// Where the call stands. The iPhone's `CallBar.State`: `rejoining` for `Rejoining`, `muted` from the dock, else
/// `connected`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CallPhaseView {
    Joining,
    Live,
    Rejoining,
    Ended,
}

/// Inside a voice channel (Android `RoomState`, v1: no chat, sounds, share or camera).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RoomView {
    pub channel_id: String,
    pub room: String,
    pub server: String,
    pub phase: CallPhaseView,
    /// The call's media is in.
    pub connected: bool,
    /// The person among them (`isYou`).
    pub people: Vec<VoicePersonView>,
    /// In milliseconds; `None` until one is measured.
    pub ping: Option<u32>,
    pub dock: DockView,
    pub banner: Option<RoomBanner>,
    /// Set once the call is over for this phone: the room gives way to why.
    pub end: Option<RoomEnd>,
    /// Nothing is sent or played for this phone (a changed safety number, an unchecked device, a platform hold).
    pub paused: bool,
}

/// The phone's call: the running client's call session and what the platform told it. One per `PhoneClient`.
#[derive(Default)]
pub(crate) struct VoiceSlot {
    /// Made at the first join, gone at `end_voice`.
    session: Mutex<Option<CallSession>>,
    /// The session's platform controls. `held` and `mic_off` are stored and applied under this lock, and a new session's
    /// controls are installed (with both applied) under it before the session can join: no hold or listen-only choice
    /// is lost between a session's start and its controls.
    controls: Mutex<Option<PlatformControls>>,
    /// `end_voice` began: no new join.
    closed: AtomicBool,
    /// The last `voiceJoin` did not allow the microphone: the platform's `mic_off` (the follower closes a running call's
    /// microphone at once; a join is listen-only).
    mic_off: AtomicBool,
    /// `voiceJoin` and `voiceLeave` run one at a time, each whole: no join sees another's half-done mode change. A leave
    /// acts before it takes this (the microphone off, the client's leave issued) and only waits under it.
    ops: Mutex<()>,
    /// Moves at every `voiceLeave`, before it waits for `ops`: a join that began before it is abandoned (checked before
    /// the join is issued and again once its media is in).
    leaves: std::sync::atomic::AtomicU64,
    /// `voiceInterrupted(true)` holds. A hold belongs to one call: stored with `held_in_call`, it ends with that call
    /// ([`PhoneClient::hold_of_an_ended_call`]), so every call starts un-held unless a hold was told for it.
    held: AtomicBool,
    /// The hold was told while a call was this phone's (joining, in it, or rejoining it), or was taken up by a join: it
    /// ends once that call is over. A hold told between calls is the next call's. Changed under `controls`.
    held_in_call: AtomicBool,
    /// A `voiceJoin` runs (from its entry, before the client's call says so): a hold told meanwhile is that call's.
    /// Changed under `controls`.
    joining: AtomicBool,
    /// The session's dead-follower flag ([`CallSession::mic_dead_flag`]), read without the session's lock.
    mic_dead: Mutex<Option<Arc<AtomicBool>>>,
    /// The channel of the last join, until `voiceLeave`: its room is drawn, with its end, after the call ended.
    active: Mutex<Option<ChannelId>>,
    #[cfg(feature = "testing")]
    host: Mutex<Option<Arc<dyn dilla_media::devices::AudioHost>>>,
    /// Test hook: runs once in the next `voiceJoin`, after its running check and before it makes or uses the session.
    #[cfg(feature = "testing")]
    before_session: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test hook: runs once in the next `voiceJoin`, right before it issues the client's join.
    #[cfg(feature = "testing")]
    before_issue: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test hook: runs once in the next `voiceJoin`, right after its media is in.
    #[cfg(feature = "testing")]
    after_media_in: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test hook: runs once in the next `wind_up`, right after `end_voice`.
    #[cfg(feature = "testing")]
    pub(crate) after_end_voice: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test hook: runs once between the call session's start and its controls' install.
    #[cfg(feature = "testing")]
    after_start: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Test hook: the join's wait for its media answers `E_TIMEOUT` once the media is in (a lost answer).
    #[cfg(feature = "testing")]
    media_in_fails: AtomicBool,
}

/// The phone's input stage: the input volume and the sensitivity gate as set; push to talk never turns it off here.
fn phone_stage(v: &VoiceValues) -> dilla_media::gate::InputConfig {
    dilla_media::gate::InputConfig {
        gain: v.input_volume.min(200) as f32 / 100.0,
        gate: dilla_media::gate::SensitivityConfig {
            enabled: true,
            auto: v.sensitivity_auto,
            threshold_db: v.sensitivity_db as f32,
        },
    }
}

/// Whether the phone's audio stack can open media now. Android waits for `initAndroid` (task A2, `android.rs`): before
/// it, libwebrtc has no Java VM and cpal no context, and opening media would crash the app.
fn media_ready() -> bool {
    #[cfg(target_os = "android")]
    let ready = crate::android::ready();
    #[cfg(not(target_os = "android"))]
    let ready = true;
    ready
}

/// Testing only, never in a shipped library (`factory-probe`, built by `PHONE_ENGINE_PROBE=1 build-android.sh`;
/// check-engine-so.sh fails a shipped library that has it): builds LiveKit's runtime, its WebRTC peer connection factory,
/// on a thread of its own, the way a call's media does, and touches no network. `E_VOICE_NOT_READY` before `initAndroid`;
/// without `JNI_OnLoad` it crashes, which is what the app's instrumented test (FactoryOnThePhone) is there to catch.
#[cfg(feature = "factory-probe")]
#[uniffi::export]
pub fn voice_factory_probe() -> Result<(), EngineError> {
    if !media_ready() {
        return Err(refused(VOICE_NOT_READY));
    }
    std::thread::spawn(|| drop(livekit::rtc_engine::lk_runtime::LkRuntime::instance()))
        .join()
        .map_err(|_| refused("E_CALL_MEDIA"))
}

/// Whether another call of this process holds the media router (one call per process): a probe the router takes and
/// gives back at once.
fn media_busy() -> Result<bool, EngineError> {
    let router = dilla_media::transform::Router::get().map_err(|e| refused(e.code()))?;
    let probe = dilla_media::transform::CallMedia::new();
    match router.begin(probe.clone()) {
        Ok(()) => {
            router.end(&probe);
            Ok(false)
        }
        Err(dilla_media::MediaError::Busy) => Ok(true),
        Err(e) => Err(refused(e.code())),
    }
}

/// Why the call is over, from the code its end left (`call.error`).
fn end_of(code: Option<&str>) -> RoomEnd {
    match code {
        Some("E_REMOVED") => RoomEnd::Removed,
        Some("E_CALL_ENDED") => RoomEnd::Closed,
        Some("E_DISCONNECTED") => RoomEnd::Lost,
        _ => RoomEnd::Over,
    }
}

fn voice_person(
    s: &AppState,
    p: &VoiceParticipant,
    community: Option<dilla_client::state::CommunityId>,
) -> VoicePersonView {
    let locked = community
        .and_then(|c| s.voice.moderation.get(&c))
        .and_then(|m| m.get(&p.user_id))
        .copied()
        .unwrap_or(0);
    VoicePersonView {
        person: person(s, p.user_id),
        is_you: p.own,
        speaking: s.voice.speaking.contains(&p.device_id),
        muted: p.muted() || p.deafened(),
        deafened: p.deafened(),
        muted_by_moderator: locked & moderation::MUTED != 0,
        idle: false,
    }
}

fn people(s: &AppState, channel: ChannelId) -> Vec<VoicePersonView> {
    let community = s.channel(channel).map(|c| c.community_id);
    s.voice
        .participants(channel)
        .iter()
        .map(|p| voice_person(s, p, community))
        .collect()
}

/// Home's voice rows: every voice channel with people in it, in the order the state keeps them.
pub(crate) fn voice_rows(s: &AppState) -> Vec<VoiceRowView> {
    s.voice
        .calls
        .iter()
        .filter(|(_, call)| !call.participants.is_empty())
        .filter_map(|(channel, call)| {
            let c = s.channel(*channel)?;
            let afk = s.ring.afk.get(&c.community_id).and_then(|a| a.channel) == Some(*channel);
            Some(VoiceRowView {
                channel_id: channel.hex(),
                server_id: c.community_id.hex(),
                name: c.name.clone(),
                people: people(s, *channel),
                count: u32::try_from(call.participants.len()).unwrap_or(u32::MAX),
                is_afk: afk,
            })
        })
        .collect()
}

#[uniffi::export]
impl PhoneClient {
    /// J1: the channel before joining it, from what the client holds (the voice list follows the instance from the
    /// client's start); sends nothing.
    pub fn voice_preview(&self, channel_id: String) -> Result<VoicePreviewView, EngineError> {
        self.voice_running()?;
        let channel = ChannelId(id(&channel_id)?);
        let s = self.state();
        let Some(c) = s.channel(channel) else {
            return Ok(VoicePreviewView {
                channel_id,
                room: String::new(),
                server: String::new(),
                people: None,
                door: Door::Gone,
            });
        };
        let server = s
            .communities
            .iter()
            .find(|m| m.id == c.community_id)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let call = &s.voice.call;
        let door = if call.channel == Some(channel)
            && matches!(call.phase, CallPhase::Joining | CallPhase::WaitingForRemove)
        {
            Door::Joining
        } else {
            let leaves = call
                .channel
                .filter(|other| *other != channel && call.phase != CallPhase::Idle)
                .and_then(|other| s.channel(other).map(|o| o.name.clone()));
            let failed = call.phase == CallPhase::Idle
                && call.error.is_some()
                && *lock(&self.voice.active) == Some(channel);
            Door::Open { leaves, failed }
        };
        Ok(VoicePreviewView {
            channel_id,
            room: c.name.clone(),
            server,
            people: s.communities_loaded.then(|| people(&s, channel)),
            door,
        })
    }

    /// Joins `channel_id` through `Client::voice().join` and the one call driver; answers once the call's media is in
    /// its room. `mic_allowed` false joins listen-only. One call per process: `E_CALL_BUSY`.
    pub fn voice_join(&self, channel_id: String, mic_allowed: bool) -> Result<(), EngineError> {
        self.voice_running()?;
        let channel = ChannelId(id(&channel_id)?);
        if !media_ready() {
            return Err(refused(VOICE_NOT_READY));
        }
        // Taken before the wait for `ops`: a leave from now on cancels this join, also while it waits for the lock.
        let ticket = self.voice.leaves.load(Ordering::SeqCst);
        let _one = lock(&self.voice.ops);
        let _runs = self.begin_join();
        #[cfg(feature = "testing")]
        if let Some(hook) = lock(&self.voice.before_session).take() {
            hook();
        }
        // The mode the call runs with now (no device microphone, or one), not one recorded after the fact.
        let listening = lock(&self.voice.session)
            .as_ref()
            .is_some_and(CallSession::listen_only);
        let changes_mode = self.in_call() && listening == mic_allowed;
        // A leave came while this waited for the lock: nothing of this join runs, and the leave's microphone-off stays.
        if self.cancelled(ticket) {
            return Err(refused("E_CANCELLED"));
        }
        // The choice applies at once: a running call's microphone closes now if it is not allowed.
        self.set_mic_off(!mic_allowed);
        let live = self.with_session(|s| s.media_live())?;
        if !live && media_busy()? {
            return Err(refused("E_CALL_BUSY"));
        }
        // A call of the other mode is left and joined again: a listen-only join opens no microphone, and a join with it
        // publishes one.
        if changes_mode {
            let _ = self.leave_call();
        }
        // After `set_mic_off` above: a leave that moves `leaves` after this check also turns the microphone off after it,
        // and the client's leave it issued cancels this join (or the check after the media does).
        if self.cancelled(ticket) {
            return Err(refused("E_CANCELLED"));
        }
        #[cfg(feature = "testing")]
        if let Some(hook) = lock(&self.voice.before_issue).take() {
            hook();
        }
        *lock(&self.voice.active) = Some(channel);
        let joined = self
            .with(|c| c.voice().join(channel))
            .and_then(|answer| self.answered(answer))
            .and_then(|()| self.media_in(ticket))
            .and_then(|()| {
                #[cfg(feature = "testing")]
                if let Some(hook) = lock(&self.voice.after_media_in).take() {
                    hook();
                }
                // A leave came while this joined: the call it made is left again.
                if self.cancelled(ticket) {
                    Err(refused("E_CANCELLED"))
                } else {
                    Ok(())
                }
            });
        // `end_voice` began while this joined: the join is left again, and the answer is the stop.
        let joined = match joined {
            Ok(()) if self.voice.closed.load(Ordering::Acquire) => Err(refused("E_STOPPED")),
            other => other,
        };
        if joined.is_err() {
            // The join was issued: it is cancelled before the error is answered. The leave always goes out (with no
            // call it answers at once), so a rejoin or a move the client still had pending is cancelled too; and until
            // the next join says otherwise the microphone is not allowed, so nothing that slips through opens one.
            self.set_mic_off(true);
            let _ = self.leave_call();
            *lock(&self.voice.active) = None;
        }
        self.changes.poke();
        joined
    }

    /// Leaves the call (the acknowledged self-Remove, at most two seconds), then waits for its media to end. No call:
    /// nothing. `E_LEAVE_UNACKNOWLEDGED`: the instance did not answer in time; the media ended all the same.
    pub fn voice_leave(&self) -> Result<(), EngineError> {
        self.voice_running()?;
        // The hang-up acts at once, before any wait: a join in flight is abandoned, the microphone closes now, and the
        // client's leave is issued (it cancels a join the client still runs). Only the wait for the teardown is
        // serialized with the joins.
        self.voice.leaves.fetch_add(1, Ordering::SeqCst);
        self.set_mic_off(true);
        let left = self.with(|c| c.voice().leave())?;
        self.changes.poke();
        let _one = lock(&self.voice.ops);
        *lock(&self.voice.active) = None;
        let answered = self.finish_leave(left);
        self.changes.poke();
        answered
    }

    /// The person's own mute (CallKit's `CXSetMutedCallAction`, the notification's Mute). A moderator's stays.
    pub fn voice_mute(&self, on: bool) -> Result<(), EngineError> {
        self.voice_running()?;
        self.with(|c| c.voice().set_muted(on))
    }

    /// The person's own deafen (a deafened person is muted too).
    pub fn voice_deafen(&self, on: bool) -> Result<(), EngineError> {
        self.voice_running()?;
        self.with(|c| c.voice().set_deafened(on))
    }

    /// The room while a call joins, runs, or has just ended (`end` set); `None` with no call.
    pub fn voice_room(&self) -> Option<RoomView> {
        let s = self.state();
        let call = &s.voice.call;
        let active = *lock(&self.voice.active);
        let channel = call
            .channel
            .filter(|_| call.phase != CallPhase::Idle)
            .or(active)?;
        let phase = match call.phase {
            CallPhase::Joining | CallPhase::WaitingForRemove => CallPhaseView::Joining,
            CallPhase::In => CallPhaseView::Live,
            CallPhase::Idle if call.next == Some(channel) => CallPhaseView::Rejoining,
            // Idle, and any phase the client adds later: the call is not this phone's any more.
            _ => CallPhaseView::Ended,
        };
        let connected = phase == CallPhaseView::Live
            && lock(&self.voice.session)
                .as_ref()
                .is_some_and(CallSession::media_joined);
        let (mod_muted, mod_deafened) = dilla_client::features::voice_moderation::own_locked(&s);
        // Off only for a call whose media really runs without a device microphone (no input stream is open then).
        let listening = phase == CallPhaseView::Live
            && lock(&self.voice.session)
                .as_ref()
                .is_some_and(CallSession::listen_only);
        let not_allowed = listening && self.voice.mic_off.load(Ordering::Acquire);
        let mic_lost = s.voice.notice == Some(VoiceNotice::MicLost);
        // A call whose microphone follower is gone keeps its microphone closed: drawn off, whatever the switches say.
        let dead = phase == CallPhaseView::Live
            && lock(&self.voice.session)
                .as_ref()
                .is_some_and(CallSession::mic_closed_for_good);
        let mic = if listening || dead {
            MicView::Off
        } else if mod_muted {
            MicView::MutedByModerator
        } else if s.voice.self_mute || s.voice.self_deaf {
            MicView::Muted
        } else {
            MicView::On
        };
        let held = self.voice.held.load(Ordering::Acquire) && !self.hold_of_an_ended_call();
        let paused = held || (phase == CallPhaseView::Live && call.paused());
        let ping = call.ping_ms;
        let banner = if phase == CallPhaseView::Ended {
            None
        } else if held {
            Some(RoomBanner::OnHoldForPhoneCall)
        } else if call.paused() {
            match (call.error.as_deref(), call.changed_user) {
                (Some("E_UMK_CHANGED"), Some(user)) => Some(RoomBanner::PausedSafetyNumber {
                    name: person(&s, user).name,
                }),
                _ => Some(RoomBanner::PausedUncheckedDevice),
            }
        } else if not_allowed {
            Some(RoomBanner::MicrophoneBlocked)
        } else if mic_lost || listening || dead {
            Some(RoomBanner::NoMicrophone)
        } else if mod_muted {
            Some(RoomBanner::MutedByModerator)
        } else if phase == CallPhaseView::Rejoining {
            Some(RoomBanner::Rejoining)
        } else {
            ping.filter(|ms| *ms >= WEAK_PING_MS)
                .map(|ping| RoomBanner::Weak { ping })
        };
        let c = s.channel(channel);
        let server = c
            .and_then(|c| s.communities.iter().find(|m| m.id == c.community_id))
            .map(|m| m.name.clone())
            .unwrap_or_default();
        Some(RoomView {
            channel_id: channel.hex(),
            room: c.map(|c| c.name.clone()).unwrap_or_default(),
            server,
            phase,
            connected,
            people: people(&s, channel),
            ping,
            dock: DockView {
                mic,
                deafened: s.voice.self_deaf,
                deafened_by_moderator: mod_deafened,
            },
            banner,
            end: (phase == CallPhaseView::Ended).then(|| end_of(call.error.as_deref())),
            paused,
        })
    }

    /// The platform's hold (Telecom inactive/active, CallKit hold, an audio-session interruption, losing the audio
    /// session): muted and deafened at the media, the others told so through this device's `voice_self`, the person's
    /// own switches untouched; `OnHoldForPhoneCall`. The hold is the call's it is told in (one starting, running or
    /// rejoining), or the next call's when told between calls; it ends with that call.
    pub fn voice_interrupted(&self, on: bool) -> Result<(), EngineError> {
        self.voice_running()?;
        {
            // The media's hold and what the others are told, under one lock: no second change lands between them, and
            // no telling of the session's own (a call's start, a dead follower) either.
            let controls = lock(&self.voice.controls);
            let in_call = !self.call_over();
            self.voice
                .held_in_call
                .store(on && in_call, Ordering::Release);
            self.apply_hold(controls.as_ref(), on)?;
        }
        self.changes.poke();
        Ok(())
    }

    /// The audio route changed: the microphone and the speaker reopen on the current default.
    pub fn voice_route_changed(&self) -> Result<(), EngineError> {
        self.voice_running()?;
        if let Some(controls) = lock(&self.voice.controls).as_ref() {
            controls.route_changed();
        }
        Ok(())
    }

    /// `person_id`'s volume for this person alone, 0 to 200 percent (the room's person sheet).
    pub fn voice_person_volume(&self, person_id: String, percent: u32) -> Result<(), EngineError> {
        self.voice_running()?;
        let user = crate::views::hex(&id(&person_id)?);
        self.with(|c| c.voice_prefs().set(Setting::UserVolume { user, percent }))?
            .map(drop)
            .map_err(|e| refused(client_code(e.code())))
    }

    /// Mutes `person_id` for this person alone (their volume to 0), or back to 100.
    pub fn voice_mute_for_me(&self, person_id: String, on: bool) -> Result<(), EngineError> {
        self.voice_person_volume(person_id, if on { 0 } else { 100 })
    }
}

impl PhoneClient {
    /// Every voice call after `stop` (or once `end_voice` began) answers `E_STOPPED`, as every other call does.
    fn voice_running(&self) -> Result<(), EngineError> {
        if self.is_running() && !self.voice.closed.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(refused("E_STOPPED"))
        }
    }

    /// `f` on the call session, made at the first join: the phones' platform (no push to talk, the platform's hold, a
    /// listen-only join when the microphone is not allowed), on the system's audio host.
    fn with_session<T>(&self, f: impl FnOnce(&CallSession) -> T) -> Result<T, EngineError> {
        let mut slot = lock(&self.voice.session);
        // `end_voice` began: no session is made or used any more (checked under the lock `end_voice` closes under).
        if self.voice.closed.load(Ordering::Acquire) {
            return Err(refused("E_STOPPED"));
        }
        if slot.is_none() {
            // The phone's own permission comes as `micAllowed` (the platform's `mic_off`), not from the OS here.
            let (platform, controls) =
                Platform::new(Arc::new(|| false), false, phone_stage, QUIT_WAIT);
            // The walks' silent host where the walk's launch environment asks for it (silent_audio.rs).
            #[cfg(feature = "testing")]
            let host = lock(&self.voice.host)
                .clone()
                .or_else(crate::silent_audio::from_env)
                .unwrap_or_else(dilla_media::devices::system);
            #[cfg(not(feature = "testing"))]
            let host = dilla_media::devices::system();
            let started = self.with(|c| CallSession::start(c, Parts::audio(platform, host)))?;
            let started = started.map_err(|_| refused("E_RUNTIME"))?;
            *lock(&self.voice.mic_dead) = Some(started.mic_dead_flag());
            *slot = Some(started);
            #[cfg(feature = "testing")]
            if let Some(hook) = lock(&self.voice.after_start).take() {
                hook();
            }
            // Installed with the hold and the microphone's choice as they are now, under the lock they are changed under,
            // before this returns and the session can join.
            let mut installed = lock(&self.voice.controls);
            controls.hold(self.voice.held.load(Ordering::Acquire));
            controls.microphone_allowed(!self.voice.mic_off.load(Ordering::Acquire));
            *installed = Some(controls);
        }
        Ok(f(slot.as_ref().expect("made above")))
    }

    /// Stores the platform's hold and applies it: the media's hold, then what the others are told (`voice_self`), both
    /// under the platform's telling lock. The caller holds `controls`' lock (`controls` is what it guards).
    fn apply_hold(&self, controls: Option<&PlatformControls>, on: bool) -> Result<(), EngineError> {
        // A call whose microphone follower is gone stays told muted and deafened whatever the platform says: its flag,
        // read under the platform's telling lock (the session sets it under that lock too).
        let dead = lock(&self.voice.mic_dead).clone();
        let tell = |on: bool| {
            let dead = dead.as_ref().is_some_and(|d| d.load(Ordering::Acquire));
            self.with(|c| c.voice().set_platform_hold(on || dead))
        };
        self.voice.held.store(on, Ordering::Release);
        match controls {
            Some(controls) => {
                let mut told = Ok(());
                controls.hold_then(on, || told = tell(on));
                told
            }
            None => tell(on),
        }
    }

    /// No call is this phone's: no `voiceJoin` runs, and the client's call is over (idle, with no rejoin or move to
    /// come). A leave, a failed join, and the engine's own ends (a removal, a trust block, a lost call given up) all end
    /// here.
    fn call_over(&self) -> bool {
        if self.voice.joining.load(Ordering::Acquire) {
            return false;
        }
        let s = self.state();
        s.voice.call.phase == CallPhase::Idle && s.voice.call.next.is_none()
    }

    /// The stored hold was told in a call (or taken up by one) that is over now: it ended with that call.
    fn hold_of_an_ended_call(&self) -> bool {
        self.voice.held_in_call.load(Ordering::Acquire) && self.call_over()
    }

    /// `voiceJoin`'s entry, under `controls`' lock: a hold left by a call that ended is let go (it was that call's, and
    /// nothing of it reaches this one), and from here on a hold told is this join's, as is one told before it, between
    /// calls. Answers the guard that says the join is over when dropped.
    fn begin_join(&self) -> JoinRuns<'_> {
        let controls = lock(&self.voice.controls);
        if self.voice.held.load(Ordering::Acquire) && self.hold_of_an_ended_call() {
            // No call runs: the media has nothing to open, and the client has no call to tell. A stopped client's
            // refusal is the join's own to answer.
            let _ = self.apply_hold(controls.as_ref(), false);
        }
        self.voice.joining.store(true, Ordering::Release);
        let held = self.voice.held.load(Ordering::Acquire);
        self.voice.held_in_call.store(held, Ordering::Release);
        JoinRuns(self)
    }

    /// Stores whether the microphone is not allowed and applies it to the session's controls, under their lock.
    fn set_mic_off(&self, off: bool) {
        let controls = lock(&self.voice.controls);
        self.voice.mic_off.store(off, Ordering::Release);
        if let Some(controls) = controls.as_ref() {
            controls.microphone_allowed(!off);
        }
    }

    /// Whether this phone is in a call: joining, in it, or its media still live.
    fn in_call(&self) -> bool {
        self.state().voice.call.phase != CallPhase::Idle
            || lock(&self.voice.session)
                .as_ref()
                .is_some_and(CallSession::media_live)
    }

    /// Waits until the joined call's media is in its room, or the call ended (its code), within the engine's limit.
    /// Whether a `voiceLeave` came after `ticket` was taken. A cancelled join turns the microphone off again (its own
    /// `set_mic_off` may have landed after the leave's), so the hang-up's choice is what stays.
    fn cancelled(&self, ticket: u64) -> bool {
        let cancelled = self.voice.leaves.load(Ordering::SeqCst) != ticket;
        if cancelled {
            self.set_mic_off(true);
        }
        cancelled
    }

    /// Waits for the join's media to be in its room, at most [`CALL_LIMIT`]; a `voiceLeave` after `ticket` ends the wait
    /// at once (`E_CANCELLED`: the caller leaves again).
    fn media_in(&self, ticket: u64) -> Result<(), EngineError> {
        let end = Instant::now() + CALL_LIMIT;
        loop {
            if self.cancelled(ticket) {
                return Err(refused("E_CANCELLED"));
            }
            // In as `voiceRoom` draws it connected: the media joined and the published call in. The client answers its
            // join before its publisher shows the call in (a busy publisher shows it later), and the media may be in
            // before that: the answer waits for both.
            let joined = lock(&self.voice.session)
                .as_ref()
                .is_some_and(CallSession::media_joined);
            let s = self.state();
            if joined && s.voice.call.phase == CallPhase::In {
                #[cfg(feature = "testing")]
                if self.voice.media_in_fails.load(Ordering::Acquire) {
                    return Err(refused("E_TIMEOUT"));
                }
                return Ok(());
            }
            // Over only when the client's own call says so too (its media link gone, set at once by every end): an idle
            // the publisher has not moved on from yet is the state from before this join.
            let linked = self.with(|c| c.voice().media().borrow().is_some())?;
            if s.voice.call.phase == CallPhase::Idle && s.voice.call.next.is_none() && !linked {
                let code = s
                    .voice
                    .call
                    .error
                    .clone()
                    .unwrap_or_else(|| "E_CALL_ENDED".to_owned());
                return Err(refused(client_code(&code)));
            }
            if Instant::now() >= end {
                return Err(refused("E_TIMEOUT"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Leaves the call (at most [`LEAVE_WAIT`] for its acknowledgement), then waits for its media to end.
    /// The leave is always issued, also with no call (it answers at once then): it moves the client's join generation on,
    /// so a rejoin or a followed move the client still had pending ends `E_CANCELLED`.
    fn leave_call(&self) -> Result<(), EngineError> {
        let left = self.with(|c| c.voice().leave())?;
        self.finish_leave(left)
    }

    /// Waits for an issued leave's answer (bounded) and then for the call's media to end (bounded).
    fn finish_leave(
        &self,
        left: tokio::sync::oneshot::Receiver<Result<(), dilla_client::ClientError>>,
    ) -> Result<(), EngineError> {
        let answered = self
            .waits
            .block_on(async { tokio::time::timeout(LEAVE_WAIT, left).await });
        let end = Instant::now() + QUIT_WAIT;
        while lock(&self.voice.session)
            .as_ref()
            .is_some_and(CallSession::media_live)
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        match answered {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(e))) => Err(refused(client_code(e.code()))),
            Ok(Err(_)) => Err(refused("E_STOPPED")),
            Err(_) => Err(refused("E_LEAVE_UNACKNOWLEDGED")),
        }
    }

    /// The first step of `wind_up` (stop, the last handle's drop, a removed device): no new join; the call left (its
    /// acknowledgement waited for at most [`LEAVE_WAIT`]); then the call session goes: the microphone and the playout
    /// closed, the room's close handed on within its bound, the media's keys dropped with it.
    pub(crate) fn end_voice(&self) {
        // Closed under the session's lock, the lock a new session is made under ([`PhoneClient::with_session`]): a join
        // that passed its running check before this finds no session to join with, and makes none.
        {
            let _slot = lock(&self.voice.session);
            self.voice.closed.store(true, Ordering::Release);
        }
        if self.is_running() {
            let _ = self.leave_call();
        }
        let session = lock(&self.voice.session).take();
        drop(session);
        {
            // The call is over, and its hold with it.
            let mut controls = lock(&self.voice.controls);
            controls.take();
            self.voice.held.store(false, Ordering::Release);
            self.voice.held_in_call.store(false, Ordering::Release);
        }
        lock(&self.voice.mic_dead).take();
    }
}

/// A `voiceJoin` runs while this lives ([`PhoneClient::begin_join`]); its drop says it is over, under `controls`' lock.
struct JoinRuns<'a>(&'a PhoneClient);

impl Drop for JoinRuns<'_> {
    fn drop(&mut self) {
        let _controls = lock(&self.0.voice.controls);
        self.0.voice.joining.store(false, Ordering::Release);
    }
}

/// The live tests' hooks (feature `testing`): never in the shipped library.
#[cfg(feature = "testing")]
#[doc(hidden)]
impl PhoneClient {
    /// The audio host the next call session opens its devices on (a fake one that counts open streams).
    pub fn set_voice_host_for_test(&self, host: Arc<dyn dilla_media::devices::AudioHost>) {
        *lock(&self.voice.host) = Some(host);
    }

    /// Runs `f` on the running client.
    pub fn with_client_for_test<T>(&self, f: impl FnOnce(&dilla_client::Client) -> T) -> Option<T> {
        self.with(f).ok()
    }

    /// Whether the call's microphone is muted at the audio path; `None` before the first call.
    pub fn voice_mic_muted_for_test(&self) -> Option<bool> {
        lock(&self.voice.session)
            .as_ref()
            .and_then(CallSession::mic_muted)
    }

    /// Whether the call's speaker is deafened at the audio path; `None` before the first call.
    pub fn voice_speaker_deafened_for_test(&self) -> Option<bool> {
        lock(&self.voice.session)
            .as_ref()
            .and_then(CallSession::speaker_deafened)
    }

    /// Runs `hook` once, between the next call session's start and its controls' install.
    pub fn after_voice_start_for_test(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.voice.after_start) = Some(hook);
    }

    /// The join's wait for its media answers `E_TIMEOUT` once the media is in, until `false`.
    pub fn fail_voice_media_in_for_test(&self, on: bool) {
        self.voice.media_in_fails.store(on, Ordering::Release);
    }

    /// Runs `hook` once in the next `voiceJoin`, after its running check and before it makes or uses the session.
    pub fn before_voice_session_for_test(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.voice.before_session) = Some(hook);
    }

    /// Runs `hook` once in the next `voiceJoin`, right after its media is in (a join that just connected).
    pub fn after_voice_media_in_for_test(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.voice.after_media_in) = Some(hook);
    }

    /// Runs `hook` once in the next `voiceJoin`, after its last cancel check and right before it issues the join.
    pub fn before_voice_issue_for_test(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.voice.before_issue) = Some(hook);
    }

    /// Runs `f` while this thread holds the call session's lock (as `voiceRoom` or a join's media wait hold it).
    pub fn with_voice_session_locked_for_test(&self, f: impl FnOnce()) {
        let _slot = lock(&self.voice.session);
        f();
    }

    /// Whether the microphone is not allowed now (the platform's `mic_off`).
    pub fn voice_mic_off_for_test(&self) -> bool {
        self.voice.mic_off.load(Ordering::Acquire)
    }

    /// How many calls' media have joined their room in this phone's call session (0 with no session).
    pub fn voice_media_joins_for_test(&self) -> u64 {
        lock(&self.voice.session)
            .as_ref()
            .map_or(0, CallSession::media_joins_for_test)
    }

    /// Runs `hook` once in the next `wind_up`, right after the call was ended there.
    pub fn after_end_voice_for_test(&self, hook: Box<dyn FnOnce() + Send>) {
        *lock(&self.voice.after_end_voice) = Some(hook);
    }

    /// The epoch the current call's media seals under; `None` when it holds no sending key (or there is no call).
    pub fn voice_sending_epoch_for_test(&self) -> Option<u64> {
        lock(&self.voice.session)
            .as_ref()
            .and_then(CallSession::sending_epoch_for_test)
    }

    /// Whether a call session exists (made at a join, gone at `end_voice`).
    pub fn has_voice_session_for_test(&self) -> bool {
        lock(&self.voice.session).is_some()
    }

    /// The current call's microphone follower panics at its next change (gate G7).
    pub fn panic_voice_follower_for_test(&self) {
        if let Some(s) = lock(&self.voice.session).as_ref() {
            s.panic_follower_for_test();
        }
    }
}

/// The iPhone's factory check (task I1): LiveKit's runtime built with no network, and its video encoder factory asked
/// for its codecs. That is where an app linked without libwebrtc's Objective-C categories (`-ObjC`, or a `-force_load`
/// of this library) aborts ("unrecognized selector" in `MaxSupportedLevelForProfile`), even in a voice-only call: the
/// test host calls it at launch (App/TestHost, `-voiceFactoryCheck`). Not in the UniFFI surface; the shipped app never
/// calls it, so its link drops it. True once the factory answered with at least one codec. Apple only: Android's cdylib
/// would export it (check-engine-so.sh fails a library that does); Android's probe is `voice_factory_probe`.
#[cfg(target_vendor = "apple")]
#[unsafe(no_mangle)]
pub extern "C" fn phone_engine_voice_factory_check() -> bool {
    let runtime = livekit::rtc_engine::lk_runtime::LkRuntime::instance();
    !runtime
        .pc_factory()
        .get_rtp_sender_capabilities(livekit::webrtc::MediaType::Video)
        .codecs
        .is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ended_call_says_why() {
        assert_eq!(end_of(Some("E_REMOVED")), RoomEnd::Removed);
        assert_eq!(end_of(Some("E_CALL_ENDED")), RoomEnd::Closed);
        assert_eq!(end_of(Some("E_DISCONNECTED")), RoomEnd::Lost);
        assert_eq!(end_of(Some("E_DEVICE_UNLISTED")), RoomEnd::Over);
        assert_eq!(end_of(None), RoomEnd::Over);
    }

    #[test]
    fn a_phone_never_gates_on_push_to_talk() {
        let ptt = VoiceValues {
            mode: dilla_client::features::voice_prefs::values::InputMode::Ptt,
            ..VoiceValues::default()
        };
        assert!(phone_stage(&ptt).gate.enabled);
    }
}
