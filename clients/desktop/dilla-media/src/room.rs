//! One call: the LiveKit room dillad's token opens, with every frame `dilla-sframe/1`.
//!
//! Join order, each step fail closed:
//! 1. the hook is installed (before the process's first PeerConnection) and this call's
//!    [`CallMedia`] becomes the router's current call (one per process);
//! 2. the call group's epoch keys are registered ([`EpochKeys::on_epoch`]); nothing is published
//!    before the first one is installed;
//! 3. the room is joined with LiveKit's publication encryption flag set to `CUSTOM` (a browser drops
//!    a `NONE`-flagged publication whole) and none of LiveKit's own frame crypto: the dilla hook owns
//!    every transform, so its `KeyProvider` is never used;
//! 4. each subscribed track is bound by its own transformer handle (found from the track object,
//!    never from an id the SFU chose) to its participant's device (identity: exactly 32 lowercase
//!    hex digits) and its publication's slot; an unverified stream, a kind/source mismatch or a
//!    `NONE`-flagged publication is never bound, so its frames are held and then dropped;
//! 5. the microphone is published; its sender transformer is bound to the microphone slot as it
//!    attaches.
//!
//! A sender's transformer is never replaced (libwebrtc's ChannelSend takes one transformer delegate
//! per stream, and the vendored glue refuses `RtpSender::set_track` to another track): switching
//! the microphone switches the device under the same track ([`Call::set_mic`]), and muting disables
//! the track ([`Call::set_muted`]); neither touches the sender.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_core::sframe::Slot;
use futures_util::StreamExt;
use livekit::DisconnectReason;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::peer_connection_factory::IceServer;
use livekit::webrtc::prelude::{
    AudioFrame, I420Buffer, RtcVideoSource, VideoFrame, VideoResolution, VideoRotation,
};
/// The ICE types a [`LinkPath`] holds, so a caller can match on a path without depending on livekit.
pub use livekit::webrtc::stats::{IceCandidateType, IceServerTransportProtocol};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::apm::{Apm, ApmFlags};
use crate::backlog::Backlog;
use crate::capture::{self, CaptureConfig};
use crate::capture_source::{CaptureSource, Frame, PixelFormat, ShareKind, ShareOptions};
use crate::devices::{self, AudioHost, DeviceId};
use crate::gate::{InputConfig, InputStage};
use crate::noise::{FRAME_SAMPLES, NoiseMode, NoiseProcessor, RATE, embedded_model};
use crate::playout::{PlayoutSink, Speaker};
use crate::stop::StopTicket;
use crate::transform::{CallMedia, Router, Stats, hex};
use crate::voice::{MicFrame, Voice, VoiceDetector};
use crate::{EpochKeys, MediaError, MediaEvent, ffi};

/// What dillad's `POST /v1/channels/{id}/calls` answers for this device (L-HTTP-102): the room's
/// LiveKit URL, the token minted for this device's leaf, and the instance's ICE servers (empty: the
/// SFU's own).
#[derive(Clone)]
pub struct LiveKitToken {
    pub url: String,
    pub token: Zeroizing<String>,
    pub ice_servers: Vec<IceServer>,
}

impl std::fmt::Debug for LiveKitToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveKitToken")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// The microphone a call publishes.
pub enum Mic {
    /// Nothing is published (listen only).
    None,
    /// A device microphone (`None`: the system default), captured by [`capture::Mic`]: echo
    /// cancellation against the call's speaker, gain control and the noise mode (`Enhanced`
    /// included; without its model the microphone runs `Standard` and a
    /// [`MediaEvent::EnhancedUnavailable`] follows, see [`Call::events`]).
    Device {
        id: Option<String>,
        noise: NoiseMode,
    },
    /// 10 ms frames of 48 kHz mono samples the application captures, processed by `noise` before
    /// they are encoded.
    Pcm {
        frames: mpsc::Receiver<Vec<i16>>,
        noise: NoiseMode,
    },
}

pub struct CallOptions {
    pub mic: Mic,
    /// Play the call through the system's speakers ([`Speaker`], which also gives the echo canceller
    /// its reference). Off for a headless participant. With no output device the call still joins
    /// and plays nowhere until one appears ([`Speaker::open_waiting`]).
    pub playout: bool,
    /// The output device the call plays on (`id` from [`crate::devices::outputs`], `None`: the system default): the
    /// person's saved Output device. One that cannot be opened falls back to the system default, with one
    /// [`MediaEvent::SpeakerNotOpened`], and never fails the join. [`Call::set_speaker`] changes it during
    /// the call.
    pub speaker: Option<String>,
    /// How long the join waits for the first epoch key before it gives up (nothing published).
    pub key_timeout: Duration,
    /// Echo cancellation and gain control of a device microphone (the person's voice settings).
    pub apm_flags: ApmFlags,
    /// The microphone's input stage: the input volume and the voice-activity gate (the person's voice settings; push to
    /// talk turns the gate off). [`Call::set_input`] changes it during the call. The default passes every frame.
    pub input: InputConfig,
    /// The call's mute and deafen, which the caller may keep a clone of: it works while the call joins too. Muted, the
    /// microphone track is muted before it is published, so no frame of the person's voice is ever encoded before the
    /// mute (a muted or push-to-talk join). Each call has a switch of its own.
    pub switch: MuteSwitch,
    /// Join with the microphone prepared but not published: a server-muted member's token carries no microphone grant, so
    /// a publish would be refused and fail the join. [`Call::republish_microphone`] publishes it once the mute is lifted.
    pub mic_withheld: bool,
    /// Where the call's room close goes when the call is dropped without `leave` (see [`RoomCloses`]). The runtime the
    /// call joins on awaits it before it shuts down; the default is a registry of this call's own.
    pub room_closes: RoomCloses,
    /// The instance's share cap in b/s (the calls response's `max_share_bitrate_bps`): a camera's or screen share's top
    /// layer is published at no more than it; a simulcast screen share's lower layer adds at most [`SHARE_LOW_BPS`]
    /// (1.2 Mb/s) on top. `None`: the picked quality's own estimate.
    pub share_cap_bps: Option<u64>,
    /// Tests (the `testing` feature): see [`PublishHold`].
    #[cfg(feature = "testing")]
    pub publish_hold: Option<watch::Sender<PublishHold>>,
}

/// Tests (the `testing` feature): whether a join waits in the room before it publishes the microphone.
#[cfg(feature = "testing")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishHold {
    Off,
    On,
    /// On, and a join waits there.
    Reached,
}

/// The room closes that dropped calls handed to their runtime, until they finish. A `Call` dropped without
/// [`leave`](Call::leave) cannot wait for its room's close: it spawns it on the runtime it joined on and registers it
/// here. Whoever shuts that runtime down awaits [`closed`](RoomCloses::closed) first, since a shutdown cancels a close
/// still running, and a room that is never closed keeps its PeerConnection and frame transformers for the life of the
/// process. One registry per runtime (a desktop media session's), so one window never waits on another window's
/// close, and one window's wait never takes another window's closes.
#[derive(Clone, Default)]
pub struct RoomCloses(Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>);

impl RoomCloses {
    /// Registers a room close running on this registry's runtime (a dropped call's, or a close its owner stopped waiting
    /// for), so the runtime's shutdown waits for it ([`closed`](RoomCloses::closed)).
    pub fn add(&self, close: tokio::task::JoinHandle<()>) {
        let mut closes = self.0.lock().unwrap_or_else(|p| p.into_inner());
        closes.retain(|c| !c.is_finished());
        closes.push(close);
    }

    /// Waits until every room registered here has closed (its close task ended), those registered while it waits
    /// included. The caller bounds it.
    pub async fn closed(&self) {
        loop {
            let pending = std::mem::take(&mut *self.0.lock().unwrap_or_else(|p| p.into_inner()));
            if pending.is_empty() {
                return;
            }
            for close in pending {
                let _ = close.await;
            }
        }
    }
}

impl Default for CallOptions {
    fn default() -> Self {
        Self {
            mic: Mic::Device {
                id: None,
                noise: NoiseMode::Standard,
            },
            playout: true,
            speaker: None,
            key_timeout: Duration::from_secs(10),
            apm_flags: ApmFlags::default(),
            input: InputConfig::OPEN,
            switch: MuteSwitch::new(false, false),
            mic_withheld: false,
            room_closes: RoomCloses::default(),
            share_cap_bps: None,
            #[cfg(feature = "testing")]
            publish_hold: None,
        }
    }
}

/// The speaking level (RMS of the last 100 ms, 0 to 1) of each verified remote device, by device
/// id (hex). A device appears only once one of its frames has authenticated.
pub type RemoteLevels = BTreeMap<String, f32>;

/// The decoded volume of a remote device that counts as heard: an RMS over one 10 ms frame above this (the web call
/// tests' `AUDIBLE_RMS`).
pub const AUDIBLE_RMS: f32 = 0.005;

/// The most [`AudioEdge`]s a call keeps (the oldest go first).
const MAX_EDGES: usize = 4096;

/// One change of a verified remote audio stream's decoded audio between quiet and audible (the receive side's
/// first-audio measurement, as the web music tests sample their call audio graph): each decoded 10 ms frame is compared
/// with [`AUDIBLE_RMS`], and a change is stamped with the wall clock as the frame comes out of the decoder. A stream that
/// ends (unsubscribed) while audible ends with a quiet edge.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioEdge {
    /// The device (hex).
    pub device: String,
    /// The stream (`<device>:<track sid>`): a device publishes a new track for each music item, say.
    pub stream: String,
    /// When, in milliseconds since the Unix epoch (fractional): comparable with another process's on one machine.
    pub at_ms: f64,
    /// Audible from here on (else quiet).
    pub audible: bool,
}

/// A room error's code for a log line: a variant label, never the error's text (it carries the server's message, a
/// track's SID or a room's name). A refused request is just "request".
fn room_code(e: &RoomError) -> &'static str {
    match e {
        RoomError::Engine(_) => "engine",
        RoomError::Internal(_) => "room",
        RoomError::Rtc(_) => "rtc",
        RoomError::TrackAlreadyPublished => "already-published",
        RoomError::AlreadyClosed => "already-closed",
        RoomError::Request { .. } => "request",
    }
}

/// The call's audio as a whole, as the web specs hear it (the loudest of every remote analyser): audible while any
/// stream is. Answers each change `(at_ms, audible)` of `edges` (oldest first); a stream's quiet edge with no audible
/// one before it changes nothing.
pub fn heard(edges: &[AudioEdge]) -> Vec<(f64, bool)> {
    let mut on: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::new();
    for e in edges {
        let before = !on.is_empty();
        if e.audible {
            on.insert(&e.stream);
        } else {
            on.remove(e.stream.as_str());
        }
        if !on.is_empty() != before {
            out.push((e.at_ms, !on.is_empty()));
        }
    }
    out
}

/// What a call keeps of the audio it decoded: the last second of each remote device (tests and diagnostics), the
/// quiet/audible edges ([`Call::remote_audio_edges`]) and the streams audible now.
#[derive(Default)]
struct Heard {
    tails: HashMap<String, VecDeque<i16>>,
    edges: VecDeque<AudioEdge>,
    audible: BTreeMap<String, String>,
    /// A measurement asked for the edges ([`Call::clear_audio_edges`]): before that none are kept, so a call that is
    /// never measured allocates nothing per edge (w2-bot-review M-C4). What is audible is followed either way.
    recording: bool,
    /// The same edges at the speaking ring's line ([`Call::remote_ring_edges`]).
    ring: EdgeLog,
}

/// Edges at one line, and the streams over it now.
#[derive(Default)]
struct EdgeLog {
    edges: VecDeque<AudioEdge>,
    audible: BTreeMap<String, String>,
}

impl EdgeLog {
    fn record(&mut self, edge: AudioEdge, recording: bool) {
        if edge.audible {
            self.audible
                .insert(edge.stream.clone(), edge.device.clone());
        } else {
            self.audible.remove(&edge.stream);
        }
        if !recording {
            return;
        }
        if self.edges.len() == MAX_EDGES {
            self.edges.pop_front();
        }
        self.edges.push_back(edge);
    }

    fn restart(&mut self, at_ms: f64) {
        self.edges = self
            .audible
            .iter()
            .map(|(stream, device)| AudioEdge {
                device: device.clone(),
                stream: stream.clone(),
                at_ms,
                audible: true,
            })
            .collect();
    }
}

impl Heard {
    fn record_ring(&mut self, edge: AudioEdge) {
        self.ring.record(edge, self.recording);
    }

    fn record(&mut self, edge: AudioEdge) {
        if edge.audible {
            self.audible
                .insert(edge.stream.clone(), edge.device.clone());
        } else {
            self.audible.remove(&edge.stream);
        }
        if !self.recording {
            return;
        }
        if self.edges.len() == MAX_EDGES {
            self.edges.pop_front();
        }
        self.edges.push_back(edge);
    }

    /// Forgets the edges; each stream audible now starts the new record with an audible edge at `at_ms`.
    fn restart(&mut self, at_ms: f64) {
        self.recording = true;
        self.ring.restart(at_ms);
        self.edges = self
            .audible
            .iter()
            .map(|(stream, device)| AudioEdge {
                device: device.clone(),
                stream: stream.clone(),
                at_ms,
                audible: true,
            })
            .collect();
    }
}

type Tails = Arc<Mutex<Heard>>;

/// Follows one remote audio stream's audibility; when its reader ends (the track ended or was unsubscribed, or the
/// reader was aborted) while audible, the stream's record ends with a quiet edge.
struct EdgeTracker {
    heard: Tails,
    device: String,
    stream: String,
    audible: bool,
    /// Over the speaking ring's line (the ring-line edges).
    ringing: bool,
}

impl Drop for EdgeTracker {
    fn drop(&mut self) {
        if self.audible || self.ringing {
            let mut heard = self.heard.lock().unwrap_or_else(|p| p.into_inner());
            let quiet = AudioEdge {
                device: self.device.clone(),
                stream: self.stream.clone(),
                at_ms: wall_ms(),
                audible: false,
            };
            if self.ringing {
                heard.record_ring(quiet.clone());
            }
            if self.audible {
                heard.record(quiet);
            }
        }
    }
}

/// The wall clock in milliseconds since the Unix epoch.
fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// The RMS of one frame of samples, 0 to 1.
pub fn frame_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples
        .iter()
        .map(|s| {
            let x = f32::from(*s) / 32768.0;
            x * x
        })
        .sum();
    (sum / samples.len() as f32).sqrt()
}

/// Follows one stream's frames: answers the edge a frame makes (`None`: no change). A frame of an unverified device is
/// quiet, so a device's first audible edge is never earlier than its first authenticated frame. `verified` is asked only
/// for a loud frame (w2-bot-review I-C1: a quiet frame never touches the call's transform).
fn edge_of(
    audible: &mut bool,
    (device, stream): (&str, &str),
    samples: &[i16],
    verified: impl FnOnce() -> bool,
    at_ms: f64,
) -> Option<AudioEdge> {
    edge_when(
        frame_rms(samples) > AUDIBLE_RMS,
        audible,
        (device, stream),
        verified,
        at_ms,
    )
}

/// [`edge_of`] at the speaking ring's line: a frame at or over [`crate::speaking::RING_RMS`] is loud (the
/// ring-line edges, [`Call::remote_ring_edges`]).
fn ring_edge_of(
    audible: &mut bool,
    ids: (&str, &str),
    samples: &[i16],
    verified: impl FnOnce() -> bool,
    at_ms: f64,
) -> Option<AudioEdge> {
    edge_when(
        frame_rms(samples) >= crate::speaking::RING_RMS,
        audible,
        ids,
        verified,
        at_ms,
    )
}

fn edge_when(
    loud: bool,
    audible: &mut bool,
    (device, stream): (&str, &str),
    verified: impl FnOnce() -> bool,
    at_ms: f64,
) -> Option<AudioEdge> {
    let now = loud && verified();
    (now != *audible).then(|| {
        *audible = now;
        AudioEdge {
            device: device.to_owned(),
            stream: stream.to_owned(),
            at_ms,
            audible: now,
        }
    })
}

/// One remote stream's "its device authenticated" (w2-bot-review I-C1), so its reader does not ask the call's transform
/// (whose lock the SFrame encrypt and decrypt path takes) for every decoded 10 ms frame: asked per loud frame only until
/// the answer is yes, and again at each 100 ms level window.
#[derive(Default)]
struct VerifiedCache {
    known: bool,
}

impl VerifiedCache {
    fn get(&mut self, ask: impl FnOnce() -> bool) -> bool {
        if !self.known {
            self.known = ask();
        }
        self.known
    }

    fn refresh(&mut self, ask: impl FnOnce() -> bool) -> bool {
        self.known = ask();
        self.known
    }
}

/// The newest frame of one video stream, as BGRA rows: a remote stream's decoded frame, or this device's own as sent
/// ([`LocalVideos`]). Its `Debug` says its size and counter only, and it has no `PartialEq`: pixels (this device's own
/// screen among them) never reach a log or a test's output.
#[derive(Clone)]
pub struct RemoteFrame {
    pub width: u32,
    pub height: u32,
    /// The pixels as BGRA rows (libyuv's `ARGB`, stored little-endian), the order gpui draws: the stage swaps nothing.
    pub bgra: Arc<Vec<u8>>,
    /// Frames decoded on this stream so far.
    pub frames: u64,
    /// The stream's own frame height, what a tile's stat says: `height` for a remote frame; for a self-view frame, which
    /// is the sent frame at its own size, the same height.
    pub stream_height: u32,
}

impl std::fmt::Debug for RemoteFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("frames", &self.frames)
            .field("stream_height", &self.stream_height)
            .field("bytes", &self.bgra.len())
            .finish()
    }
}

/// One remote video stream: its device (hex) and slot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamKey {
    pub device: String,
    pub kind: ShareKind,
}

/// What libwebrtc's receive stream of one remote video has counted since it was created ([`Call::received_video`]). A
/// rebuilt stream counts from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceivedVideo {
    /// Key frames it asked for (PLIs).
    pub plis: u32,
    /// Frames it decoded.
    pub decoded: u32,
}

/// Every verified remote video stream's newest frame.
pub type RemoteVideos = BTreeMap<StreamKey, RemoteFrame>;

/// The devices (hex) whose screen share carries sound now: a verified screen-audio stream of theirs is subscribed. A
/// remote screen without one shows the "no sound" mark (CallTile.tsx `silent`).
type ScreenSound = Arc<Mutex<BTreeSet<String>>>;

/// How long a republish of the microphone keeps trying while the SFU has not yet applied the regrant, and the pause
/// between tries.
const REPUBLISH_WAIT: Duration = Duration::from_secs(5);
const REPUBLISH_STEP: Duration = Duration::from_millis(100);

/// Waits until `granted` no longer holds, for at most [`REPUBLISH_WAIT`]; whether it ended.
async fn ends(granted: impl Fn() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + REPUBLISH_WAIT;
    while granted() {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(REPUBLISH_STEP).await;
    }
    true
}

/// Why a call's room ended on its own (session.ts `endCodeOf`): the caller ends the call ("lost", session.ts
/// `onRoomEnd` → `leave('lost')`), so the signalling never stays in a room this device is no longer in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomEnd {
    /// The room was deleted or closed: the call ended.
    CallEnded,
    /// This device was removed from the room (a voice takeover by a newer device, a kick, an AFK move).
    Removed,
    /// The connection was lost for good (the SDK's reconnects gave up), or any other reason.
    Disconnected,
}

impl RoomEnd {
    pub fn of(reason: DisconnectReason) -> RoomEnd {
        match reason {
            DisconnectReason::RoomDeleted | DisconnectReason::RoomClosed => RoomEnd::CallEnded,
            DisconnectReason::ParticipantRemoved => RoomEnd::Removed,
            _ => RoomEnd::Disconnected,
        }
    }

    /// The web's error code for it.
    pub fn code(self) -> &'static str {
        match self {
            RoomEnd::CallEnded => "E_CALL_ENDED",
            RoomEnd::Removed => "E_REMOVED",
            RoomEnd::Disconnected => "E_DISCONNECTED",
        }
    }
}

/// Says the room ended (`None`: its events stopped with no reason, a lost connection); the first end stands.
fn end_room(ended: &watch::Sender<Option<RoomEnd>>, why: Option<RoomEnd>) {
    let why = why.unwrap_or(RoomEnd::Disconnected);
    ended.send_if_modified(|e| {
        if e.is_some() {
            return false;
        }
        *e = Some(why);
        true
    });
}

/// stats.ts `RTT_MAX`: the most a ping says, in ms.
const RTT_MAX_MS: f64 = 60_000.0;

/// stats.ts `rttOf` over one peer connection's report: the current round-trip time of the pair in use (the transport's
/// selected pair, else a nominated pair that succeeded), in whole ms. `None` when no pair is in use or it was never
/// answered (no round trip measured yet).
pub fn rtt_ms_of(report: &[livekit::webrtc::stats::RtcStats]) -> Option<u32> {
    let p = &pair_in_use(report)?.candidate_pair;
    if p.responses_received == 0 && p.current_round_trip_time <= 0.0 {
        return None;
    }
    Some(
        (p.current_round_trip_time * 1000.0)
            .round()
            .clamp(0.0, RTT_MAX_MS) as u32,
    )
}

/// The candidate pair one peer connection's report says is in use: the transport's selected pair, else a nominated pair
/// that succeeded.
fn pair_in_use(
    report: &[livekit::webrtc::stats::RtcStats],
) -> Option<&livekit::webrtc::stats::CandidatePairStats> {
    use livekit::webrtc::stats::{IceCandidatePairState, RtcStats};
    let pairs = || {
        report.iter().filter_map(|s| match s {
            RtcStats::CandidatePair(p) => Some(p),
            _ => None,
        })
    };
    let selected = report.iter().find_map(|s| match s {
        RtcStats::Transport(t) if !t.transport.selected_candidate_pair_id.is_empty() => {
            Some(t.transport.selected_candidate_pair_id.as_str())
        }
        _ => None,
    });
    selected
        .and_then(|id| pairs().find(|p| p.rtc.id == id))
        .or_else(|| {
            pairs().find(|p| {
                p.candidate_pair.nominated
                    && p.candidate_pair.state == Some(IceCandidatePairState::Succeeded)
            })
        })
}

/// The transport protocol of a local candidate, as the stats spell it (`udp`, `tcp`); anything else is `Other`, so a
/// stats string is never echoed into a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkProtocol {
    Udp,
    Tcp,
    Other,
}

impl LinkProtocol {
    fn of(stats: &str) -> Self {
        if stats.eq_ignore_ascii_case("udp") {
            LinkProtocol::Udp
        } else if stats.eq_ignore_ascii_case("tcp") {
            LinkProtocol::Tcp
        } else {
            LinkProtocol::Other
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            LinkProtocol::Udp => "udp",
            LinkProtocol::Tcp => "tcp",
            LinkProtocol::Other => "?",
        }
    }
}

/// How one peer connection's media goes: the local candidate of the pair in use, by its type (host, srflx, prflx,
/// relay), its transport protocol and, for a relay, the protocol to the relay (udp, tcp, tls). It holds no address, no
/// port, no URL and no stats id, so it may be logged (the smooth-video plan's "No addresses in logs").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkPath {
    pub candidate: livekit::webrtc::stats::IceCandidateType,
    pub protocol: LinkProtocol,
    pub relay: Option<livekit::webrtc::stats::IceServerTransportProtocol>,
}

impl LinkPath {
    fn candidate_str(&self) -> &'static str {
        use livekit::webrtc::stats::IceCandidateType as T;
        match self.candidate {
            T::Host => "host",
            T::Srflx => "srflx",
            T::Prflx => "prflx",
            T::Relay => "relay",
        }
    }

    fn relay_str(&self) -> Option<&'static str> {
        use livekit::webrtc::stats::IceServerTransportProtocol as P;
        self.relay.map(|r| match r {
            P::Udp => "udp",
            P::Tcp => "tcp",
            P::Tls => "tls",
        })
    }

    /// The short form, `relay/tls` or `host/udp`: the candidate type, then the relay protocol for a relay and the
    /// transport protocol otherwise.
    pub fn summary(&self) -> String {
        let protocol = match self.relay_str() {
            Some(relay) if self.candidate == livekit::webrtc::stats::IceCandidateType::Relay => {
                relay
            }
            _ => self.protocol.as_str(),
        };
        format!("{}/{protocol}", self.candidate_str())
    }
}

impl std::fmt::Display for LinkPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "candidate={} proto={} relay={}",
            self.candidate_str(),
            self.protocol.as_str(),
            self.relay_str().unwrap_or("-")
        )
    }
}

/// The [`LinkPath`] of one peer connection's report: the local candidate of the pair in use. `None` with no pair in use,
/// or no local candidate (or candidate type) for it.
pub fn link_path_of(report: &[livekit::webrtc::stats::RtcStats]) -> Option<LinkPath> {
    use livekit::webrtc::stats::RtcStats;
    let local_id = pair_in_use(report)?
        .candidate_pair
        .local_candidate_id
        .as_str();
    let local = report.iter().find_map(|s| match s {
        RtcStats::LocalCandidate(c) if c.rtc.id == local_id => Some(&c.local_candidate),
        _ => None,
    })?;
    Some(LinkPath {
        candidate: local.candidate_type?,
        protocol: LinkProtocol::of(&local.protocol),
        relay: local.relay_protocol,
    })
}

/// The ping and the [`LinkPath`] of the connection a call's media goes by: the publisher's when it has a path, else the
/// subscriber's. Both are of one connection, so a path whose round trip is not measured yet has no ping. With no path at
/// all, the ping is the first one measured.
pub fn link_in_use(
    publisher: &[livekit::webrtc::stats::RtcStats],
    subscriber: &[livekit::webrtc::stats::RtcStats],
) -> (Option<u32>, Option<LinkPath>) {
    [publisher, subscriber]
        .into_iter()
        .find_map(|report| Some((rtt_ms_of(report), Some(link_path_of(report)?))))
        .unwrap_or_else(|| (rtt_ms_of(publisher).or_else(|| rtt_ms_of(subscriber)), None))
}

/// The log line of a connection's path: `call link: pc=<publisher|subscriber> candidate=<type> proto=<p> relay=<p|->`.
fn link_line(pc: &'static str, path: &LinkPath) -> String {
    format!("call link: pc={pc} {path}")
}

/// The path to log after a link read: `now` when it differs from the last one logged (which it becomes), else `None`.
/// A read with no path in use logs nothing and forgets nothing.
fn path_changed(last: &mut Option<LinkPath>, now: Option<LinkPath>) -> Option<LinkPath> {
    let now = now?;
    if *last == Some(now) {
        return None;
    }
    *last = Some(now);
    Some(now)
}

/// The last [`LinkPath`] logged for the publisher's and the subscriber's peer connection.
type LoggedPaths = Mutex<[Option<LinkPath>; 2]>;

/// A share's source, kept apart from its feeder so a new stream quality republishes the same source.
type SharedSource = Arc<Mutex<Option<Box<dyn CaptureSource>>>>;

/// Lets a share's source go now. A camera's close waits for its device, so not under the lock.
fn let_go(source: &SharedSource) {
    let source = source.lock().unwrap_or_else(|p| p.into_inner()).take();
    drop(source);
}

/// The ticket of the start `source` is of; one that nothing stops when it has none.
fn ticket_of(source: &SharedSource) -> StopTicket {
    let source = source.lock().unwrap_or_else(|p| p.into_inner());
    let ticket = source.as_ref().and_then(|s| s.ticket());
    ticket.unwrap_or_else(StopTicket::never)
}

/// What this device sends, for its own tile's self-view (session.ts `localCamera` / `localScreen`): each running share's
/// newest frame as sent (after the share's scaling), as BGRA rows. Its `frames` is the count the share has sent, so a
/// view's rate reads the sent rate. Never a received stream.
pub type LocalVideos = BTreeMap<ShareKind, RemoteFrame>;

/// The self-view's frame cap: at most this many sent frames a second are copied for the own tile.
pub const SELF_VIEW_FPS: u32 = 30;

/// One share's place in [`LocalVideos`]: live from its publish until its share stops ([`SelfViewTap::stop`]). A frame
/// is kept only while the tap is live, checked under the map's lock, so a stopped share never leaves a frame behind,
/// whatever its feeder was doing when it stopped.
#[derive(Clone)]
struct SelfViewTap {
    kind: ShareKind,
    videos: watch::Sender<LocalVideos>,
    live: Arc<AtomicBool>,
}

impl SelfViewTap {
    fn new(kind: ShareKind, videos: watch::Sender<LocalVideos>) -> Self {
        Self {
            kind,
            videos,
            live: Arc::new(AtomicBool::new(true)),
        }
    }

    /// The share stopped (unpublished, its source ended, the call's media ended): its frame goes. Only the first stop
    /// takes it, so the stop of a share that was replaced leaves the newer share's frame alone.
    fn stop(&self) {
        if self.live.swap(false, Ordering::AcqRel) {
            let kind = self.kind;
            self.videos.send_if_modified(|v| v.remove(&kind).is_some());
        }
    }
}

/// A feeder's side of its [`SelfViewTap`]: copies a sent frame at most [`SELF_VIEW_FPS`] times a second, at the sent
/// frame's own size (the stage stretches it, so a downscale would show), while a receiver of the map is alive (the
/// desktop holds one for the whole call, so in practice while the share runs). Never blocks: the copy is a libyuv
/// conversion of a frame already sent, and the map's lock is held only to swap one entry.
struct SelfView {
    tap: SelfViewTap,
    every: Duration,
    last: Option<std::time::Instant>,
    /// The buffer of the frame the newest one replaced: written again by the next frame once no viewer holds it any
    /// more, so a 4K share does not allocate ~33 MB a frame (final review I1).
    spare: Option<Arc<Vec<u8>>>,
    /// A frame too large to show was logged (once per share).
    warned: bool,
}

impl SelfView {
    fn new(tap: SelfViewTap) -> Self {
        Self {
            tap,
            every: Duration::from_micros(1_000_000 / u64::from(SELF_VIEW_FPS)),
            last: None,
            spare: None,
            warned: false,
        }
    }

    /// `i420` was just sent, the share's `frames`th frame. It is converted to BGRA at its own size (libyuv reads the
    /// sent one, never writes it), so what is sent is untouched: into the replaced frame's buffer when nobody holds that
    /// one any more (`Arc::try_unwrap`: a viewer's frame is never written), else into a new one.
    fn offer(&mut self, i420: &I420Buffer, frames: u64, now: std::time::Instant) {
        use livekit::webrtc::video_frame::VideoBuffer as _;
        use livekit::webrtc::video_frame::VideoFormatType;
        use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
        if !self.tap.live.load(Ordering::Acquire) || self.tap.videos.receiver_count() == 0 {
            return;
        }
        if self
            .last
            .is_some_and(|l| now.duration_since(l) < self.every)
        {
            return;
        }
        let (w, h) = (i420.width(), i420.height());
        if w == 0 || h == 0 || w > MAX_VIDEO_W || h > MAX_VIDEO_H {
            // Never expected (every share is sent within 4K: `send_bound`), so never silent: once per share, with no
            // size (a height is not logged).
            if !self.warned {
                log::warn!(
                    "dilla-media: a {:?} frame is over the own tile's cap: not on the own tile",
                    self.tap.kind
                );
                self.warned = true;
            }
            return;
        }
        let len = (w * h * 4) as usize;
        let mut bgra = match self.spare.take().map(Arc::try_unwrap) {
            Some(Ok(mut reused)) => {
                // Every byte is written below: a size change only grows or shrinks the buffer.
                reused.resize(len, 0);
                reused
            }
            _ => vec![0u8; len],
        };
        // libyuv's ARGB is B, G, R, A in memory: what gpui draws.
        i420.to_argb(VideoFormatType::ARGB, &mut bgra, w * 4, w as i32, h as i32);
        self.last = Some(now);
        let next = RemoteFrame {
            width: w,
            height: h,
            bgra: Arc::new(bgra),
            frames,
            stream_height: h,
        };
        let (kind, live) = (self.tap.kind, &self.tap.live);
        let mut replaced = None;
        self.tap.videos.send_if_modified(|v| {
            // Checked under the lock a stop takes too: a stop that came first wins.
            if !live.load(Ordering::Acquire) {
                return false;
            }
            replaced = v.insert(kind, next);
            true
        });
        self.spare = replaced.map(|f| f.bgra);
    }
}

/// A source on the own tile before it is published ("camera on takes forever", 2026-12-12): the camera shows to its
/// owner from its first frame, while the instance's sharing slot and the track's publish are still being asked for.
/// Nothing of it leaves the device: it feeds the self-view only. [`Call::publish_preview`] publishes the same source with
/// the same self-view (the own tile does not blink); dropped unpublished (the slot was refused, the share switched off),
/// it stops: its picture goes from the own tile and its source is let go.
pub struct Preview {
    /// The source, its self-view and the task that feeds it; taken by [`Call::publish_preview`].
    inner: Option<(SharedSource, SelfViewTap, JoinHandle<()>)>,
}

impl Preview {
    /// Feeds `source` to its place in `videos` on `runtime`.
    fn start(
        source: Box<dyn CaptureSource>,
        videos: watch::Sender<LocalVideos>,
        runtime: &tokio::runtime::Handle,
    ) -> Self {
        let kind = source.kind();
        let bound = Some(send_bound(kind, ShareOptions::default()));
        let tap = SelfViewTap::new(kind, videos);
        let source: SharedSource = Arc::new(Mutex::new(Some(source)));
        let task = runtime.spawn(preview(source.clone(), bound, SelfView::new(tap.clone())));
        Self {
            inner: Some((source, tap, task)),
        }
    }

    /// The kind of share it previews.
    pub fn kind(&self) -> Option<ShareKind> {
        self.inner.as_ref().map(|(_, tap, _)| tap.kind)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some((source, tap, task)) = self.inner.take() {
            task.abort();
            tap.stop();
            let_go(&source);
        }
    }
}

/// A [`Preview`]'s feeder: the source's frames on the own tile as they arrive, at most [`SELF_VIEW_FPS`] a second, at
/// the size they will be sent at. A source that ends takes its picture away.
async fn preview(source: SharedSource, bound: Option<(u32, u32)>, mut view: SelfView) {
    let fps = source
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map_or(SELF_VIEW_FPS, |s| s.fps())
        .clamp(1, SELF_VIEW_FPS);
    let mut frames = 0u64;
    let stop = crate::pacing::paced(&source, fps, |out| {
        if let crate::pacing::Out::Frame(frame) = out
            && let Some(i420) = to_i420(&frame, fit(frame.width, frame.height, bound))
        {
            frames += 1;
            view.offer(&i420, frames, std::time::Instant::now());
        }
    })
    .await;
    if stop == crate::pacing::Stop::Ended {
        view.tap.stop();
    }
}

/// The call's local shares, by kind: shared with their feeders, so a source that ends takes its own share away.
type Shares = Arc<Mutex<HashMap<ShareKind, LocalShare>>>;

/// Takes this device's camera, screen share and application sound out of the room. After a full reconnect the SDK
/// publishes each of them again under a new id, so the id is asked of the track when it goes, never kept.
#[derive(Clone)]
struct TakeOut {
    participant: LocalParticipant,
    taken: Taken,
}

/// The tracks that were taken out for good, by their id in this process, which a republish keeps.
type Taken = Arc<Mutex<HashSet<String>>>;

impl TakeOut {
    /// For good: when the SDK is just publishing `track` again, it goes as soon as that is done ([`republished`]).
    async fn take_out(&self, track: LocalTrack) {
        let taken = &self.taken;
        taken
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(track.rtc_track().id());
        if let Err(e) = self.participant.unpublish_track(&track.sid()).await {
            log::warn!("dilla-media: unpublish ({})", room_code(&e));
        }
    }
}

/// The SDK published `track` again: one that was taken out meanwhile goes again.
async fn republished(taken: &Taken, participant: &LocalParticipant, track: &LocalTrack) {
    let gone = taken
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&track.rtc_track().id());
    if gone && let Err(e) = participant.unpublish_track(&track.sid()).await {
        log::warn!("dilla-media: unpublish again ({})", room_code(&e));
    }
}

/// What a feeder does when its source ends or its share is stopped: unpublishes its track (a viewer's tile goes), takes
/// its share out of the call (unless a newer share of the kind replaced it) and tells the call's owner of an end
/// ([`report_end`]).
struct EndOfShare {
    room: TakeOut,
    shares: Shares,
    track: LocalTrack,
    ticket: StopTicket,
    ended: mpsc::UnboundedSender<ShareKind>,
}

impl EndOfShare {
    async fn end(self, kind: ShareKind) {
        {
            let mut shares = self.shares.lock().unwrap_or_else(|p| p.into_inner());
            let sid = self.track.sid();
            if shares.get(&kind).is_some_and(|s| s.track.sid() == sid) {
                shares.remove(&kind);
            }
        }
        self.room.take_out(self.track).await;
        report_end(&self.ended, &self.ticket, kind);
    }
}

/// Tells the call's owner that a stream ended by itself. A stopped one is not told: the stop that was pressed is on its way
/// to the owner, and a report beside it could be taken for the end of the next start.
fn report_end<T>(ended: &mpsc::UnboundedSender<T>, ticket: &StopTicket, what: T) {
    if !ticket.stopped() {
        let _ = ended.send(what);
    }
}

/// Takes a share whose track is up into the call and starts its feeder (`start`), unless it was stopped while it was
/// published: then false, and nothing started. Both under the shares' lock, so a feeder that ends at once finds its share.
fn start_share(
    shares: &Shares,
    kind: ShareKind,
    ticket: &StopTicket,
    start: impl FnOnce() -> LocalShare,
) -> bool {
    let mut shares = shares.lock().unwrap_or_else(|p| p.into_inner());
    if ticket.stopped() {
        return false;
    }
    let replaced = shares.insert(kind, start());
    drop(shares);
    drop(replaced);
    true
}

/// `publishing` to its end. From a stop's press on the share's picture is off the own tile, however long that takes.
async fn shown_until_stopped<F: Future>(
    publishing: F,
    tap: &SelfViewTap,
    ticket: &StopTicket,
) -> F::Output {
    let mut publishing = std::pin::pin!(publishing);
    tokio::select! {
        biased;
        published = &mut publishing => return published,
        () = ticket.pressed() => tap.stop(),
    }
    publishing.await
}

#[cfg(feature = "app-audio")]
/// The application sound being published (the screen-audio slot).
struct LocalAppAudio {
    track: LocalTrack,
    feeder: JoinHandle<()>,
    /// Dropping it stops the capture.
    _capture: crate::app_audio::AppCapture,
}

/// One read of the link (stats.ts `countersOf` over both peer connections): the ping, the path, and the byte counter of
/// each RTP stream sent and received, by stream id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkRead {
    pub rtt_ms: Option<u32>,
    /// `None` while no candidate pair is in use.
    pub path: Option<LinkPath>,
    pub sent: HashMap<String, u64>,
    pub received: HashMap<String, u64>,
    /// The packets received and lost (cumulative) of each inbound RTP stream, by stream id.
    pub inbound_packets: HashMap<String, (u64, i64)>,
    /// The largest `fractionLost` (0..1) any remote report gives of what this device sends (stats.ts `connectionOf`).
    pub remote_fraction_lost: Option<f64>,
}

impl LinkRead {
    /// The counters of the publisher's and the subscriber's reports (an inbound stream listed in both counts once).
    pub fn of(
        publisher: &[livekit::webrtc::stats::RtcStats],
        subscriber: &[livekit::webrtc::stats::RtcStats],
    ) -> LinkRead {
        use livekit::webrtc::stats::RtcStats;
        let (rtt_ms, path) = link_in_use(publisher, subscriber);
        let mut read = LinkRead {
            rtt_ms,
            path,
            ..LinkRead::default()
        };
        for s in publisher.iter().chain(subscriber) {
            match s {
                RtcStats::OutboundRtp(o) => {
                    read.sent.insert(o.rtc.id.clone(), o.sent.bytes_sent);
                }
                RtcStats::InboundRtp(i) => {
                    read.received
                        .entry(i.rtc.id.clone())
                        .or_insert(i.inbound.bytes_received);
                    read.inbound_packets
                        .entry(i.rtc.id.clone())
                        .or_insert((i.received.packets_received, i.received.packets_lost));
                }
                RtcStats::RemoteInboundRtp(r) => {
                    let f = r.remote_inbound.fraction_lost;
                    read.remote_fraction_lost =
                        Some(read.remote_fraction_lost.map_or(f, |m| m.max(f)));
                }
                _ => {}
            }
        }
        read
    }

    /// stats.ts `linkSample`'s rates: what was sent and received since `before`, `ms` earlier, in whole kb/s. Only the
    /// streams in both reads count (one that appeared or ended adds nothing), and a counter that went down counts from 0.
    pub fn rate_since(&self, before: &LinkRead, ms: f64) -> Option<(u32, u32)> {
        if ms <= 0.0 {
            return None;
        }
        let delta = |now: &HashMap<String, u64>, was: &HashMap<String, u64>| -> u64 {
            now.iter()
                .filter_map(|(id, n)| was.get(id).map(|w| if n >= w { n - w } else { *n }))
                .sum()
        };
        let kbps = |bytes: u64| ((bytes as f64) * 8.0 / ms).round() as u32;
        Some((
            kbps(delta(&self.sent, &before.sent)),
            kbps(delta(&self.received, &before.received)),
        ))
    }

    /// stats.ts `linkSample`'s `lossPct`: the larger of the remote report's worst `fractionLost` and the worst inbound
    /// stream's lost share of the packets since `before`, in percent to one decimal. Only the streams in both reads
    /// count, and one whose counters went down (a restart) is skipped.
    pub fn loss_since(&self, before: &LinkRead) -> f32 {
        let remote = self.remote_fraction_lost.map_or(0.0, |f| f * 100.0);
        let inbound = self
            .inbound_packets
            .iter()
            .filter_map(|(id, (recv, lost))| {
                let (was_recv, was_lost) = before.inbound_packets.get(id)?;
                if recv < was_recv || lost < was_lost {
                    return None;
                }
                let lost = (lost - was_lost) as f64;
                let total = (recv - was_recv) as f64 + lost;
                (total > 0.0).then(|| lost / total * 100.0)
            })
            .fold(0.0, f64::max);
        ((remote.max(inbound) * 10.0).round() / 10.0) as f32
    }
}

/// A local share being published.
struct LocalShare {
    track: LocalTrack,
    feeder: JoinHandle<()>,
    sent: Arc<std::sync::atomic::AtomicU64>,
    source: SharedSource,
    /// Its frames on the own tile.
    self_view: SelfViewTap,
    /// Its last sent picture, for the next feeder after a quality change.
    resend: SharedResend,
}

/// The largest frame a share of `kind` is sent at: a screen share's chosen quality, never above what a tile shows
/// ([`MAX_VIDEO_W`] x [`MAX_VIDEO_H`]: the self-view and every viewer drop a larger frame). `source` and a camera are
/// sent at their own size up to that, so a Retina or 5K screen at `source` is scaled down to fit 4K, keeping its
/// aspect.
pub fn send_bound(kind: ShareKind, quality: ShareOptions) -> (u32, u32) {
    let chosen = match kind {
        ShareKind::Screen => quality.resolution.frame(),
        ShareKind::Camera => None,
    };
    within_4k(chosen)
}

/// A chosen bound fitted inside 4K by [`fit`], keeping its aspect (a bound over 4K on one axis only shrinks on both,
/// so a source fitted to it keeps the shape the quality names); no bound is 4K itself.
fn within_4k(chosen: Option<(u32, u32)>) -> (u32, u32) {
    chosen.map_or((MAX_VIDEO_W, MAX_VIDEO_H), |(w, h)| {
        fit(w, h, Some((MAX_VIDEO_W, MAX_VIDEO_H)))
    })
}

/// The size a `width` x `height` source is sent at under `bound` (`None`: as it is): scaled down to fit, keeping its
/// aspect, never up; even sides (I420's chroma), at least 16 x 16.
pub fn fit(width: u32, height: u32, bound: Option<(u32, u32)>) -> (u32, u32) {
    let (w, h) = (width.max(1), height.max(1));
    let scale = bound.map_or(1.0, |(bw, bh)| {
        (f64::from(bw) / f64::from(w))
            .min(f64::from(bh) / f64::from(h))
            .min(1.0)
    });
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(16) & !1;
    (side(w), side(h))
}

/// A screen share's lower simulcast layer: its shorter side at most this many pixels (720p).
pub const SHARE_LOW_SIDE: u32 = 720;
/// The lower layer's frame rate at most.
pub const SHARE_LOW_FPS: u32 = 15;
/// The lower layer's bitrate at most, in b/s (and never over half the top layer's).
pub const SHARE_LOW_BPS: u64 = 1_200_000;

/// What a share of `kind` sent at `size` (after [`send_bound`]) is published with (smooth-video plan, "Publish
/// defaults"):
/// - VP8 always: dilla-sframe/1 has prefix rules for VP8, VP9 and H.264 only, whatever the SFU offers (a sender with
///   another codec sends nothing: transform.rs `unsupportedCodec`);
/// - the top layer at `quality`'s frame rate and at `min(estimate, cap_bps)` ([`ShareOptions::bitrate_bps`]), `cap_bps`
///   being the instance's share cap from the calls response;
/// - a screen share simulcast, with one lower layer ([`share_lower_layer`]) a congested viewer is moved to instead of
///   freezing; a camera stays one layer;
/// - under pressure a camera keeps its frame rate and a screen share balances frame rate and resolution (LiveKit's
///   default for a screen share keeps the resolution and drops to a few fps).
fn share_publish_options(
    kind: ShareKind,
    quality: ShareOptions,
    size: (u32, u32),
    cap_bps: Option<u64>,
) -> TrackPublishOptions {
    use livekit::options::{DegradationPreference, VideoCodec, VideoEncoding};
    let max_bitrate = quality.bitrate_bps(cap_bps);
    let (source, simulcast_layers, degradation) = match kind {
        ShareKind::Camera => (
            TrackSource::Camera,
            None,
            DegradationPreference::MaintainFramerate,
        ),
        ShareKind::Screen => (
            TrackSource::Screenshare,
            Some(vec![share_lower_layer(size, quality.fps, max_bitrate)]),
            DegradationPreference::Balanced,
        ),
    };
    TrackPublishOptions {
        source,
        video_codec: VideoCodec::VP8,
        video_encoding: Some(VideoEncoding {
            max_bitrate,
            max_framerate: f64::from(quality.fps),
        }),
        simulcast: simulcast_layers.is_some(),
        simulcast_layers,
        degradation_preference: Some(degradation),
        red: false,
        dtx: false,
        preconnect_buffer: false,
        ..Default::default()
    }
}

/// A screen share's lower layer under a top layer of `size` at `fps` and `top_bps`: its shorter side
/// [`SHARE_LOW_SIDE`] (half the top's when that is no larger), at most [`SHARE_LOW_FPS`], and at most [`SHARE_LOW_BPS`]
/// and half the top's bitrate. LiveKit adds it under the top layer when the larger side is at least 480 pixels.
fn share_lower_layer(size: (u32, u32), fps: u32, top_bps: u64) -> livekit::options::VideoPreset {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let short = w.min(h);
    let low_short = if short > SHARE_LOW_SIDE {
        SHARE_LOW_SIDE
    } else {
        (short / 2).max(1)
    };
    let scale = |v: u32| (u64::from(v) * u64::from(low_short) / u64::from(short)) as u32;
    let (lw, lh) = if w <= h {
        (low_short, scale(h))
    } else {
        (scale(w), low_short)
    };
    livekit::options::VideoPreset::new(
        lw,
        lh,
        SHARE_LOW_BPS.min(top_bps / 2),
        f64::from(fps.min(SHARE_LOW_FPS)),
    )
}

/// What every call's room subscribes with: every track, adaptive stream (the SFU picks each viewer's layer by the link it
/// has) and dynacast (a layer no viewer takes is not encoded).
fn subscribe_settings(options: &mut RoomOptions) {
    options.auto_subscribe = true;
    options.adaptive_stream = true;
    options.dynacast = true;
}

/// The quality a newly subscribed video first asks for: the top layer of a simulcast one. The Rust SDK reports no
/// viewport, and with adaptive stream the SFU starts a viewer on the LOW layer until one is reported; it still lowers the
/// layer when the viewer's link cannot carry it. A one-layer video has nothing to ask.
fn first_quality(simulcasted: bool) -> Option<livekit::track::VideoQuality> {
    simulcasted.then_some(livekit::track::VideoQuality::High)
}

/// Converts one captured frame to I420 at `size` (libyuv converts it at its own size and scales it after when that
/// differs: for a 4K screen sent at 1080p about 1.4 ms a frame in a release build, against 4.1 ms for halving in plain
/// Rust first, smooth video Task 4 I2); `None` for a frame whose bytes do not cover what it says.
pub fn to_i420(frame: &Frame, size: (u32, u32)) -> Option<I420Buffer> {
    if !frame.is_whole() {
        return None;
    }
    use livekit::webrtc::video_frame::VideoBuffer as _;
    let mut i420 = convert(frame);
    if (i420.width(), i420.height()) == size {
        return Some(i420);
    }
    Some(i420.scale(size.0 as i32, size.1 as i32))
}

/// One whole captured frame in I420 at its own size.
fn convert(frame: &Frame) -> I420Buffer {
    let (w, h) = (frame.width, frame.height);
    let mut i420 = I420Buffer::new(w, h);
    let (sy, su, sv) = i420.strides();
    let (y, u, v) = i420.data_mut();
    match frame.format {
        // libyuv's ABGR is R, G, B, A in memory: RGBA rows as they are.
        PixelFormat::Rgba => yuv_helper::abgr_to_i420(
            &frame.data,
            frame.stride,
            y,
            sy,
            u,
            su,
            v,
            sv,
            w as i32,
            h as i32,
        ),
        // libyuv's ARGB is B, G, R, A in memory: the desktop capturer's frames.
        PixelFormat::Bgra => yuv_helper::argb_to_i420(
            &frame.data,
            frame.stride,
            y,
            sy,
            u,
            su,
            v,
            sv,
            w as i32,
            h as i32,
        ),
        PixelFormat::I420 => {
            let (w, h) = (w as usize, h as usize);
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let (sy, su, sv) = (sy as usize, su as usize, sv as usize);
            let stride = frame.stride as usize;
            let (u0, v0) = (stride * h, stride * h + cw * ch);
            for r in 0..h {
                y[r * sy..r * sy + w].copy_from_slice(&frame.data[r * stride..r * stride + w]);
            }
            for r in 0..ch {
                u[r * su..r * su + cw].copy_from_slice(&frame.data[u0 + r * cw..u0 + r * cw + cw]);
                v[r * sv..r * sv + cw].copy_from_slice(&frame.data[v0 + r * cw..v0 + r * cw + cw]);
            }
        }
    }
    i420
}

/// The last buffer a feeder sent, kept for a source that sends a frame only when it changes
/// ([`CaptureSource::repeats_when_idle`]): an idle tick sends it again. It is libwebrtc's reference-counted buffer at the
/// sent size, so a repeat costs no copy and no conversion, only the encoder's work on an unchanged picture.
#[derive(Default)]
struct Resend(Option<I420Buffer>);

impl Resend {
    /// `buffer` was just sent; it is kept only for a source that `repeats`.
    fn sent(&mut self, buffer: I420Buffer, repeats: bool) {
        self.0 = repeats.then_some(buffer);
    }

    /// What an idle tick sends again: the last buffer, for a source that `repeats`.
    fn idle(&self, repeats: bool) -> Option<&I420Buffer> {
        self.0.as_ref().filter(|_| repeats)
    }
}

/// A share's [`Resend`], kept by its [`LocalShare`] so that a quality change (a new track, a new feeder) starts from the
/// last picture instead of nothing: KWin sends no frame while the share stands still.
type SharedResend = Arc<Mutex<Resend>>;

/// A new feeder's first picture (re-review N1): for a source that `repeats`, the share's last sent buffer, scaled to
/// fit the new `bound` when it does not already (libyuv on the small sent buffer, never the full-size frame), sent once
/// through `send` and kept for the repeats. False when there is none.
fn first_picture(
    shared: &SharedResend,
    bound: Option<(u32, u32)>,
    repeats: bool,
    send: impl FnOnce(&I420Buffer),
) -> bool {
    use livekit::webrtc::video_frame::VideoBuffer as _;
    let mut resend = shared.lock().unwrap_or_else(|p| p.into_inner());
    if !repeats {
        resend.0 = None;
        return false;
    }
    let Some(last) = resend.0.as_mut() else {
        return false;
    };
    let size = fit(last.width(), last.height(), bound);
    if size != (last.width(), last.height()) {
        *last = last.scale(size.0 as i32, size.1 as i32);
    }
    send(last);
    true
}

/// A share's feeder: hands the encoder the source's frames ([`send_frames`]). The end of the source, or of the share by its
/// stop, ends the track: the source is let go at once and `end` does the rest.
async fn feed(
    source: SharedSource,
    rtc: NativeVideoSource,
    pace: (Option<(u32, u32)>, u32),
    sent: Arc<std::sync::atomic::AtomicU64>,
    end: EndOfShare,
    (self_view, resend): (SelfView, SharedResend),
) {
    let Some(kind) = source
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|s| s.kind())
    else {
        return;
    };
    let tap = self_view.tap.clone();
    let hand = move |buffer: &I420Buffer| {
        rtc.capture_frame(&VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: 0,
            frame_metadata: None,
            buffer,
        });
        sent.fetch_add(1, Ordering::Relaxed) + 1
    };
    let stop = send_frames(&source, pace, &end.ticket, hand, (self_view, resend)).await;
    if stop == crate::pacing::Stop::Ended {
        // The screen, window or camera is let go at once, then the track ends.
        let_go(&source);
        tap.stop();
        end.end(kind).await;
    }
}

/// Hands `hand` (it answers how many it has had) each of the source's frames as it arrives, at most `fps` a second, sized
/// under `bound` (a window that changes its size goes on at its new size), until the source ends or `ticket` is stopped.
/// `hand` is not called after the stop's press: not with a new frame, nor the one in hand, nor the last one again.
async fn send_frames(
    source: &SharedSource,
    (bound, fps): (Option<(u32, u32)>, u32),
    ticket: &StopTicket,
    hand: impl Fn(&I420Buffer) -> u64,
    (mut self_view, resend): (SelfView, SharedResend),
) -> crate::pacing::Stop {
    let Some((kind, repeats)) = source
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|s| (s.kind(), s.repeats_when_idle()))
    else {
        return crate::pacing::Stop::Gone;
    };
    // Every picture goes this way, and the stop is looked at last.
    let send = |buffer: &I420Buffer| (!ticket.stopped()).then(|| hand(buffer));
    // After a quality change: the last picture at once, so a still share is not blank on its new track.
    first_picture(&resend, bound, repeats, |last| {
        send(last);
    });
    // Each frame as it arrives, at most `fps` a second (`crate::pacing`): the source's clock is the share's only one.
    let sending = crate::pacing::paced(source, fps, |out| match out {
        crate::pacing::Out::Frame(frame) => {
            let size = fit(frame.width, frame.height, bound);
            let Some(i420) = to_i420(&frame, size) else {
                log::warn!("dilla-media: a malformed {kind:?} frame dropped");
                return;
            };
            let Some(frames) = send(&i420) else {
                return;
            };
            self_view.offer(&i420, frames, std::time::Instant::now());
            resend
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .sent(i420, repeats);
        }
        // A source that sends only changes (KWin's) keeps the share's rate with its last picture: at most one repeat
        // per interval, so never above the share's frame rate.
        crate::pacing::Out::Repeat => {
            let resend = resend.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(last) = resend.idle(repeats) {
                send(last);
            }
        }
    });
    tokio::select! {
        biased;
        () = ticket.pressed() => crate::pacing::Stop::Ended,
        stop = sending => stop,
    }
}

pub struct Call {
    /// The room until it is closed: `leave` takes and closes it, or `Drop` hands it to `runtime` to close. livekit's
    /// `Room` has no `Drop` of its own, so a room that is never closed keeps its engine, its PeerConnection and every
    /// transceiver's frame transformer for the life of the process.
    room: Option<Room>,
    /// The runtime the call joined on, where a dropped call's room is closed.
    runtime: tokio::runtime::Handle,
    /// Where that close is registered, for the runtime's owner to await.
    room_closes: RoomCloses,
    router: Arc<Router>,
    media: Arc<CallMedia>,
    /// The source the microphone's feeder writes to: a revoked and regranted microphone is published again as a new
    /// track on the same source ([`Call::republish_microphone`]). The track itself is with the `switch`.
    local: Option<NativeAudioSource>,
    capture: Option<Arc<capture::Mic>>,
    /// The audio processing the device microphone and the speaker share ([`Call::set_apm_flags`]).
    apm: Apm,
    /// The microphone feeder's input stage settings ([`Call::set_input`]).
    input: watch::Sender<InputConfig>,
    /// Tells the feeder that the capture switched ([`MicSwitch`]).
    restart: Arc<AtomicBool>,
    speaker: Option<Arc<Speaker>>,
    events_tx: mpsc::UnboundedSender<MediaEvent>,
    events: Mutex<Option<mpsc::UnboundedReceiver<MediaEvent>>>,
    levels: watch::Receiver<RemoteLevels>,
    /// The remote devices whose speaking ring is lit ([`Call::remote_speaking`]).
    speaking: watch::Receiver<BTreeSet<String>>,
    /// The identities of the room's remote participants, verified or not (session.ts `remotes()`).
    remotes: watch::Receiver<Vec<String>>,
    tails: Tails,
    screen_sound: ScreenSound,
    switch: MuteSwitch,
    videos: watch::Receiver<RemoteVideos>,
    /// What this device sends, for its own tile ([`Call::local_videos`]).
    local_videos: watch::Sender<LocalVideos>,
    /// The level of what the microphone sends ([`Call::local_audio_level`]).
    local_level: watch::Sender<f32>,
    /// This device's own speaking ring ([`Call::local_speaking`]).
    local_speaking: watch::Sender<bool>,
    shares: Shares,
    taken: Taken,
    #[cfg(feature = "app-audio")]
    app_audio: Arc<Mutex<Option<LocalAppAudio>>>,
    #[cfg(feature = "app-audio")]
    app_audio_ended: mpsc::UnboundedSender<()>,
    #[cfg(feature = "app-audio")]
    app_audio_ended_rx: Mutex<Option<mpsc::UnboundedReceiver<()>>>,
    shares_ended: mpsc::UnboundedSender<ShareKind>,
    shares_ended_rx: Mutex<Option<mpsc::UnboundedReceiver<ShareKind>>>,
    ended: watch::Receiver<Option<RoomEnd>>,
    /// The connection paths last logged ([`Call::link`]).
    logged_paths: LoggedPaths,
    /// [`CallOptions::share_cap_bps`].
    share_cap_bps: Option<u64>,
    tasks: Vec<JoinHandle<()>>,
}

/// A microphone's frames on their way to the feeder: a device's, with their voice probability, or an application's.
enum MicFrames {
    Device(mpsc::Receiver<MicFrame>),
    Pcm(mpsc::Receiver<Vec<i16>>),
}

/// The join's microphone once its device (if any) is open.
enum PreparedMic {
    None,
    Device(capture::Mic),
    Pcm {
        frames: mpsc::Receiver<Vec<i16>>,
        noise: NoiseMode,
    },
}

/// Ends a call's media when dropped while armed (a failed or cancelled join).
struct EndOnDrop {
    router: Arc<Router>,
    media: Arc<CallMedia>,
    switch: MuteSwitch,
    armed: bool,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.router.end(&self.media);
            self.switch.detach();
        }
    }
}

/// A participant identity as protocol/05 reads it: exactly 32 lowercase hex digits.
pub fn device_of(identity: &str) -> Option<[u8; 16]> {
    if identity.len() != 32
        || !identity
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&identity[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A publication's slot from its LiveKit source; `Unknown` is refused.
pub fn slot_of(source: TrackSource) -> Option<Slot> {
    match source {
        TrackSource::Microphone => Some(Slot::Microphone),
        TrackSource::Camera => Some(Slot::Camera),
        TrackSource::Screenshare => Some(Slot::ScreenVideo),
        TrackSource::ScreenshareAudio => Some(Slot::ScreenAudio),
        TrackSource::Unknown => None,
    }
}

impl Call {
    /// Joins with the default options: the system microphone with standard noise suppression,
    /// played through the speakers.
    pub async fn join(token: LiveKitToken, keys: Arc<dyn EpochKeys>) -> Result<Call, MediaError> {
        Self::join_with(token, keys, CallOptions::default()).await
    }

    pub async fn join_with(
        token: LiveKitToken,
        keys: Arc<dyn EpochKeys>,
        options: CallOptions,
    ) -> Result<Call, MediaError> {
        Self::join_on(token, keys, options, devices::system()).await
    }

    /// As [`join_with`](Call::join_with) on another audio host (a fake one in tests).
    pub async fn join_on(
        token: LiveKitToken,
        keys: Arc<dyn EpochKeys>,
        options: CallOptions,
        host: Arc<dyn AudioHost>,
    ) -> Result<Call, MediaError> {
        let router = Router::get()?;
        let media = CallMedia::new();
        router.begin(media.clone())?;
        // Ends the call's media on every way out but success, a dropped (cancelled) join future
        // included: the router is free again, the keys are dropped and the switch lets go of the speaker.
        let mut guard = EndOnDrop {
            router: router.clone(),
            media: media.clone(),
            switch: options.switch.clone(),
            armed: true,
        };
        let call = Self::connect(token, keys, options, host, router, media).await?;
        guard.armed = false;
        Ok(call)
    }

    async fn connect(
        token: LiveKitToken,
        keys: Arc<dyn EpochKeys>,
        options: CallOptions,
        host: Arc<dyn AudioHost>,
        router: Arc<Router>,
        media: Arc<CallMedia>,
    ) -> Result<Call, MediaError> {
        let (epoch_tx, mut epoch_rx) = watch::channel::<Option<u64>>(None);
        {
            // Weak: the registration never keeps an ended call's keys alive, and it is dropped
            // (answers false) once the call has ended.
            let media = Arc::downgrade(&media);
            keys.on_epoch_while(Box::new(move |epoch, base_key, roster, own_leaf| {
                let Some(media) = media.upgrade() else {
                    return false;
                };
                match media.install_epoch(epoch, base_key, &roster, own_leaf) {
                    Ok(()) => {
                        let _ = epoch_tx.send(Some(epoch));
                        true
                    }
                    Err(MediaError::Closed) => false,
                    Err(e) => {
                        log::warn!("dilla-media: epoch {epoch} not installed ({})", e.code());
                        true
                    }
                }
            }));
        }
        let got_key = tokio::time::timeout(options.key_timeout, epoch_rx.wait_for(Option::is_some))
            .await
            .is_ok_and(|r| r.is_ok());
        if !got_key {
            return Err(MediaError::NoEpoch);
        }

        let mut room_options = RoomOptions::default();
        // The publication must be flagged encrypted (a browser drops a NONE-flagged one whole). With
        // the dilla hook installed LiveKit attaches no FrameCryptor and no packet trailer
        // (core/vendor/webrtc-sys, DILLA PATCH), so this key provider is never used. The deprecated
        // `e2ee` field, because `encryption` also encrypts the data channel, which dilla does not.
        #[allow(deprecated)]
        {
            room_options.e2ee = Some(E2eeOptions {
                encryption_type: EncryptionType::Custom,
                key_provider: KeyProvider::new(KeyProviderOptions::default()),
            });
        }
        subscribe_settings(&mut room_options);
        room_options.rtc_config.ice_servers = token.ice_servers.clone();

        let apm = Apm::default();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        // The speaker first: it gives the microphone's echo canceller its reference. It opens the saved output; one
        // that cannot be opened gives way to the system default with a notice. No output device does not fail the
        // join (beta.5 joined and played nowhere): the speaker waits for one, and the person can still talk and be
        // heard.
        let speaker = if options.playout {
            Some(Arc::new(Speaker::open_waiting(
                host.clone(),
                apm.clone(),
                Some(events_tx.clone()),
                options.speaker.map(DeviceId),
            )?))
        } else {
            None
        };
        if let Some(speaker) = &speaker {
            options.switch.attach_speaker(speaker.sink());
        }

        // A device microphone opens before the room is entered: one that is not there (or refused) fails the join
        // before this device was ever in the room, so a listen-only join that follows is its only presence there (a
        // room left at once would read as this device leaving the call).
        let mic = match options.mic {
            Mic::Device { id, noise } => PreparedMic::Device(capture::Mic::open_with(
                CaptureConfig {
                    host: host.clone(),
                    apm: apm.clone(),
                    model: Arc::new(embedded_model),
                    flags: options.apm_flags,
                },
                id.map(DeviceId),
                noise,
            )?),
            Mic::Pcm { frames, noise } => PreparedMic::Pcm { frames, noise },
            Mic::None => PreparedMic::None,
        };

        // dillad's rooms are `wss://`: the signalling socket's rustls needs a process provider (src/tls.rs).
        crate::tls::ensure_provider();
        let (room, events) = Room::connect(&token.url, &token.token, room_options)
            .await
            .map_err(|e| {
                // A kind only: neither the room URL nor the token goes into a log.
                log::warn!("dilla-media: the room did not connect: {}", room_code(&e));
                MediaError::Room(e.to_string())
            })?;

        let (levels_tx, levels) = watch::channel(RemoteLevels::new());
        // The room's remotes in the order they joined (livekit-client's `remoteParticipants` is a Map in that order).
        let (remotes_tx, remotes) = watch::channel({
            let mut present: Vec<_> = room.remote_participants().into_values().collect();
            present.sort_by_key(|p| p.joined_at());
            present
                .iter()
                .map(|p| p.identity().as_str().to_owned())
                .collect::<Vec<String>>()
        });
        let (videos_tx, videos) = watch::channel(RemoteVideos::new());
        let (shares_ended, shares_ended_rx) = mpsc::unbounded_channel();
        #[cfg(feature = "app-audio")]
        let (app_audio_ended, app_audio_ended_rx) = mpsc::unbounded_channel();
        let tails: Tails = Arc::default();
        let screen_sound: ScreenSound = Arc::default();
        let (ended_tx, ended) = watch::channel(None);
        let (speaking_tx, speaking) = watch::channel(BTreeSet::new());
        let taken = Taken::default();
        let mut tasks = Vec::new();
        // The rings follow what the speaker plays: without playout nothing plays, and nothing lights.
        if let Some(speaker) = &speaker {
            tasks.push(tokio::spawn(follow_rings(speaker.sink(), speaking_tx)));
        }
        tasks.push(tokio::spawn(remote_tracks(
            events,
            media.clone(),
            (levels_tx, videos_tx),
            (remotes_tx, taken.clone()),
            (tails.clone(), screen_sound.clone()),
            (speaker.as_ref().map(|s| s.sink()), options.switch.clone()),
            (ended_tx, events_tx.clone()),
        )));

        let mut call = Call {
            room: Some(room),
            runtime: tokio::runtime::Handle::current(),
            room_closes: options.room_closes,
            router,
            media,
            local: None,
            capture: None,
            apm,
            input: watch::Sender::new(options.input),
            restart: Arc::default(),
            speaker,
            events_tx,
            events: Mutex::new(Some(events_rx)),
            levels,
            speaking,
            remotes,
            tails,
            screen_sound,
            switch: options.switch,
            videos,
            local_videos: watch::Sender::new(LocalVideos::new()),
            local_level: watch::Sender::new(0.0),
            local_speaking: watch::Sender::new(false),
            shares: Shares::default(),
            taken,
            #[cfg(feature = "app-audio")]
            app_audio: Arc::default(),
            #[cfg(feature = "app-audio")]
            app_audio_ended,
            #[cfg(feature = "app-audio")]
            app_audio_ended_rx: Mutex::new(Some(app_audio_ended_rx)),
            shares_ended,
            shares_ended_rx: Mutex::new(Some(shares_ended_rx)),
            ended,
            logged_paths: LoggedPaths::default(),
            share_cap_bps: options.share_cap_bps,
            tasks: Vec::new(),
        };
        #[cfg(feature = "testing")]
        if let Some(hold) = options.publish_hold {
            hold.send_if_modified(|h| {
                let on = *h == PublishHold::On;
                if on {
                    *h = PublishHold::Reached;
                }
                on
            });
            let _ = hold.subscribe().wait_for(|h| *h == PublishHold::Off).await;
        }
        match call
            .publish_mic(mic, &mut tasks, options.mic_withheld)
            .await
        {
            Ok(()) => {
                call.tasks = tasks;
                Ok(call)
            }
            Err(e) => {
                call.tasks = tasks;
                let e = retry_safe(e, call.media.has_sealed());
                call.switch.let_go();
                call.leave().await;
                Err(e)
            }
        }
    }

    /// Publishes `track` as the microphone: its sender transformer is bound to the slot, and a muted call starts the
    /// track muted (silence: DTX, nothing with content). A mute or unmute made while it is published is on it when this
    /// returns ([`MuteSwitch`]).
    async fn publish_mic_track(&self, track: &LocalAudioTrack) -> Result<(), MediaError> {
        let track_id = track.rtc_track().id();
        self.media.expect_local(&track_id, Slot::Microphone);
        // A muted call: the track is muted (silence: DTX, nothing with content) before it is published.
        if self.switch.is_muted() {
            track.mute();
        }
        if let Err(e) = self
            .room()
            .local_participant()
            .publish_track(
                LocalTrack::Audio(track.clone()),
                TrackPublishOptions {
                    source: TrackSource::Microphone,
                    // protocol/05 "No plaintext path": no RED, no pre-connect buffer, no frame
                    // metadata. DTX on (as the web client's `MIC`): the silence of a closed gate, a mute or a
                    // released key leaves as zero-byte frames, which carry no content and no packet, plus sealed
                    // comfort-noise frames (about 5 a second); every frame with content is sealed as before.
                    // livekit 0.11 sends this choice as the deprecated `AddTrackRequest.disable_dtx`; newer protocols
                    // carry it in `audio_features` (`TF_NO_DTX`). At the next livekit bump check both directions:
                    // tests/call.rs `a_closed_gate_sends_no_audio_and_speech_resumes` (DTX on here) and
                    // tests/app_audio.rs `an_app_s_silence_is_sent_whole_without_dtx` (off for an application).
                    dtx: true,
                    red: false,
                    preconnect_buffer: false,
                    ..Default::default()
                },
            )
            .await
        {
            // A refused publish (a republish tried before the grant is back) leaves no expectation behind (T12).
            self.media.forget_local(&track_id);
            return Err(MediaError::Room(e.to_string()));
        }
        // The sender transformer was bound as it attached (expect_local); one that attached
        // otherwise is bound here, and a sender without one is a failure: its frames are dropped.
        match ffi::sender_handle_audio(&track.rtc_track()) {
            Some(handle) => match self.media.bind_local(handle, Slot::Microphone) {
                Ok(()) | Err(MediaError::AlreadyBound(_)) => {}
                Err(e) => return Err(e),
            },
            None => {
                return Err(MediaError::Room(
                    "the microphone has no sender transformer".into(),
                ));
            }
        }
        self.switch.attach_track(track.clone());
        Ok(())
    }

    async fn publish_mic(
        &mut self,
        mic: PreparedMic,
        tasks: &mut Vec<JoinHandle<()>>,
        withheld: bool,
    ) -> Result<(), MediaError> {
        let (track, feeder) = match mic {
            PreparedMic::None => return Ok(()),
            PreparedMic::Device(mut mic) => {
                let frames = mic
                    .take_frames()
                    .ok_or_else(|| MediaError::Audio("the microphone has no frames".into()))?;
                if let Some(mut events) = mic.take_events() {
                    let tx = self.events_tx.clone();
                    tasks.push(tokio::spawn(async move {
                        while let Some(e) = events.recv().await {
                            let _ = tx.send(e);
                        }
                    }));
                }
                self.capture = Some(Arc::new(mic));
                // The device chain has processed the frames (echo, gain, noise) and taken their voice probability:
                // the feeder only mutes and runs the input stage.
                let source = native_source();
                let track = LocalAudioTrack::create_audio_track(
                    "microphone",
                    RtcAudioSource::Native(source.clone()),
                );
                (
                    track,
                    Some((
                        MicFrames::Device(frames),
                        NoiseProcessor::new(NoiseMode::Off)?,
                        None,
                        source,
                    )),
                )
            }
            PreparedMic::Pcm { frames, noise } => {
                let processor = NoiseProcessor::new(noise)?;
                let source = native_source();
                let track = LocalAudioTrack::create_audio_track(
                    "microphone",
                    RtcAudioSource::Native(source.clone()),
                );
                (
                    track,
                    Some((
                        MicFrames::Pcm(frames),
                        processor,
                        Some(VoiceDetector::new()),
                        source,
                    )),
                )
            }
        };
        let source = feeder.as_ref().map(|(_, _, _, s)| s.clone());
        if withheld {
            // Not published, but known: the statistics take no other sound for the microphone's.
            self.switch.attach_track(track);
        } else {
            self.publish_mic_track(&track).await?;
        }
        if let Some((frames, processor, detector, source)) = feeder {
            let feeder = Feeder::new(
                processor,
                detector,
                self.input.subscribe(),
                self.restart.clone(),
            );
            let tap = (
                self.switch.feeder(),
                self.local_level.clone(),
                self.local_speaking.clone(),
            );
            // Frames captured while the join was under way are stale: the feeder starts empty.
            tasks.push(match frames {
                MicFrames::Device(mut frames) => {
                    while frames.try_recv().is_ok() {}
                    tokio::spawn(feed_pcm(frames, feeder, source, tap))
                }
                MicFrames::Pcm(mut frames) => {
                    while frames.try_recv().is_ok() {}
                    tokio::spawn(feed_pcm(frames, feeder, source, tap))
                }
            });
        }
        self.local = source;
        Ok(())
    }

    /// Publishes the microphone again after the SFU unpublished it (a moderator's server mute removes the publish
    /// grant, and a regrant needs a new publish: LiveKit does not bring the old track back). A new track on the same
    /// source, so the feeder, the noise chain and the mute state carry on. Nothing to do for a call without a
    /// microphone; call it when the grant is back, so any publication left is the stale one. The grant may reach the SFU a moment after the caller learns
    /// of it, so a refused publish is tried again for up to [`REPUBLISH_WAIT`].
    pub async fn republish_microphone(&self) -> Result<(), MediaError> {
        let Some(source) = &self.local else {
            return Ok(());
        };
        let deadline = tokio::time::Instant::now() + REPUBLISH_WAIT;
        loop {
            // The SDK keeps the publication of a track the SFU unpublished (a server-initiated unpublish is not an
            // event it handles): the stale one goes before the new one is published, and a failed try leaves none.
            let stale: Vec<TrackSid> = self
                .room()
                .local_participant()
                .track_publications()
                .into_iter()
                .filter(|(_, p)| p.source() == TrackSource::Microphone)
                .map(|(sid, _)| sid)
                .collect();
            for sid in stale {
                let _ = self.room().local_participant().unpublish_track(&sid).await;
            }
            let track = LocalAudioTrack::create_audio_track(
                "microphone",
                RtcAudioSource::Native(source.clone()),
            );
            match self.publish_mic_track(&track).await {
                Ok(()) => return Ok(()),
                Err(e) if tokio::time::Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(REPUBLISH_STEP).await,
            }
        }
    }

    /// Switches the device microphone (`id` from [`crate::devices::inputs`], `None`: the system
    /// default) and its noise mode under the same track and sender, so the sender's transformer
    /// and its binding stay. Every [`NoiseMode`] is accepted; the mode that runs is returned
    /// (`Standard` when `Enhanced` could not load, with [`MediaEvent::EnhancedUnavailable`]).
    pub async fn set_mic(
        &self,
        id: Option<&str>,
        noise: NoiseMode,
    ) -> Result<NoiseMode, MediaError> {
        let switch = self.mic_switch().ok_or_else(|| {
            MediaError::Unsupported("this call does not publish a device microphone".into())
        })?;
        switch.switch(id.map(str::to_owned), noise).await
    }

    /// [`set_mic`](Self::set_mic) as a handle of its own, to run as a task of its own: a switch waits for the device
    /// (and the enhanced model), and nothing else of the call should wait with it. `None` for a call without a device
    /// microphone.
    pub fn mic_switch(&self) -> Option<MicSwitch> {
        Some(MicSwitch {
            capture: self.capture.clone()?,
            restart: self.restart.clone(),
        })
    }

    /// The noise mode the device microphone runs (`Standard` after an `Enhanced` that could not load); `None` for a call
    /// without a device microphone.
    pub fn mic_mode(&self) -> Option<NoiseMode> {
        self.capture.as_ref().map(|c| c.mode())
    }

    /// Switches echo cancellation and gain control of the device microphone during the call (a change rebuilds the
    /// audio processing; the echo canceller converges again).
    pub fn set_apm_flags(&self, flags: ApmFlags) {
        self.apm.set_flags(flags);
    }

    /// The microphone's input stage (input volume, voice-activity gate) from the next frame on; the room noise the gate
    /// measured is kept.
    pub fn set_input(&self, input: InputConfig) {
        self.input.send_replace(input);
    }

    /// Plays on another output device (`None`: the system default). One that cannot be opened gives way to the
    /// system default with a [`MediaEvent::SpeakerNotOpened`]. The echo canceller's reference is whatever
    /// plays.
    pub async fn set_speaker(&self, id: Option<&str>) -> Result<(), MediaError> {
        self.speaker_switch(id)?.await
    }

    /// [`set_speaker`](Self::set_speaker) queued with the speaker now and waited for apart: switches apply in the
    /// order they were asked for, whichever wait runs first.
    pub fn speaker_switch(
        &self,
        id: Option<&str>,
    ) -> Result<
        impl std::future::Future<Output = Result<(), MediaError>> + Send + 'static,
        MediaError,
    > {
        let speaker = self
            .speaker
            .as_ref()
            .ok_or_else(|| MediaError::Unsupported("this call does not play audio".into()))?;
        let reply = speaker.request_switch(id.map(|i| DeviceId(i.to_owned())))?;
        Ok(async move {
            tokio::task::spawn_blocking(move || reply.wait())
                .await
                .map_err(|e| MediaError::Audio(e.to_string()))?
        })
    }

    /// Plays `device`'s (hex) voice, or its screen share's sound with `stream`, at `gain` (the
    /// per-person volume times the output volume, call/volume.ts `gainOf`; 0 is silence). Kept for
    /// tracks that start later.
    pub fn set_gain(&self, device: &str, stream: bool, gain: f32) {
        if let Some(speaker) = &self.speaker {
            speaker.sink().set_gain(&gain_group(device, stream), gain);
        }
    }

    /// The call's own speaker mix, `None` with playout off: what the soundboard plays a sound into (soundboard Task 9),
    /// so a sound goes out through the one output stream the call already has. That stream is this process's, which
    /// share audio never captures (`app_audio`), and it is the echo canceller's render reference, so no microphone
    /// sends it back: a sound never reaches the call as media.
    pub fn playout(&self) -> Option<PlayoutSink> {
        self.speaker.as_ref().map(|s| s.sink())
    }

    /// The call plays through an output device (false with playout off, or while there is none).
    pub fn is_playing(&self) -> bool {
        self.speaker.as_ref().is_some_and(|s| s.is_playing())
    }

    /// What the audio devices did that the user should see ([`MediaEvent`]), once.
    pub fn events(&self) -> Option<mpsc::UnboundedReceiver<MediaEvent>> {
        self.events.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    /// Mutes or unmutes the microphone: the track is disabled (libwebrtc encodes silence, which
    /// DTX sends as no packet) and the SFU is told; a PCM microphone also stops forwarding its samples. Push to talk, a
    /// deafen and a moderator's mute come through here too. What a device microphone captured before an unmute is never
    /// sent after it, however late it arrives (`Mute`). The same as [`MuteSwitch::set_muted`] on the call's switch.
    pub fn set_muted(&self, muted: bool) {
        self.switch.set_muted(muted);
    }

    pub fn is_muted(&self) -> bool {
        self.switch.is_muted()
    }

    /// The identities of the room's remote participants, whether their frames verified or not: the web's SFU remotes,
    /// each of which has a tile (an unverified one says so).
    pub fn remote_participants(&self) -> watch::Receiver<Vec<String>> {
        self.remotes.clone()
    }

    /// The speaking level of each verified remote device.
    pub fn remote_audio_levels(&self) -> watch::Receiver<RemoteLevels> {
        self.levels.clone()
    }

    /// The level of what this device's microphone sends (RMS of the last 100 ms, 0 to 1, as [`RemoteLevels`]): measured
    /// after the noise suppressor and gain, so a suppressed noise reads low, and 0 while muted. It stays 0 for a call
    /// without a microphone. A number only: no audio leaves through it.
    pub fn local_audio_level(&self) -> watch::Receiver<f32> {
        self.local_level.subscribe()
    }

    /// The remote devices (hex) whose speaking ring is lit ([`crate::speaking`]): any 10 ms of a device's microphone at or
    /// over [`crate::speaking::RING_RMS`], as the speaker played it (after the person's and the output's gain) or as it
    /// reached the speaker decoded (before gain), lights it at once, for at least [`crate::speaking::RING_HOLD_MS`]. So
    /// a ring lights while this device is deafened, has the person at 0 % or has no output device. A screen share's
    /// sound lights nobody. Only a verified device's audio reaches the speaker, so only a verified device lights; one
    /// that stops being verified goes dark at once, while one whose stream ends keeps the rest of its hold. Changes only
    /// when a ring turns on or off. Empty with playout off (no speaker to read). Who speaks stays on this device: it is
    /// never logged.
    pub fn remote_speaking(&self) -> watch::Receiver<BTreeSet<String>> {
        self.speaking.clone()
    }

    /// This device's own speaking ring, by the remote rings' rule ([`crate::speaking`]) on what the microphone sends:
    /// lit at the first sent 10 ms frame at or over [`crate::speaking::RING_RMS`] (after the gates and the mute, so a
    /// closed gate or a mute sends zeros and lights nothing), dark [`crate::speaking::RING_HOLD_MS`] after the last one
    /// and at once when the microphone's feeder ends. Changes only when the ring turns on or off.
    pub fn local_speaking(&self) -> watch::Receiver<bool> {
        self.local_speaking.subscribe()
    }

    /// The last second of decoded audio from `device` (hex), once it is verified.
    pub fn remote_audio_tail(&self, device: &str) -> Option<Vec<i16>> {
        if !self.media.is_verified(device) {
            return None;
        }
        let heard = self.tails.lock().unwrap_or_else(|p| p.into_inner());
        heard.tails.get(device).map(|t| t.iter().copied().collect())
    }

    /// Every quiet/audible edge of the verified remote devices' decoded audio since the last
    /// [`Call::clear_audio_edges`], oldest first (at most the last 4096). None before the first: a measurement starts by
    /// clearing (w2-bot-review M-C4).
    pub fn remote_audio_edges(&self) -> Vec<AudioEdge> {
        let heard = self.tails.lock().unwrap_or_else(|p| p.into_inner());
        heard.edges.iter().cloned().collect()
    }

    /// [`Call::remote_audio_edges`] at the speaking ring's line instead of [`AUDIBLE_RMS`]: each verified remote stream's
    /// changes between decoded 10 ms frames under and at or over [`crate::speaking::RING_RMS`] (tests and diagnostics:
    /// what a ring must follow). Cleared with the others ([`Call::clear_audio_edges`]).
    pub fn remote_ring_edges(&self) -> Vec<AudioEdge> {
        let heard = self.tails.lock().unwrap_or_else(|p| p.into_inner());
        heard.ring.edges.iter().cloned().collect()
    }

    /// Forgets the edges seen so far (a measurement starts over): each stream audible now starts the new record with an
    /// audible edge at this moment, so the record says what is heard from here on.
    pub fn clear_audio_edges(&self) {
        let mut heard = self.tails.lock().unwrap_or_else(|p| p.into_inner());
        heard.restart(wall_ms());
    }

    /// What this call's transform counted.
    pub fn stats(&self) -> Stats {
        self.media.stats()
    }

    /// The frames of the others that this device could not decrypt ([`CallMedia::undecrypted`]): no copy of the stats.
    pub fn undecrypted(&self) -> u64 {
        self.media.undecrypted()
    }

    /// WB security I1: the core's gate refused the call group's newest epoch, so every media key is dropped and
    /// nothing is sealed or opened until a newer epoch is installed ([`CallMedia::drop_keys`]).
    pub fn drop_keys(&self) {
        self.media.drop_keys();
    }

    /// This call's keys and bindings, for whoever follows the call group: it calls [`CallMedia::drop_keys`] in
    /// order with the epochs it installs, so a drop never lands after a newer install.
    pub fn media(&self) -> Arc<CallMedia> {
        self.media.clone()
    }

    /// The epoch the microphone seals under, `None` while no key is installed (or after [`Call::drop_keys`]).
    pub fn sending_epoch(&self) -> Option<u64> {
        self.media.sending_epoch()
    }

    /// Deafens or undeafens: every remote source plays silence (the echo reference with it), and
    /// nothing queues up meanwhile.
    pub fn set_deafened(&self, on: bool) {
        self.switch.set_deafened(on);
    }

    /// The devices (hex) whose screen share carries sound (a verified screen-audio stream is subscribed).
    pub fn remote_screen_sound(&self) -> BTreeSet<String> {
        self.screen_sound
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Every verified remote video stream's newest frame.
    pub fn remote_videos(&self) -> watch::Receiver<RemoteVideos> {
        self.videos.clone()
    }

    /// What this device sends, for its own tile's self-view ([`LocalVideos`]): each running share's newest sent frame,
    /// gone once the share stops. Frames are copied only while a receiver of this is alive (the desktop's media session
    /// holds one for the whole call, so in practice for every share), at the sent frame's own size.
    pub fn local_videos(&self) -> watch::Receiver<LocalVideos> {
        self.local_videos.subscribe()
    }

    /// The shares that ended on their own (the source stopped), once. One whose [`StopTicket`] was stopped is not told.
    pub fn shares_ended(&self) -> Option<mpsc::UnboundedReceiver<ShareKind>> {
        self.shares_ended_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    /// One read of the link ([`LinkRead`], session.ts `readLink`): the ping, the path and the RTP counters, `None` when
    /// the stats could not be read. The app's coarse call statistics are made from it.
    /// Each read also logs a peer connection's [`LinkPath`] once it changes (type and protocol only, no address).
    pub async fn link(&self) -> Option<LinkRead> {
        let stats = self.room().get_stats().await.ok()?;
        self.log_paths(&stats.publisher_stats, &stats.subscriber_stats);
        Some(LinkRead::of(
            &stats.publisher_stats,
            &stats.subscriber_stats,
        ))
    }

    /// One read for the connection statistics ([`crate::ConnRead`]): one `get_stats`, the local track ids of the
    /// microphone and of the running camera and screen shares to tell their streams apart. `None` when the stats could
    /// not be read. Logs nothing, not even a changed path.
    pub async fn conn_read(&self) -> Option<crate::ConnRead> {
        let stats = self.room().get_stats().await.ok()?;
        Some(crate::ConnRead::of(
            &stats.publisher_stats,
            &stats.subscriber_stats,
            &self.local_sources(),
        ))
    }

    /// The local track ids of the microphone and of the running camera and screen shares.
    fn local_sources(&self) -> crate::LocalSources {
        let mic = self.switch.track_id();
        let shares = self.shares.lock().unwrap_or_else(|p| p.into_inner());
        let track_of = |kind: ShareKind| Some(shares.get(&kind)?.track.rtc_track().id());
        crate::LocalSources {
            mic,
            camera: track_of(ShareKind::Camera),
            screen: track_of(ShareKind::Screen),
        }
    }

    /// Logs the publisher's and the subscriber's connection path when it changed since the last one logged.
    fn log_paths(
        &self,
        publisher: &[livekit::webrtc::stats::RtcStats],
        subscriber: &[livekit::webrtc::stats::RtcStats],
    ) {
        let mut logged = self.logged_paths.lock().unwrap_or_else(|p| p.into_inner());
        for (i, (pc, report)) in [("publisher", publisher), ("subscriber", subscriber)]
            .into_iter()
            .enumerate()
        {
            if let Some(path) = path_changed(&mut logged[i], link_path_of(report)) {
                log::info!("dilla-media: {}", link_line(pc, &path));
            }
        }
    }

    pub async fn rtt_ms(&self) -> Option<u32> {
        let stats = self.room().get_stats().await.ok()?;
        rtt_ms_of(&stats.publisher_stats).or_else(|| rtt_ms_of(&stats.subscriber_stats))
    }

    /// The video this device sends now: each outbound video stream's negotiated codec (its mime type, `video/VP8`) and
    /// the bytes it sent (the publisher's statistics). The check that a server offering AV1 still gets VP8.
    pub async fn sent_video(&self) -> Vec<(String, u64)> {
        use livekit::webrtc::stats::RtcStats;
        let Ok(stats) = self.room().get_stats().await else {
            return Vec::new();
        };
        let report = &stats.publisher_stats;
        report
            .iter()
            .filter_map(|s| match s {
                RtcStats::OutboundRtp(o) if o.stream.kind == "video" => Some(o),
                _ => None,
            })
            .map(|o| {
                let mime = report
                    .iter()
                    .find_map(|c| match c {
                        RtcStats::Codec(c) if c.rtc.id == o.stream.codec_id => {
                            Some(c.codec.mime_type.clone())
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                (mime, o.sent.bytes_sent)
            })
            .collect()
    }

    /// The video this device receives now: the inbound statistics of each remote camera or screen it is subscribed to.
    /// The check that an event rebuilt no watched video: libwebrtc starts a rebuilt receive stream without a key frame,
    /// so it asks for one, and with its counts at zero. For the live tests' peer only (`examples/call-peer.rs`); the
    /// app does not call it. Logs nothing.
    pub async fn received_video(&self) -> Vec<(StreamKey, ReceivedVideo)> {
        use livekit::webrtc::stats::RtcStats;
        let Ok(stats) = self.room().get_stats().await else {
            return Vec::new();
        };
        // Each subscribed remote video track's id, as the statistics name it, with its device and slot.
        let mut tracks: Vec<(String, StreamKey)> = Vec::new();
        for (identity, participant) in self.room().remote_participants() {
            let Some(device) = device_of(identity.as_str()) else {
                continue;
            };
            for publication in participant.track_publications().into_values() {
                let kind = match slot_of(publication.source()) {
                    Some(Slot::Camera) => ShareKind::Camera,
                    Some(Slot::ScreenVideo) => ShareKind::Screen,
                    _ => continue,
                };
                if let Some(RemoteTrack::Video(track)) = publication.track() {
                    let device = hex(&device);
                    tracks.push((track.rtc_track().id(), StreamKey { device, kind }));
                }
            }
        }
        // One PeerConnection receives: the subscriber's, or the publisher's when the room has only that one.
        stats
            .publisher_stats
            .iter()
            .chain(&stats.subscriber_stats)
            .filter_map(|s| match s {
                RtcStats::InboundRtp(i) if i.stream.kind == "video" => tracks
                    .iter()
                    .find(|(id, _)| *id == i.inbound.track_identifier)
                    .map(|(_, stream)| {
                        let received = ReceivedVideo {
                            plis: i.inbound.pli_count,
                            decoded: i.inbound.frames_decoded,
                        };
                        (stream.clone(), received)
                    }),
                _ => None,
            })
            .collect()
    }

    /// The room's end on its own ([`RoomEnd`]): `None` while this device is in it. A [`Call::leave`] never sets it.
    pub fn ended(&self) -> watch::Receiver<Option<RoomEnd>> {
        self.ended.clone()
    }

    /// How many frames the share of `kind` has handed the encoder.
    pub fn share_frames(&self, kind: ShareKind) -> Option<u64> {
        self.shares
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&kind)
            .map(|s| s.sent.load(Ordering::Relaxed))
    }

    /// Whether a camera or a screen share of this device is up and was not stopped.
    pub fn sharing(&self) -> bool {
        let shares = self.shares.lock().unwrap_or_else(|p| p.into_inner());
        shares.values().any(|s| !ticket_of(&s.source).stopped())
    }

    /// Waits until this device may publish neither a camera nor a screen share. The instance takes that grant back once the
    /// last of them stopped, a moment later, and a publish that meets it is lost. For at most [`REPUBLISH_WAIT`].
    pub async fn share_withdrawn(&self) {
        let video = |s: TrackSource| matches!(s, TrackSource::Camera | TrackSource::Screenshare);
        let granted = || {
            let grant = self.room().local_participant().permission();
            // No sources named: every one.
            grant.is_some_and(|g| {
                g.can_publish
                    && (g.can_publish_sources.is_empty()
                        || g.can_publish_sources().any(|s| video(s.into())))
            })
        };
        if !ends(granted).await {
            log::warn!("dilla-media: the grant of a stopped share did not end in time");
        }
    }

    /// Publishes `source` as the camera or the screen share: a VP8 video track whose sender
    /// transformer is bound to the camera or screen slot before its first frame (fail closed: a
    /// sender without one is unpublished and refused). A share of the same kind is replaced.
    ///
    /// A source with a ticket ([`crate::stop::Stoppable`]) stops itself at the press of its stop, its track with it. One
    /// that is stopped before its track is up is [`MediaError::Closed`]: nothing of it was sent.
    pub async fn publish_video(&self, source: Box<dyn CaptureSource>) -> Result<(), MediaError> {
        self.publish_video_with(source, ShareOptions::default())
            .await
    }

    /// [`Call::publish_video`] with the person's stream quality: the encoder's bitrate and frame-rate bound, and for a
    /// screen share the largest frame sent (a larger source is scaled down, keeping its aspect).
    pub async fn publish_video_with(
        &self,
        source: Box<dyn CaptureSource>,
        quality: ShareOptions,
    ) -> Result<(), MediaError> {
        let kind = source.kind();
        self.unpublish_video(kind).await;
        let tap = SelfViewTap::new(kind, self.local_videos.clone());
        self.publish_shared(
            Arc::new(Mutex::new(Some(source))),
            quality,
            (tap, SharedResend::default()),
        )
        .await
    }

    /// Shows `source` on the own tile without publishing it ([`Preview`]): the camera's picture from its first frame,
    /// while the instance's sharing slot is asked for. Only for a kind that is not shared now (its self-view would
    /// share the running share's place).
    pub fn preview_video(&self, source: Box<dyn CaptureSource>) -> Preview {
        Preview::start(source, self.local_videos.clone(), &self.runtime)
    }

    /// Publishes a [`Preview`]'s source at `quality`, as [`Call::publish_video_with`] does, keeping its self-view: the
    /// own tile goes on with no gap. A running share of its kind (a start that raced a lagging state) is unpublished
    /// first, as [`Call::publish_video_with`] does, so no second track of the kind is published and the first leaked. A
    /// publish that fails stops the preview's picture.
    pub async fn publish_preview(
        &self,
        mut preview: Preview,
        quality: ShareOptions,
    ) -> Result<(), MediaError> {
        // Before the preview's feeder stops: the running share's self-view stop takes the kind's picture from the own
        // tile, and the preview's next frame puts it back.
        if let Some(kind) = preview.kind() {
            self.unpublish_video(kind).await;
        }
        let Some((source, tap, task)) = preview.inner.take() else {
            return Err(MediaError::Closed);
        };
        task.abort();
        self.publish_shared(source, quality, (tap, SharedResend::default()))
            .await
    }

    /// The person changed the stream quality of the running share of `kind` (beta.5 `configure-screen-capture`): the
    /// same source goes on under the new bound, frame rate and bitrate. The track is published anew (libwebrtc's sender
    /// keeps its encoding), so the share is never re-chosen. Nothing when there is no such share.
    pub async fn configure_video(
        &self,
        kind: ShareKind,
        quality: ShareOptions,
    ) -> Result<(), MediaError> {
        let share = self
            .shares
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&kind);
        let Some(share) = share else {
            return Ok(());
        };
        share.feeder.abort();
        self.outgoing().take_out(share.track).await;
        // The same source goes on: its self-view stays, so the own tile does not blink, and its last picture goes on to
        // the new track (a still KDE share sends nothing new).
        self.publish_shared(share.source, quality, (share.self_view, share.resend))
            .await
    }

    /// Publishes `source` with its self-view `tap`; a publish that fails stops the tap (no picture stays behind).
    async fn publish_shared(
        &self,
        source: SharedSource,
        quality: ShareOptions,
        (tap, resend): (SelfViewTap, SharedResend),
    ) -> Result<(), MediaError> {
        let ticket = ticket_of(&source);
        let publishing =
            self.publish_shared_tapped(source, quality, &ticket, (tap.clone(), resend));
        let published = shown_until_stopped(publishing, &tap, &ticket).await;
        if published.is_err() {
            tap.stop();
        }
        published
    }

    async fn publish_shared_tapped(
        &self,
        source: SharedSource,
        quality: ShareOptions,
        ticket: &StopTicket,
        (tap, resend): (SelfViewTap, SharedResend),
    ) -> Result<(), MediaError> {
        if ticket.stopped() {
            return Err(MediaError::Closed);
        }
        let (kind, (width, height)) = {
            let guard = source.lock().unwrap_or_else(|p| p.into_inner());
            let Some(s) = guard.as_ref() else {
                return Err(MediaError::Closed);
            };
            (s.kind(), s.size())
        };
        let bound = Some(send_bound(kind, quality));
        let (width, height) = fit(width, height, bound);
        let (slot, name) = match kind {
            ShareKind::Camera => (Slot::Camera, "camera"),
            ShareKind::Screen => (Slot::ScreenVideo, "screen"),
        };
        let rtc =
            NativeVideoSource::new(VideoResolution { width, height }, kind == ShareKind::Screen);
        let track = LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(rtc.clone()));
        let track_id = track.rtc_track().id();
        self.media.expect_local(&track_id, slot);
        let local = LocalTrack::Video(track.clone());
        self.room()
            .local_participant()
            .publish_track(
                local.clone(),
                share_publish_options(kind, quality, (width, height), self.share_cap_bps),
            )
            .await
            .map_err(|e| MediaError::Room(e.to_string()))?;
        let bound_sender = match ffi::sender_handle_video(&track.rtc_track()) {
            Some(handle) => match self.media.bind_local(handle, slot) {
                Ok(()) | Err(MediaError::AlreadyBound(_)) => Ok(()),
                Err(e) => Err(e),
            },
            None => Err(MediaError::Room(format!(
                "the {name} has no sender transformer"
            ))),
        };
        if let Err(e) = bound_sender {
            self.outgoing().take_out(local).await;
            return Err(e);
        }
        let fps = {
            let mut guard = source.lock().unwrap_or_else(|p| p.into_inner());
            match guard.as_mut() {
                Some(s) => {
                    if kind == ShareKind::Screen {
                        s.set_fps(quality.fps);
                    }
                    s.fps().min(quality.fps.max(1))
                }
                None => quality.fps,
            }
        };
        let started = start_share(&self.shares, kind, ticket, || {
            let sent = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let feeder = tokio::spawn(feed(
                source.clone(),
                rtc,
                (bound, fps),
                sent.clone(),
                EndOfShare {
                    room: self.outgoing(),
                    shares: self.shares.clone(),
                    track: local.clone(),
                    ticket: ticket.clone(),
                    ended: self.shares_ended.clone(),
                },
                (SelfView::new(tap.clone()), resend.clone()),
            ));
            LocalShare {
                track: local.clone(),
                feeder,
                sent,
                source,
                self_view: tap,
                resend,
            }
        });
        if !started {
            self.outgoing().take_out(local).await;
            return Err(MediaError::Closed);
        }
        Ok(())
    }

    /// Stops the share of `kind` (nothing when there is none).
    pub async fn unpublish_video(&self, kind: ShareKind) {
        let share = self
            .shares
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&kind);
        if let Some(share) = share {
            share.feeder.abort();
            share.self_view.stop();
            // The screen, window or camera is let go now, not when the aborted feeder is next polled.
            let_go(&share.source);
            self.outgoing().take_out(share.track).await;
        }
    }

    #[cfg(feature = "app-audio")]
    /// Publishes the sound of the application `source` as this device's screen-share audio (parity plan Package 3): a
    /// 48 kHz stereo Opus track whose sender transformer is bound to the screen-audio slot before its first frame. Fail
    /// closed: a sender that cannot be bound is unpublished and nothing is captured; a capture that does not start
    /// unpublishes the track. A running application sound is replaced. Answers the application's name.
    ///
    /// The sound stops itself once `ticket` is stopped, its track with it. Stopped before it is up, it is
    /// [`MediaError::Closed`]: nothing of it was sent.
    pub async fn publish_app_audio(
        &self,
        source: &crate::app_audio::AppSource,
        ticket: StopTicket,
    ) -> Result<String, MediaError> {
        self.unpublish_app_audio().await;
        if ticket.stopped() {
            return Err(MediaError::Closed);
        }
        let rtc = NativeAudioSource::new(
            AudioSourceOptions {
                echo_cancellation: false,
                noise_suppression: false,
                auto_gain_control: false,
            },
            crate::app_audio::RATE,
            crate::app_audio::CHANNELS,
            100,
        );
        let track = LocalAudioTrack::create_audio_track(
            "screen-audio",
            RtcAudioSource::Native(rtc.clone()),
        );
        let track_id = track.rtc_track().id();
        self.media.expect_local(&track_id, Slot::ScreenAudio);
        let local = LocalTrack::Audio(track.clone());
        self.room()
            .local_participant()
            .publish_track(
                local.clone(),
                TrackPublishOptions {
                    source: TrackSource::ScreenshareAudio,
                    // protocol/05 "No plaintext path", as the microphone. DTX off: an application's silence is part of
                    // its sound (see the microphone's publish for how livekit carries the choice).
                    dtx: false,
                    red: false,
                    preconnect_buffer: false,
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| MediaError::Room(e.to_string()))?;
        let bound = match ffi::sender_handle_audio(&track.rtc_track()) {
            Some(handle) => match self.media.bind_local(handle, Slot::ScreenAudio) {
                Ok(()) | Err(MediaError::AlreadyBound(_)) => Ok(()),
                Err(e) => Err(e),
            },
            None => Err(MediaError::Room(
                "the application sound has no sender transformer".into(),
            )),
        };
        if let Err(e) = bound {
            self.outgoing().take_out(local).await;
            return Err(e);
        }
        if ticket.stopped() {
            self.outgoing().take_out(local).await;
            return Err(MediaError::Closed);
        }
        let (tx, rx) = mpsc::channel::<Vec<f32>>(50);
        let capture = crate::app_audio::start(
            source,
            Box::new(move |frame| {
                // A slow encoder drops the newest frame, never blocks the audio server's thread.
                let _ = tx.try_send(frame);
            }),
            Box::new(|| {}),
        );
        let capture = match capture {
            Ok(c) => c,
            Err(e) => {
                log::warn!(
                    "dilla-media: the application's sound did not start ({})",
                    e.code()
                );
                self.outgoing().take_out(local).await;
                return Err(MediaError::Audio(e.to_string()));
            }
        };
        if ticket.stopped() {
            // Its frames went no further than `rx`.
            drop(capture);
            self.outgoing().take_out(local).await;
            return Err(MediaError::Closed);
        }
        let label = capture.label().to_owned();
        // Under the lock from before the feeder runs: one that is stopped at once finds its slot.
        let mut slot = self.app_audio.lock().unwrap_or_else(|p| p.into_inner());
        let feeder = tokio::spawn(feed_app_audio(
            rx,
            rtc,
            ticket,
            (
                self.outgoing(),
                local.clone(),
                self.app_audio.clone(),
                self.app_audio_ended.clone(),
            ),
        ));
        *slot = Some(LocalAppAudio {
            track: local,
            feeder,
            _capture: capture,
        });
        Ok(label)
    }

    #[cfg(feature = "app-audio")]
    /// Stops the application sound (nothing when there is none): the capture first, then the track.
    pub async fn unpublish_app_audio(&self) {
        let current = self
            .app_audio
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(a) = current {
            a.feeder.abort();
            let track = a.track.clone();
            drop(a);
            self.outgoing().take_out(track).await;
        }
    }

    #[cfg(feature = "app-audio")]
    /// Whether an application's sound is published now.
    pub fn app_audio_live(&self) -> bool {
        self.app_audio
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    #[cfg(feature = "app-audio")]
    /// Told once each time the application sound ends on its own (the application quit or closed its stream, the audio
    /// server ended the capture), not when its [`StopTicket`] was stopped. Taken once.
    pub fn app_audio_ended(&self) -> Option<mpsc::UnboundedReceiver<()>> {
        self.app_audio_ended_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    /// Stops every share: its feeder, and its source at once (the screen, window or camera is let go).
    fn stop_shares(&self) {
        let shares: Vec<LocalShare> = self
            .shares
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .map(|(_, s)| s)
            .collect();
        for share in shares {
            share.feeder.abort();
            share.self_view.stop();
            let_go(&share.source);
        }
        #[cfg(feature = "app-audio")]
        if let Some(a) = self
            .app_audio
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            a.feeder.abort();
        }
    }

    fn outgoing(&self) -> TakeOut {
        TakeOut {
            participant: self.room().local_participant(),
            taken: self.taken.clone(),
        }
    }

    /// A test's: reconnects to the room from nothing, as after a lost connection that could not be resumed, until every
    /// stream is published again. `meanwhile` is done as soon as the first camera or screen share is on its way again.
    #[doc(hidden)]
    pub async fn reconnect_fully(
        &self,
        meanwhile: impl Future<Output = ()>,
    ) -> Result<(), MediaError> {
        let mut events = self.room().subscribe();
        let mut meanwhile = Some(meanwhile);
        let full = livekit::SimulateScenario::FullReconnect;
        let asked = self.room().simulate_scenario(full).await;
        asked.map_err(|e| MediaError::Room(e.to_string()))?;
        while let Some(event) = events.recv().await {
            match event {
                // The SDK takes each one out before it publishes it again.
                RoomEvent::LocalTrackUnpublished { publication, .. }
                    if publication.kind() == TrackKind::Video =>
                {
                    if let Some(meanwhile) = meanwhile.take() {
                        meanwhile.await;
                    }
                }
                RoomEvent::Reconnected => return Ok(()),
                _ => {}
            }
        }
        Err(MediaError::Closed)
    }

    /// A test's: how many cameras and screen shares of this device the room lists.
    #[doc(hidden)]
    pub fn published_videos(&self) -> usize {
        let published = self.room().local_participant().track_publications();
        let video = |p: &&LocalTrackPublication| p.kind() == TrackKind::Video;
        published.values().filter(video).count()
    }

    /// The open room. Only `leave` and `Drop` take it, and both consume the call.
    fn room(&self) -> &Room {
        self.room
            .as_ref()
            .expect("the room is open while the call is")
    }

    /// This device's identity in the room.
    pub fn identity(&self) -> String {
        self.room()
            .local_participant()
            .identity()
            .as_str()
            .to_owned()
    }

    /// Mutes the microphone for good and tells its device to close. Its worker is not waited for: that is for the drop of
    /// the microphone, after the room was left.
    fn stop_microphone(&self) {
        self.switch.close();
        if let Some(mic) = &self.capture {
            mic.stop();
        }
    }

    /// Ends the call's media now, without waiting for its room: the microphone closes, the shares stop (their sources are
    /// let go), the keys are dropped and the process's media router is free for the next call. The
    /// room is still to be left ([`leave`](Call::leave), which does this first, or the drop).
    ///
    /// The router is free before this call's room has closed, so another call can join while it
    /// closes. That is safe: this call's media is closed, so a frame of its PeerConnection that
    /// still arrives is dropped. A receive frame that reaches the new call's transformers before the
    /// old ones detach is counted as a failure in the new call's stats.
    pub fn end_media(&self) {
        self.stop_microphone();
        self.stop_shares();
        self.router.end(&self.media);
    }

    /// Leaves the room and ends the call's media: its keys are dropped and every later frame of
    /// this process is dropped until the next call.
    pub async fn leave(mut self) {
        self.stop_microphone();
        self.stop_shares();
        self.media.close();
        for t in self.tasks.drain(..) {
            t.abort();
        }
        self.switch.detach();
        if let Some(room) = self.room.take()
            && let Err(e) = room.close().await
        {
            log::warn!("dilla-media: room close ({})", room_code(&e));
        }
        self.router.end(&self.media);
        self.capture.take();
        self.speaker.take();
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        // A call dropped without `leave` still ends its media at once, and its room is closed on the call's runtime
        // (drop cannot wait for it): the close leaves the room and releases the PeerConnection.
        self.stop_microphone();
        self.stop_shares();
        self.router.end(&self.media);
        for t in self.tasks.drain(..) {
            t.abort();
        }
        if let Some(room) = self.room.take() {
            self.switch.detach();
            let close = self.runtime.spawn(async move {
                if let Err(e) = room.close().await {
                    log::warn!("dilla-media: room close ({})", room_code(&e));
                }
            });
            self.room_closes.add(close);
        }
    }
}

/// A failed join's error as the caller may act on it. An `Audio` error invites a listen-only retry of the same join
/// (a new `CallMedia` for the same epoch, whose sender's counter starts at 0): that is only safe while this attempt
/// sealed nothing under that epoch's key. Today every `Audio` failure comes before the microphone is published (the
/// speaker and the capture open first), so nothing was sealed; should one ever come later, it is reported as a room
/// failure instead, which nobody retries under the same key.
pub(crate) fn retry_safe(e: MediaError, sealed: bool) -> MediaError {
    match e {
        MediaError::Audio(detail) if sealed => {
            MediaError::Room(format!("the join failed after sealing frames: {detail}"))
        }
        other => other,
    }
}

/// The level of what the microphone sends (Task 5, session.ts `ownMeter`): the RMS (0 to 1) of each 100 ms, the window
/// the remote levels are read over ([`read_audio`]).
pub(crate) struct LevelWindow {
    sum: f32,
    samples: usize,
    /// The window's length in samples.
    len: usize,
}

impl Default for LevelWindow {
    fn default() -> Self {
        Self::of(RATE as usize / 10)
    }
}

impl LevelWindow {
    fn of(len: usize) -> Self {
        Self {
            sum: 0.0,
            samples: 0,
            len,
        }
    }

    /// Adds one frame; answers the window's RMS once it holds its length (100 ms), and starts the next.
    pub(crate) fn push(&mut self, frame: &[i16]) -> Option<f32> {
        self.sum += frame
            .iter()
            .map(|s| {
                let x = f32::from(*s) / 32768.0;
                x * x
            })
            .sum::<f32>();
        self.samples += frame.len();
        if self.samples < self.len {
            return None;
        }
        let rms = (self.sum / self.samples as f32).sqrt();
        self.sum = 0.0;
        self.samples = 0;
        Some(rms)
    }
}

/// Switches a call's device microphone ([`Call::mic_switch`]). Once the switch is done the feeder's input stage starts
/// over and measures the new room (input-stage-worklet.ts `restart`).
#[derive(Clone)]
pub struct MicSwitch {
    capture: Arc<capture::Mic>,
    restart: Arc<AtomicBool>,
}

impl MicSwitch {
    /// The switch of a capture of its own, outside a call (a test's): its restart flag is its own.
    pub fn of(capture: Arc<capture::Mic>) -> Self {
        Self {
            capture,
            restart: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Captures from `id` (`None`: the system default) in `noise`; answers the mode that runs.
    ///
    /// The switch is queued with the capture worker here, when it is asked for, and the returned future only waits for
    /// it (final fix wave C2): two quick switches each run as a task of their own apply in the order they were asked
    /// for, whichever task runs first, so the capture ends on the last one.
    pub fn switch(
        self,
        id: Option<String>,
        noise: NoiseMode,
    ) -> impl std::future::Future<Output = Result<NoiseMode, MediaError>> + Send + 'static {
        let MicSwitch { capture, restart } = self;
        let queued = capture.request_switch(id.map(DeviceId), noise);
        async move {
            let reply = queued?;
            // The wait is for the capture worker (which may load the enhanced model): never on an async worker thread.
            let running = tokio::task::spawn_blocking(move || reply.wait())
                .await
                .map_err(|e| MediaError::Audio(e.to_string()))??;
            restart.store(true, Ordering::SeqCst);
            Ok(running)
        }
    }
}

/// One microphone frame on its way to the encoder: the mute first, then the noise processor (a PCM microphone's; the
/// device chain has run its own), then the input stage (input volume, voice gate, level gate, ramp:
/// [`crate::gate::InputStage`]), whose settings follow `input` from the next frame on. A muted or gated frame is
/// zeros, which the encoder's DTX sends as no packet.
///
/// The voice probability is the device chain's ([`MicFrame::voice`]), or for a PCM microphone this feeder's own
/// `detector`'s, taken where the capture worker takes it: after the processor, or ahead of it for `Enhanced`.
pub(crate) struct Feeder {
    processor: NoiseProcessor,
    detector: Option<VoiceDetector>,
    stage: InputStage,
    input: watch::Receiver<InputConfig>,
    window: LevelWindow,
    /// The own speaking ring ([`Feeder::speaking`]) on the frames' own clock: one frame is 10 ms.
    ring: crate::speaking::Hold,
    frames: u64,
    lit: bool,
    muted_before: bool,
    /// Set when the capture switched (another device or noise mode): the stage starts over and measures the new room.
    restart: Arc<AtomicBool>,
}

impl Feeder {
    pub(crate) fn new(
        processor: NoiseProcessor,
        detector: Option<VoiceDetector>,
        mut input: watch::Receiver<InputConfig>,
        restart: Arc<AtomicBool>,
    ) -> Self {
        let stage = InputStage::new(*input.borrow_and_update());
        Self {
            processor,
            detector,
            stage,
            input,
            window: LevelWindow::default(),
            ring: crate::speaking::Hold::default(),
            frames: 0,
            lit: false,
            muted_before: false,
            restart,
        }
    }

    /// Processes `samples` (one 10 ms frame, whose voice probability is `voice` unless this feeder has a detector of its
    /// own) in place into what is sent; answers the RMS of each 100 ms sent (after the noise suppression, the input
    /// volume, the gates and the mute). The level gate measures `samples` ahead of this feeder's processor.
    #[cfg(test)]
    pub(crate) fn frame(&mut self, samples: &mut [i16], voice: Voice, muted: bool) -> Option<f32> {
        self.frame_at(samples, voice, None, muted)
    }

    /// [`Feeder::frame`] with the level the device chain measured ahead of its suppressor and gain control
    /// ([`MicFrame::level_db`]); `None` measures `samples` ahead of this feeder's processor.
    pub(crate) fn frame_at(
        &mut self,
        samples: &mut [i16],
        voice: Voice,
        level_db: Option<f32>,
        muted: bool,
    ) -> Option<f32> {
        if self.input.has_changed().unwrap_or(false) {
            self.stage.configure(*self.input.borrow_and_update());
        }
        if self.restart.swap(false, Ordering::SeqCst) {
            self.stage.restart();
        }
        if muted {
            samples.fill(0);
            if !self.muted_before {
                // Nothing captured before the mute is sent after it.
                self.stage.clear();
            }
        } else {
            let enhanced = self.processor.mode() == NoiseMode::Enhanced;
            // The level gate's level as the frame came, ahead of the suppressor (after-reset voice.md B.4 item 1).
            let level_db = level_db.unwrap_or_else(|| crate::gate::frame_db(samples));
            let mut voice = voice;
            if enhanced && let Some(detector) = &mut self.detector {
                voice = Voice::Ahead(detector.probability(samples));
            }
            if let Err(e) = self.processor.process(samples) {
                // The processor silenced the frame: never the unprocessed samples.
                log::warn!("dilla-media: noise processor ({})", e.code());
            }
            if !enhanced && let Some(detector) = &mut self.detector {
                voice = Voice::Frame(detector.probability(samples));
            }
            self.stage
                .process_samples_measured(samples, voice, Some(level_db));
        }
        self.muted_before = muted;
        // The own ring measures each sent 10 ms frame, as the others' rings measure what they play of it.
        let ms = self.frames as f64 * (FRAME_SAMPLES as f64 * 1000.0 / f64::from(RATE));
        self.frames += 1;
        self.lit = self.ring.update(frame_rms(samples), ms);
        self.window.push(samples)
    }

    /// Whether the own speaking ring is lit after the last [`Feeder::frame`]: a sent frame at or over
    /// [`crate::speaking::RING_RMS`] within the last [`crate::speaking::RING_HOLD_MS`] of frames.
    pub(crate) fn speaking(&self) -> bool {
        self.lit
    }
}

/// Darkens the own speaking ring once dropped: when the microphone's feeder ends, no frame is sent any more.
struct DarkOnDrop(watch::Sender<bool>);

impl Drop for DarkOnDrop {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

/// Whether the microphone is sent, and since when: the one switch behind a mute, a deafen, a moderator's mute and push to
/// talk's key (the application asks for a mute for each: [`Call::set_muted`]).
///
/// A frame is judged by when it was captured, not by when it is sent: on the way from the device it may wait in the
/// sound server, the worker's ring or its frame queue (after a stall for a second), and what was said while muted must
/// not be sent because the mute ended meanwhile. The voice gate's opening is no such switch: the onset it sends from
/// before it opened was captured unmuted, on purpose.
#[derive(Debug)]
struct Mute(Mutex<MuteState>);

#[derive(Clone, Copy, Debug)]
struct MuteState {
    muted: bool,
    /// When the last mute ended (`None`: there was none).
    ended: Option<Instant>,
    /// Muted for good ([`MuteSwitch::close`]).
    closed: bool,
}

impl Mute {
    fn new(muted: bool) -> Self {
        Self(Mutex::new(MuteState {
            muted,
            ended: None,
            closed: false,
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MuteState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Mutes or unmutes at `now`. Asking for what already is changes nothing, and nothing unmutes a closed one.
    fn set(&self, muted: bool, now: Instant) {
        let mut state = self.state();
        if state.closed {
            return;
        }
        if state.muted && !muted {
            state.ended = Some(now);
        }
        state.muted = muted;
    }

    fn close(&self) {
        let mut state = self.state();
        state.muted = true;
        state.closed = true;
    }

    fn is_muted(&self) -> bool {
        self.state().muted
    }

    /// A frame captured at `captured` is silence: the microphone is muted, or the frame is from before the last mute
    /// ended. A frame that does not say (a PCM microphone's) goes by the mute alone.
    fn covers(&self, captured: Option<Instant>) -> bool {
        let state = *self.state();
        state.muted || matches!((captured, state.ended), (Some(at), Some(ended)) if at < ended)
    }
}

/// The call's mute and deafen, held outside the call so that nothing the call awaits can hold them back: a clone works
/// while the call joins, while a microphone track is published and after either failed. Every track the call publishes
/// follows it ([`Call::republish_microphone`] makes new ones), and so does the speaker once it is open.
///
/// One switch per call, shared only across a join and its retries: a call that ends takes the track and the speaker off
/// its switch. For a second call on the same switch the feeder would still be muted, but the SFU no longer told, and a
/// later deafen or undeafen would no longer reach its speaker.
#[derive(Clone)]
pub struct MuteSwitch(Arc<SwitchInner>);

struct SwitchInner {
    /// What the microphone's feeder obeys. The attached track follows it.
    mute: Arc<Mute>,
    /// Held over synchronous calls only.
    state: Mutex<SwitchState>,
}

struct SwitchState {
    deafened: bool,
    track: Option<LocalAudioTrack>,
    speaker: Option<PlayoutSink>,
}

impl MuteSwitch {
    pub fn new(muted: bool, deafened: bool) -> Self {
        Self(Arc::new(SwitchInner {
            mute: Arc::new(Mute::new(muted)),
            state: Mutex::new(SwitchState {
                deafened,
                track: None,
                speaker: None,
            }),
        }))
    }

    /// Mutes or unmutes the microphone, with or without a track ([`Call::set_muted`]).
    ///
    /// Call it only inside the call's runtime: the SDK tells the SFU in a task it spawns. Called off the runtime with a
    /// published track, it mutes (or opens) the audio and then panics before the SFU is told.
    pub fn set_muted(&self, muted: bool) {
        // Before the track, and before the lock: this moment decides what of the microphone may be sent, and it waits
        // for nothing.
        self.0.mute.set(muted, Instant::now());
        self.follow(&self.state());
    }

    /// Mutes for good, for a call that is over: no press and no publish that comes later opens the microphone. It waits for
    /// nothing and needs no runtime: the SFU is not told, for the room is left next.
    pub fn close(&self) {
        // Before the track, as in `set_muted`.
        self.0.mute.close();
        if let Some(track) = &self.state().track {
            track.disable();
        }
    }

    /// Deafens or undeafens the speaker, now or once it is open ([`Call::set_deafened`]). The microphone's mute is the
    /// caller's to ask for.
    pub fn set_deafened(&self, deafened: bool) {
        let mut state = self.state();
        state.deafened = deafened;
        if let Some(speaker) = &state.speaker {
            speaker.set_deafened(deafened);
        }
    }

    /// Whether the microphone is muted: what the feeder obeys.
    pub fn is_muted(&self) -> bool {
        self.0.mute.is_muted()
    }

    /// Whether the speaker is deafened, or will be once it is open.
    pub fn is_deafened(&self) -> bool {
        self.state().deafened
    }

    /// `track` follows the switch from here on, in place of the one before it, and is brought to the state as it is now:
    /// a mute or an unmute may have come while it was published.
    fn attach_track(&self, track: LocalAudioTrack) {
        let mut state = self.state();
        state.track = Some(track);
        self.follow(&state);
    }

    fn attach_speaker(&self, sink: PlayoutSink) {
        let mut state = self.state();
        sink.set_deafened(state.deafened);
        state.speaker = Some(sink);
    }

    /// The SDK has published `track`, a microphone track of the call, again by itself (after a full reconnect). It ended by
    /// enabling the audio, and a press made meanwhile reached the track but not the SFU: the track is brought to the
    /// switch as it is now, and `tell` tells the SFU that state (`true`: muted) in any case.
    fn republished(&self, track: &LocalAudioTrack, tell: impl FnOnce(bool)) {
        // A press meanwhile waits here, and is then told as any other.
        let _state = self.state();
        let muted = self.is_muted();
        bring_to(track, muted);
        tell(muted);
    }

    /// The call has ended: its track (which holds its sender) and its speaker's mix are let go of, however long the
    /// switch is kept.
    fn detach(&self) {
        let mut state = self.state();
        state.track = None;
        state.speaker = None;
    }

    /// For a join that failed: a retry of it is given the same switch, so this attempt lets go of that and ends with a
    /// closed one of its own.
    fn let_go(&mut self) {
        self.detach();
        *self = Self::new(true, true);
        self.close();
    }

    /// The mute as the microphone's feeder reads it.
    fn feeder(&self) -> Arc<Mute> {
        self.0.mute.clone()
    }

    /// The attached track's local id.
    fn track_id(&self) -> Option<String> {
        self.state().track.as_ref().map(|t| t.rtc_track().id())
    }

    /// Brings the attached track to the mute as it is now. The mute is read under the lock, so of two presses at once
    /// the track ends where the feeder did.
    fn follow(&self, state: &SwitchState) {
        if let Some(track) = &state.track {
            bring_to(track, self.is_muted());
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SwitchState> {
        self.0.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Mutes or unmutes `track` whole, whatever state it is in. Its audio is switched apart from its mute, for the SDK keeps
/// the two apart: its publish ends by enabling the audio of a muted track too, and its `mute` and `unmute` do nothing for
/// a track already so.
fn bring_to(track: &LocalAudioTrack, muted: bool) {
    if muted {
        track.disable();
        track.mute();
    } else {
        track.unmute();
        track.enable();
    }
}

/// The next microphone frame. When a stall left more than 200 ms of a device's frames waiting ([`Backlog`]) the oldest go
/// and the frame says so. A PCM microphone's frames are its application's to pace.
async fn next_frame<F: Into<MicFrame>>(
    frames: &mut mpsc::Receiver<F>,
    backlog: &mut Backlog,
) -> Option<MicFrame> {
    let mut frame: MicFrame = frames.recv().await?.into();
    if frame.captured.is_some() {
        let excess = backlog.excess((1 + frames.len()) * FRAME_SAMPLES) / FRAME_SAMPLES;
        for _ in 0..excess {
            let Ok(next) = frames.try_recv() else { break };
            frame = next.into();
            frame.skipped = true;
        }
    }
    Some(frame)
}

/// Feeds the microphone's 10 ms frames (a device's [`MicFrame`]s or an application's samples) through the [`Feeder`]
/// into the published source. The level of each 100 ms sent goes to `level`; the own speaking ring to `speaking`, on
/// its edges only.
async fn feed_pcm<F: Into<MicFrame>>(
    mut frames: mpsc::Receiver<F>,
    mut feeder: Feeder,
    source: NativeAudioSource,
    (muted, level, speaking): (Arc<Mute>, watch::Sender<f32>, watch::Sender<bool>),
) {
    // However this task ends (frames stop, the capture fails, the call aborts it), the own ring goes dark.
    let speaking = DarkOnDrop(speaking);
    let mut backlog = Backlog::default();
    let mut covered_before = false;
    while let Some(frame) = next_frame(&mut frames, &mut backlog).await {
        let MicFrame {
            mut samples,
            voice,
            level_db,
            captured,
            skipped,
        } = frame;
        let covered = muted.covers(captured);
        if skipped || (covered && !covered_before) {
            // The source sends at the clock's pace, so what waits there would stay as delay for the rest of the call, or be
            // sent after a mute that came and went.
            source.clear_buffer();
        }
        covered_before = covered;
        if samples.len() != FRAME_SAMPLES {
            log::warn!(
                "dilla-media: a microphone frame of {} samples dropped",
                samples.len()
            );
            continue;
        }
        if let Some(rms) = feeder.frame_at(&mut samples, voice, level_db, covered) {
            level.send_replace(rms);
        }
        let lit = feeder.speaking();
        speaking
            .0
            .send_if_modified(|on| std::mem::replace(on, lit) != lit);
        let frame = AudioFrame {
            data: samples.into(),
            sample_rate: RATE,
            num_channels: 1,
            samples_per_channel: FRAME_SAMPLES as u32,
        };
        if source.capture_frame(&frame).await.is_err() {
            break;
        }
    }
}

#[cfg(feature = "app-audio")]
/// The application sound's feeder: each 10 ms stereo frame to the encoder. When the capture ends (its frames stop: the
/// application went away) or `ticket` is stopped, the capture is let go, the track is unpublished, the call's slot freed
/// (unless a newer one replaced it) and an end told ([`report_end`]).
async fn feed_app_audio(
    mut frames: mpsc::Receiver<Vec<f32>>,
    source: NativeAudioSource,
    ticket: StopTicket,
    (room, track, slot, ended): (
        TakeOut,
        LocalTrack,
        Arc<Mutex<Option<LocalAppAudio>>>,
        mpsc::UnboundedSender<()>,
    ),
) {
    let hand = |frame: AudioFrame<'static>| {
        let source = source.clone();
        async move { source.capture_frame(&frame).await.is_ok() }
    };
    send_app_audio(&mut frames, &ticket, hand, || source.clear_buffer()).await;
    let mine = {
        let mut slot = slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|a| a.track.sid() == track.sid()) {
            slot.take()
        } else {
            None
        }
    };
    if let Some(a) = mine {
        drop(a);
        room.take_out(track).await;
        report_end(&ended, &ticket, ());
    }
}

#[cfg(feature = "app-audio")]
/// Hands `hand` each of the application's frames (it answers false when the encoder takes no more) until they end or
/// `ticket` is stopped. After the stop's press nothing is handed over, and `clear` drops what the encoder's source still
/// holds.
async fn send_app_audio<F: Future<Output = bool>>(
    frames: &mut mpsc::Receiver<Vec<f32>>,
    ticket: &StopTicket,
    hand: impl Fn(AudioFrame<'static>) -> F,
    clear: impl FnOnce(),
) {
    let sending = async {
        while let Some(samples) = frames.recv().await {
            if samples.len() != crate::app_audio::FRAME_SAMPLES {
                continue;
            }
            let frame = AudioFrame {
                data: crate::app_audio::to_i16(&samples).into(),
                sample_rate: crate::app_audio::RATE,
                num_channels: crate::app_audio::CHANNELS,
                samples_per_channel: (crate::app_audio::FRAME_SAMPLES / 2) as u32,
            };
            // The one in hand stays here too.
            if ticket.stopped() || !hand(frame).await {
                break;
            }
        }
    };
    tokio::select! {
        biased;
        () = ticket.pressed() => {}
        () = sending => {}
    }
    if ticket.stopped() {
        clear();
    }
}

/// Binds each subscribed track and measures each verified device's audio. The room's end on its own (its
/// `Disconnected`, or its events stopping) is said on `ended`.
/// The playout gain group of a device's voice (`stream` false) or of its screen share's sound.
pub fn gain_group(device: &str, stream: bool) -> String {
    format!("{device}:{}", if stream { "stream" } else { "voice" })
}

/// Adds `identity` to the room's remotes in joining order, once; whether the list changed.
fn join_remote(list: &mut Vec<String>, identity: &str) -> bool {
    if list.iter().any(|i| i == identity) {
        return false;
    }
    list.push(identity.to_owned());
    true
}

/// The media event of a room event about the connection: LiveKit's Reconnecting and Reconnected (connection
/// statistics, Decision 5); any other room event has none.
fn reconnect_event(e: &RoomEvent) -> Option<MediaEvent> {
    match e {
        RoomEvent::Reconnecting => Some(MediaEvent::Reconnecting),
        RoomEvent::Reconnected => Some(MediaEvent::Reconnected),
        _ => None,
    }
}

async fn remote_tracks(
    mut events: mpsc::UnboundedReceiver<RoomEvent>,
    media: Arc<CallMedia>,
    (levels, videos): (watch::Sender<RemoteLevels>, watch::Sender<RemoteVideos>),
    (remotes, taken): (watch::Sender<Vec<String>>, Taken),
    (tails, screen_sound): (Tails, ScreenSound),
    (playout, switch): (Option<PlayoutSink>, MuteSwitch),
    (ended, media_events): (
        watch::Sender<Option<RoomEnd>>,
        mpsc::UnboundedSender<MediaEvent>,
    ),
) {
    let mut readers: HashMap<String, JoinHandle<()>> = HashMap::new();
    let mut why = None;
    while let Some(event) = events.recv().await {
        match event {
            RoomEvent::TrackSubscribed {
                track,
                publication,
                participant,
            } => {
                let identity = participant.identity().as_str().to_owned();
                remotes.send_if_modified(|list| join_remote(list, &identity));
                // An unverified stream (identity not 32 lowercase hex), a source without a slot or a
                // NONE-flagged publication is never bound: its frames are held, then dropped.
                let (Some(device), Some(slot)) =
                    (device_of(&identity), slot_of(publication.source()))
                else {
                    log::warn!("dilla-media: an unverified stream: never played");
                    continue;
                };
                if publication.encryption_type() == EncryptionType::None {
                    log::warn!("dilla-media: a NONE-flagged publication: never played");
                    continue;
                }
                let audio_slot = matches!(slot, Slot::Microphone | Slot::ScreenAudio);
                let handle = match (&track, audio_slot) {
                    (RemoteTrack::Audio(t), true) => ffi::receiver_handle_audio(&t.rtc_track()),
                    (RemoteTrack::Video(t), false) => ffi::receiver_handle_video(&t.rtc_track()),
                    _ => {
                        log::warn!("dilla-media: a track whose kind does not match its source");
                        continue;
                    }
                };
                let Some(handle) = handle else {
                    log::warn!("dilla-media: a track has no receiver transformer");
                    continue;
                };
                if let Err(e) = media.bind_remote(handle, device, slot) {
                    log::warn!("dilla-media: a remote track was not bound ({})", e.code());
                    continue;
                }
                if let RemoteTrack::Video(t) = &track {
                    if let Some(quality) = first_quality(publication.simulcasted()) {
                        publication.set_video_quality(quality);
                    }
                    let key = format!("{}:{}", hex(&device), publication.sid().as_str());
                    let stream = StreamKey {
                        device: hex(&device),
                        kind: if slot == Slot::Camera {
                            ShareKind::Camera
                        } else {
                            ShareKind::Screen
                        },
                    };
                    let reader = tokio::spawn(read_video(
                        t.rtc_track(),
                        stream,
                        media.clone(),
                        videos.clone(),
                    ));
                    if let Some(old) = readers.insert(key, reader) {
                        old.abort();
                    }
                }
                if let RemoteTrack::Audio(t) = track {
                    if slot == Slot::ScreenAudio {
                        screen_sound
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(hex(&device));
                    }
                    let key = format!("{}:{}", hex(&device), publication.sid().as_str());
                    if let Some(p) = &playout {
                        p.group(&key, &gain_group(&hex(&device), slot == Slot::ScreenAudio));
                        if lights_a_ring(slot) {
                            p.lights(&key, &hex(&device));
                        }
                    }
                    let reader = tokio::spawn(read_audio(
                        t.rtc_track(),
                        (hex(&device), key.clone()),
                        media.clone(),
                        levels.clone(),
                        tails.clone(),
                        playout.clone().map(|p| (p, key.clone())),
                    ));
                    if let Some(old) = readers.insert(key, reader) {
                        old.abort();
                    }
                }
            }
            RoomEvent::TrackUnsubscribed {
                publication,
                participant,
                ..
            } => {
                if let Some(device) = device_of(participant.identity().as_str()) {
                    let key = format!("{}:{}", hex(&device), publication.sid().as_str());
                    if let Some(r) = readers.remove(&key) {
                        r.abort();
                    }
                    if let Some(p) = &playout {
                        p.remove(&key);
                    }
                    if publication.source() == TrackSource::ScreenshareAudio {
                        screen_sound
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(&hex(&device));
                    }
                    let kind = match publication.source() {
                        TrackSource::Camera => Some(ShareKind::Camera),
                        TrackSource::Screenshare => Some(ShareKind::Screen),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        videos.send_modify(|v| {
                            v.remove(&StreamKey {
                                device: hex(&device),
                                kind,
                            });
                        });
                    } else {
                        levels.send_modify(|l| {
                            l.remove(&hex(&device));
                        });
                    }
                }
            }
            RoomEvent::ParticipantConnected(participant) => {
                let identity = participant.identity().as_str().to_owned();
                remotes.send_if_modified(|list| join_remote(list, &identity));
            }
            // A full reconnect: the SDK published what this device sends again. A camera or a screen has no mute.
            RoomEvent::LocalTrackRepublished {
                publication,
                track: LocalTrack::Audio(track),
                ..
            } if publication.source() == TrackSource::Microphone => {
                // The publication's own mute tells the SFU also when the track did not change.
                switch.republished(&track, |muted| {
                    if muted {
                        publication.mute();
                    } else {
                        publication.unmute();
                    }
                });
            }
            RoomEvent::LocalTrackRepublished {
                track, participant, ..
            } => republished(&taken, &participant, &track).await,
            RoomEvent::Reconnecting | RoomEvent::Reconnected => {
                if let Some(e) = reconnect_event(&event) {
                    let _ = media_events.send(e);
                }
            }
            RoomEvent::ParticipantDisconnected(participant) => {
                let identity = participant.identity().as_str().to_owned();
                remotes.send_if_modified(|list| {
                    let before = list.len();
                    list.retain(|i| *i != identity);
                    list.len() != before
                });
            }
            RoomEvent::Disconnected { reason } => {
                why = Some(RoomEnd::of(reason));
                break;
            }
            _ => {}
        }
    }
    for (_, r) in readers {
        r.abort();
    }
    // A leave aborts this task before it closes the room, so only an end on its own reaches here.
    end_room(&ended, why);
}

async fn read_audio(
    track: livekit::webrtc::prelude::RtcAudioTrack,
    (device, key): (String, String),
    media: Arc<CallMedia>,
    levels: watch::Sender<RemoteLevels>,
    tails: Tails,
    playout: Option<(PlayoutSink, String)>,
) {
    // The source's playout slot is freed when this reader ends however it ends (its track ended,
    // or it was aborted mid-push): a push that raced the abort can never keep a slot.
    let _free = playout.as_ref().map(|(sink, key)| FreeOnDrop {
        sink: sink.clone(),
        key: key.clone(),
    });
    // The stream's audibility; it ends quiet with the reader, however the reader ends.
    let mut tracker = EdgeTracker {
        heard: tails.clone(),
        device: device.clone(),
        stream: key,
        audible: false,
        ringing: false,
    };
    let mut stream = NativeAudioStream::new(track, RATE as i32, 1);
    let mut window: Vec<f32> = Vec::with_capacity(RATE as usize / 10);
    let mut verified = VerifiedCache::default();
    let mut played = Playback::default();
    while let Some(frame) = stream.next().await {
        // Stamped as the frame leaves the decoder. The web's analyser sits on the remote stream, a little later, so this
        // receive-side measure (the music gates' first audio) is a few ms earlier than the web's (w2-bot-review M-C2).
        let at_ms = wall_ms();
        let edge = edge_of(
            &mut tracker.audible,
            (&device, &tracker.stream),
            &frame.data,
            || verified.get(|| media.is_verified(&device)),
            at_ms,
        );
        let ring_edge = ring_edge_of(
            &mut tracker.ringing,
            (&device, &tracker.stream),
            &frame.data,
            || verified.get(|| media.is_verified(&device)),
            at_ms,
        );
        {
            let mut heard = tails.lock().unwrap_or_else(|p| p.into_inner());
            let tail = heard.tails.entry(device.clone()).or_default();
            tail.extend(frame.data.iter().copied());
            while tail.len() > RATE as usize {
                tail.pop_front();
            }
            if let Some(edge) = edge {
                heard.record(edge);
            }
            if let Some(edge) = ring_edge {
                heard.record_ring(edge);
            }
        }
        if let Some((sink, key)) = &playout {
            played.frame(sink, key, &frame.data, || {
                verified.get(|| media.is_verified(&device))
            });
        }
        window.extend(frame.data.iter().map(|s| f32::from(*s) / 32768.0));
        if window.len() >= RATE as usize / 10 {
            let rms = (window.iter().map(|x| x * x).sum::<f32>() / window.len() as f32).sqrt();
            window.clear();
            // Only a device whose frames authenticated has a level (protocol/05 "verified").
            let now = verified.refresh(|| media.is_verified(&device));
            if let Some((sink, key)) = &playout {
                played.verified(sink, key, now);
            }
            levels.send_if_modified(|l| {
                if now {
                    l.insert(device.clone(), rms);
                    true
                } else {
                    // No longer verified: its level goes, not left stale.
                    l.remove(&device).is_some()
                }
            });
        }
    }
}

/// One remote stream's playout, gated on the condition the ring and the level use (R5): only a verified device's
/// frames are played, and so only a verified device lights its ring. A stream whose device stops being verified leaves
/// the speaker at once ([`PlayoutSink::remove_unverified`]: what it queued is dropped, and its ring goes dark at the
/// next reading); it takes a slot again with its next verified frame.
///
/// A frame of exact zeros (a closed gate's DTX silence) plays nothing and is not pushed: the device's verification is
/// asked only for a frame with sound, so a quiet stream never touches the call's transform (w2-bot-review I-C1).
#[derive(Default)]
struct Playback {
    /// The stream holds a slot in the speaker (it pushed since it was last verified).
    in_speaker: bool,
}

impl Playback {
    fn frame(
        &mut self,
        sink: &PlayoutSink,
        key: &str,
        samples: &[i16],
        verified: impl FnOnce() -> bool,
    ) {
        if !self.in_speaker && samples.iter().all(|s| *s == 0) {
            return;
        }
        if verified() {
            sink.push(key, samples);
            self.in_speaker = true;
        }
    }

    /// The stream's device was asked again (each 100 ms): no longer verified, it leaves the speaker.
    fn verified(&mut self, sink: &PlayoutSink, key: &str, verified: bool) {
        if !verified && self.in_speaker {
            sink.remove_unverified(key);
            self.in_speaker = false;
        }
    }
}

/// Whether a remote audio track in `slot` lights its person's speaking ring: only the microphone does. A screen share's
/// sound plays, and counts for the person's audio and meters, but lights nobody (Jonas, 2026-12-21: "mic only").
pub(crate) fn lights_a_ring(slot: Slot) -> bool {
    slot == Slot::Microphone
}

/// How often the remote rings read what the speaker played: half a device callback's 10 ms, so a ring lights within
/// about 5 ms of its frame being mixed.
const RING_TICK: Duration = Duration::from_millis(5);

/// Follows the remote speaking rings ([`Call::remote_speaking`]): every [`RING_TICK`] it reads what the speaker played
/// and was pushed of each device's microphone since the last reading ([`PlayoutSink::take_played`]) into a [`crate::speaking::RingDetector`], and
/// publishes the devices lit when that changes. The reading's maximum and the 300 ms hold keep every frame over the
/// line: a late tick sees it still, and a lit ring outlasts any watch coalescing.
async fn follow_rings(sink: PlayoutSink, lit: watch::Sender<BTreeSet<String>>) {
    let start = tokio::time::Instant::now();
    let mut tick = tokio::time::interval(RING_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut rings = crate::speaking::RingDetector::default();
    let mut played = crate::speaking::Played::default();
    loop {
        tick.tick().await;
        sink.take_played(&mut played);
        let now_ms = start.elapsed().as_secs_f64() * 1000.0;
        let now = rings.update(&played, now_ms);
        lit.send_if_modified(|set| {
            if *set == now {
                false
            } else {
                *set = now;
                true
            }
        });
    }
}

/// The largest remote video frame converted for a tile (4K UHD); a larger one is dropped.
pub const MAX_VIDEO_W: u32 = 3840;
pub const MAX_VIDEO_H: u32 = 2160;

/// Frees a remote source's playout slot when its reader ends.
struct FreeOnDrop {
    sink: PlayoutSink,
    key: String,
}

impl Drop for FreeOnDrop {
    fn drop(&mut self) {
        self.sink.remove(&self.key);
    }
}

/// Takes a stream out of the remote videos when its reader ends.
struct Gone(watch::Sender<RemoteVideos>, StreamKey);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.send_modify(|v| {
            v.remove(&self.1);
        });
    }
}

/// Decodes one verified remote video stream into BGRA (what gpui draws), keeping only its newest frame (a slow view
/// drops frames, never queues them). Frames of a device that has not authenticated are not shown.
async fn read_video(
    track: livekit::webrtc::prelude::RtcVideoTrack,
    key: StreamKey,
    media: Arc<CallMedia>,
    videos: watch::Sender<RemoteVideos>,
) {
    use livekit::webrtc::video_frame::VideoFormatType;
    use livekit::webrtc::video_frame::native::VideoFrameBufferExt;
    let _gone = Gone(videos.clone(), key.clone());
    let mut stream = NativeVideoStream::new(track);
    let mut frames = 0u64;
    let mut warned = false;
    while let Some(frame) = stream.next().await {
        if !media.is_verified(&key.device) {
            continue;
        }
        let buffer = frame.buffer.as_ref();
        let (w, h) = (buffer.width(), buffer.height());
        // A stream larger than 4K is not converted: its BGRA would be unbounded memory per frame.
        if w == 0 || h == 0 || w > MAX_VIDEO_W || h > MAX_VIDEO_H {
            if !warned {
                log::warn!("dilla-media: a stream is larger than the cap: not shown");
                warned = true;
            }
            continue;
        }
        // libyuv's ARGB is B, G, R, A in memory: the order gpui draws, so the stage swaps nothing.
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        if let Some(native) = buffer.as_native() {
            native.to_argb(VideoFormatType::ARGB, &mut bgra, w * 4, w as i32, h as i32);
        } else if let Some(i420) = buffer.as_i420() {
            i420.to_argb(VideoFormatType::ARGB, &mut bgra, w * 4, w as i32, h as i32);
        } else {
            continue;
        }
        frames += 1;
        let next = RemoteFrame {
            width: w,
            height: h,
            bgra: Arc::new(bgra),
            frames,
            stream_height: h,
        };
        #[cfg(feature = "testing")]
        crate::probe::decoded(&next);
        let k = key.clone();
        videos.send_modify(move |v| {
            v.insert(k, next);
        });
    }
}

/// The published microphone's source: the application (or the capture chain) does the processing.
fn native_source() -> NativeAudioSource {
    NativeAudioSource::new(
        AudioSourceOptions {
            echo_cancellation: false,
            noise_suppression: false,
            auto_gain_control: false,
        },
        RATE,
        1,
        100,
    )
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    /// A screen share is sent under its quality's bound, keeping the aspect, never scaled up, with even sides.
    #[test]
    fn a_share_is_sized_under_its_bound() {
        assert_eq!(fit(3840, 2160, Some((1920, 1080))), (1920, 1080));
        assert_eq!(fit(3840, 1600, Some((1920, 1080))), (1920, 800));
        assert_eq!(fit(1000, 2000, Some((1280, 720))), (360, 720));
        assert_eq!(
            fit(301, 301, Some((1920, 1080))),
            (300, 300),
            "even, not scaled up"
        );
        assert_eq!(fit(5120, 2880, None), (5120, 2880), "source size");
        assert_eq!(fit(4, 4, None), (16, 16), "at least 16 x 16");
    }

    /// Jonas 2026-11-29 (macOS, 5K display, `source` quality): his own screen tile showed nothing, as the self-view and
    /// every viewer drop a frame over 4K. Every share is sent within 4K, keeping its aspect, whatever its quality.
    #[test]
    fn a_share_larger_than_4k_is_sent_within_4k_at_source_quality() {
        use crate::capture_source::ShareResolution;
        let source = ShareOptions {
            resolution: ShareResolution::Source,
            fps: 30,
        };
        let at = |kind, (w, h), quality| fit(w, h, Some(send_bound(kind, quality)));
        assert_eq!(
            at(ShareKind::Screen, (5120, 2880), source),
            (MAX_VIDEO_W, MAX_VIDEO_H),
            "a 5K screen at source: 4K, 16:9 kept"
        );
        assert_eq!(
            at(ShareKind::Screen, (3456, 2234), source),
            (3342, 2160),
            "a 16-inch MacBook Pro's Retina screen: its aspect kept"
        );
        assert_eq!(
            at(ShareKind::Screen, (6016, 3384), source),
            (3840, 2160),
            "a 6K screen"
        );
        assert_eq!(
            at(ShareKind::Screen, (2560, 1600), source),
            (2560, 1600),
            "a source within 4K is sent as it is"
        );
        assert_eq!(
            at(ShareKind::Screen, (5120, 2880), ShareOptions::default()),
            (1920, 1080),
            "a chosen quality still bounds it"
        );
        assert_eq!(
            at(ShareKind::Camera, (4096, 3072), source),
            (2880, 2160),
            "a camera over 4K too"
        );
        // A bound over 4K keeps its aspect: a wide 5120x1440 bound is 3840x1080, not 3840x1440.
        assert_eq!(within_4k(Some((5120, 1440))), (3840, 1080));
        assert_eq!(
            within_4k(Some((1920, 1080))),
            (1920, 1080),
            "within 4K, as it is"
        );
        assert_eq!(within_4k(None), (MAX_VIDEO_W, MAX_VIDEO_H));
        for kind in [ShareKind::Screen, ShareKind::Camera] {
            for resolution in ShareResolution::ALL {
                let (w, h) = send_bound(
                    kind,
                    ShareOptions {
                        resolution,
                        fps: 30,
                    },
                );
                assert!(
                    w <= MAX_VIDEO_W && h <= MAX_VIDEO_H,
                    "{kind:?} {resolution:?}"
                );
            }
        }
    }

    /// Every frame format converts to the same colours, and a frame whose bytes are short is never encoded.
    #[test]
    fn captured_frames_convert_to_i420_in_every_format() {
        use crate::capture_source::{Frame, PixelFormat};
        let (w, h) = (32u32, 16u32);
        // Opaque mid-red RGBA, its BGRA twin, and the I420 that BT.601 makes of it.
        let rgba = Frame::rgba(w, h, [200u8, 40, 40, 255].repeat((w * h) as usize));
        let bgra = Frame {
            format: PixelFormat::Bgra,
            data: [40u8, 40, 200, 255].repeat((w * h) as usize),
            ..rgba.clone()
        };
        let a = to_i420(&rgba, (w, h)).unwrap();
        let b = to_i420(&bgra, (w, h)).unwrap();
        assert_eq!(a.data(), b.data(), "RGBA and BGRA give the same picture");
        let (y, u, v) = a.data();
        let mut packed = y[..(w * h) as usize].to_vec();
        packed.extend_from_slice(&u[..(w * h / 4) as usize]);
        packed.extend_from_slice(&v[..(w * h / 4) as usize]);
        let i420 = Frame {
            format: PixelFormat::I420,
            stride: w,
            data: packed,
            ..rgba.clone()
        };
        let c = to_i420(&i420, (w, h)).unwrap();
        assert_eq!(c.data(), a.data(), "I420 is copied as it is");
        use livekit::webrtc::video_frame::VideoBuffer as _;
        let half = to_i420(&rgba, (16, 8)).unwrap();
        assert_eq!(
            (half.width(), half.height()),
            (16, 8),
            "scaled to the size asked"
        );
        let short = Frame {
            data: vec![0; 10],
            ..rgba
        };
        assert!(to_i420(&short, (w, h)).is_none());
    }

    /// A 4K screen sent at 1080p, and at sizes no halving reaches, comes out at exactly the size asked.
    #[test]
    fn a_4k_frame_converts_at_the_size_asked() {
        use crate::capture_source::{Frame, PixelFormat};
        use livekit::webrtc::video_frame::VideoBuffer as _;
        let big = Frame {
            width: 3840,
            height: 2160,
            format: PixelFormat::Bgra,
            stride: 3840 * 4,
            data: [40u8, 40, 200, 255].repeat(3840 * 2160),
        };
        for size in [(1920, 1080), (1280, 720), (854, 480)] {
            let i420 = to_i420(&big, size).unwrap();
            assert_eq!((i420.width(), i420.height()), size);
        }
    }

    #[test]
    fn an_audio_failure_after_sealing_is_not_retryable() {
        assert!(matches!(
            retry_safe(MediaError::Audio("mic".into()), false),
            MediaError::Audio(_)
        ));
        assert!(matches!(
            retry_safe(MediaError::Audio("mic".into()), true),
            MediaError::Room(_)
        ));
        assert!(matches!(
            retry_safe(MediaError::NoEpoch, true),
            MediaError::NoEpoch
        ));
    }
}

/// The own tile's self-view tap: the frames a share sends, kept one per share, at most [`SELF_VIEW_FPS`] of them a
/// second. Sizes and counters are asserted, never the pixels.
#[cfg(test)]
mod self_view_tests {
    use super::*;
    use std::time::Instant;

    fn sent(w: u32, h: u32) -> I420Buffer {
        to_i420(
            &Frame::rgba(w, h, [200u8, 40, 40, 255].repeat((w * h) as usize)),
            (w, h),
        )
        .expect("a whole frame")
    }

    fn shown(rx: &watch::Receiver<LocalVideos>, kind: ShareKind) -> Option<(u32, u32, usize, u64)> {
        rx.borrow()
            .get(&kind)
            .map(|f| (f.width, f.height, f.bgra.len(), f.frames))
    }

    /// Review I3: a source that repeats while idle (KWin's) gets its last sent buffer again on an idle tick: the very
    /// buffer, already at the sent size (no copy, no conversion). Any other source's idle tick sends nothing.
    #[test]
    fn an_idle_tick_resends_the_last_buffer_of_a_repeating_source_only() {
        use livekit::webrtc::video_frame::VideoBuffer as _;
        let mut r = Resend::default();
        assert!(r.idle(true).is_none(), "nothing sent yet");
        r.sent(sent(64, 32), true);
        let first = r.idle(true).expect("the last buffer again");
        assert_eq!((first.width(), first.height()), (64, 32));
        let at = first.data().0.as_ptr();
        assert_eq!(
            r.idle(true).map(|b| b.data().0.as_ptr()),
            Some(at),
            "the same buffer, not a copy"
        );
        r.sent(sent(16, 8), false);
        assert!(r.idle(false).is_none(), "a source that is not repeated");
        assert!(r.idle(true).is_none(), "its buffer was not kept");
    }

    /// Re-review N1: a quality change publishes a new track with a new feeder, and KWin sends nothing while the share is
    /// still. The last sent buffer is carried over (the share keeps its `Resend`) and the new feeder starts with it,
    /// at the new bound, so a still KDE share has a picture on its new track at once.
    #[test]
    fn a_still_share_keeps_its_picture_across_a_quality_change() {
        use livekit::webrtc::video_frame::VideoBuffer as _;
        let shared = SharedResend::default();
        let seen = |shared: &SharedResend, bound, repeats| {
            let mut got = None;
            let sent_one = first_picture(shared, bound, repeats, |b| {
                got = Some((b.width(), b.height(), b.data().0.as_ptr() as usize));
            });
            assert_eq!(sent_one, got.is_some());
            got
        };
        assert!(
            seen(&shared, Some((32, 32)), true).is_none(),
            "nothing sent yet"
        );
        shared.lock().unwrap().sent(sent(64, 32), true);
        // To a smaller bound: the carried buffer is scaled to it, sent at once, and kept for the repeats.
        let (w, h, at) = seen(&shared, Some((32, 32)), true).expect("a picture on the new track");
        assert_eq!((w, h), (32, 16));
        let kept = shared
            .lock()
            .unwrap()
            .idle(true)
            .map(|b| (b.width(), b.height(), b.data().0.as_ptr() as usize));
        assert_eq!(
            kept,
            Some((32, 16, at)),
            "the new feeder repeats the scaled one"
        );
        // The same bound again: the very buffer, no scale.
        assert_eq!(seen(&shared, Some((32, 32)), true), Some((32, 16, at)));
        // A source that does not repeat starts empty, as before.
        assert!(seen(&shared, Some((32, 32)), false).is_none());
    }

    #[test]
    fn the_self_view_keeps_the_newest_sent_frame_under_its_cap_until_the_share_stops() {
        let (tx, rx) = watch::channel(LocalVideos::new());
        let tap = SelfViewTap::new(ShareKind::Screen, tx);
        let mut view = SelfView::new(tap.clone());
        let t0 = Instant::now();
        view.offer(&sent(64, 32), 1, t0);
        assert_eq!(
            shown(&rx, ShareKind::Screen),
            Some((64, 32, 64 * 32 * 4, 1))
        );
        // Under the cap: the frame is not copied again.
        view.offer(&sent(64, 32), 2, t0 + Duration::from_millis(5));
        assert_eq!(shown(&rx, ShareKind::Screen).map(|s| s.3), Some(1));
        // A cap's interval later the newest frame replaces it, carrying the sent count.
        let next = t0 + Duration::from_micros(1_000_000 / u64::from(SELF_VIEW_FPS));
        view.offer(&sent(48, 16), 3, next);
        assert_eq!(
            shown(&rx, ShareKind::Screen),
            Some((48, 16, 48 * 16 * 4, 3))
        );
        assert_eq!(rx.borrow().len(), 1, "one frame per share");
        // The share stops: the frame goes, and a late frame of the stopped feeder is not kept.
        tap.stop();
        assert_eq!(shown(&rx, ShareKind::Screen), None);
        view.offer(&sent(64, 32), 4, next + Duration::from_secs(1));
        assert!(rx.borrow().is_empty(), "a stopped share shows nothing");
    }

    /// "Camera on takes forever" (2026-12-12): a preview puts its source's picture on the own tile from its first frame,
    /// before anything is published, at the size it will be sent at; dropped unpublished (a refused slot), the picture
    /// goes and the source is let go.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_preview_shows_on_the_own_tile_until_it_is_dropped() {
        let (tx, mut rx) = watch::channel(LocalVideos::new());
        let source = crate::capture_source::TestPattern::new(ShareKind::Camera, 64, 48, 30);
        let preview = Preview::start(
            Box::new(source),
            tx.clone(),
            &tokio::runtime::Handle::current(),
        );
        assert_eq!(preview.kind(), Some(ShareKind::Camera));
        tokio::time::timeout(
            Duration::from_secs(5),
            rx.wait_for(|v| v.contains_key(&ShareKind::Camera)),
        )
        .await
        .expect("the preview's first frame on the own tile")
        .expect("the map is alive");
        let (w, h, len, _) = shown(&rx, ShareKind::Camera).expect("shown");
        assert_eq!((w, h, len), (64, 48, 64 * 48 * 4));
        drop(preview);
        assert_eq!(
            shown(&rx, ShareKind::Camera),
            None,
            "a dropped preview shows nothing"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(rx.borrow().is_empty(), "and no late frame comes back");
    }

    #[test]
    fn a_stopped_share_never_takes_away_the_frame_of_the_share_that_replaced_it() {
        let (tx, rx) = watch::channel(LocalVideos::new());
        let old = SelfViewTap::new(ShareKind::Camera, tx.clone());
        old.stop();
        let mut newer = SelfView::new(SelfViewTap::new(ShareKind::Camera, tx));
        newer.offer(&sent(32, 32), 1, Instant::now());
        // The old feeder's source ends after the newer share started: its stop is a no-op the second time.
        old.stop();
        assert_eq!(shown(&rx, ShareKind::Camera).map(|s| s.3), Some(1));
    }

    /// Task 6: the self-view is the sent frame at its own size, 1080p and 4K included (the stage stretches it, so a
    /// downscale shows as blur). The frame that was sent keeps its size: the copy never touches it.
    #[test]
    fn a_sent_frame_reaches_the_self_view_at_its_own_size() {
        let next = Duration::from_micros(1_000_000 / u64::from(SELF_VIEW_FPS));
        let (tx, rx) = watch::channel(LocalVideos::new());
        let mut view = SelfView::new(SelfViewTap::new(ShareKind::Screen, tx));
        let t0 = Instant::now();
        for (n, (w, h)) in [
            (1, (1920, 1080)),
            (2, (3840, 2160)),
            (3, (1080, 1920)),
            (4, (480, 270)),
        ] {
            let i420 = I420Buffer::new(w, h);
            view.offer(&i420, n, t0 + next * n as u32);
            assert_eq!(
                shown(&rx, ShareKind::Screen),
                Some((w, h, (w * h * 4) as usize, n)),
                "{w}x{h}"
            );
            assert_eq!(rx.borrow()[&ShareKind::Screen].stream_height, h);
            {
                use livekit::webrtc::video_frame::VideoBuffer as _;
                assert_eq!((i420.width(), i420.height()), (w, h), "the sent frame");
            }
        }
    }

    /// Task 6: the self-view runs at 30 fps: a frame within one 30 fps interval of the last is skipped, one a full
    /// interval later is copied.
    #[test]
    fn the_self_view_runs_at_30_fps() {
        assert_eq!(SELF_VIEW_FPS, 30);
        let (tx, rx) = watch::channel(LocalVideos::new());
        let mut view = SelfView::new(SelfViewTap::new(ShareKind::Screen, tx));
        let t0 = Instant::now();
        view.offer(&sent(64, 32), 1, t0);
        view.offer(&sent(64, 32), 2, t0 + Duration::from_millis(30));
        assert_eq!(shown(&rx, ShareKind::Screen).map(|s| s.3), Some(1));
        view.offer(&sent(64, 32), 3, t0 + Duration::from_millis(34));
        assert_eq!(shown(&rx, ShareKind::Screen).map(|s| s.3), Some(3));
    }

    /// Self-view review m2: a frame's `Debug` says its size and counter, never its pixels (this device's own screen
    /// goes through it).
    #[test]
    fn a_frame_s_debug_carries_no_pixels() {
        let frame = RemoteFrame {
            width: 2,
            height: 1,
            bgra: Arc::new(vec![173u8; 8]),
            frames: 5,
            stream_height: 1,
        };
        let shown = format!("{frame:?}");
        assert!(!shown.contains("173"), "pixels in Debug");
        for part in ["width: 2", "height: 1", "frames: 5", "bytes: 8"] {
            assert!(shown.contains(part), "{part} missing from Debug");
        }
    }

    /// Counts this thread's allocations of exactly [`Big::SIZE`] bytes: a self-view buffer of a 96x48 frame.
    struct Big;

    impl Big {
        const SIZE: usize = 96 * 48 * 4;

        fn count() -> usize {
            BIG.with(std::cell::Cell::get)
        }
    }

    thread_local! {
        static BIG: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    // The test binary's allocator: the system's, counting the self-view-sized allocations of each thread.
    #[allow(unsafe_code)]
    unsafe impl std::alloc::GlobalAlloc for Big {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            Big::seen(layout);
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
            Big::seen(layout);
            unsafe { std::alloc::System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
            if size == Big::SIZE {
                let _ = BIG.try_with(|c| c.set(c.get() + 1));
            }
            unsafe { std::alloc::System.realloc(ptr, layout, size) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
    }

    impl Big {
        fn seen(layout: std::alloc::Layout) {
            if layout.size() == Big::SIZE {
                let _ = BIG.try_with(|c| c.set(c.get() + 1));
            }
        }
    }

    #[global_allocator]
    static COUNTING: Big = Big;

    /// Final review I1: at 4K a self-view frame is ~33 MB. Once the viewer let go of an earlier frame, its buffer is
    /// written again instead of a new one being allocated each frame; a buffer a viewer still holds is never written.
    #[test]
    fn the_self_view_reuses_a_released_buffer_and_never_writes_a_held_one() {
        let next = Duration::from_micros(1_000_000 / u64::from(SELF_VIEW_FPS));
        let (tx, rx) = watch::channel(LocalVideos::new());
        let mut view = SelfView::new(SelfViewTap::new(ShareKind::Screen, tx));
        let t0 = Instant::now();
        let red = sent(96, 48);
        let black = to_i420(
            &Frame::rgba(96, 48, [0u8, 0, 0, 255].repeat(96 * 48)),
            (96, 48),
        )
        .unwrap();
        let fresh = |f: &mut dyn FnMut()| {
            let before = Big::count();
            f();
            Big::count() - before
        };
        // Frames 1 and 2 need buffers of their own; frame 2 replaced frame 1, which nobody holds now.
        assert_eq!(fresh(&mut || view.offer(&red, 1, t0)), 1);
        assert_eq!(fresh(&mut || view.offer(&red, 2, t0 + next)), 1);
        assert_eq!(
            fresh(&mut || view.offer(&red, 3, t0 + next * 2)),
            0,
            "frame 3 is written into frame 1's released buffer"
        );
        assert_eq!(
            fresh(&mut || view.offer(&red, 4, t0 + next * 3)),
            0,
            "and frame 4 into frame 2's"
        );
        // A viewer keeps frame 4 (its bytes are being drawn): the frames after it never write that buffer.
        let held = rx.borrow()[&ShareKind::Screen].bgra.clone();
        let before = held.as_ref().clone();
        view.offer(&black, 5, t0 + next * 4);
        assert_eq!(
            fresh(&mut || view.offer(&black, 6, t0 + next * 5)),
            1,
            "the held buffer is not reused: a new one"
        );
        view.offer(&black, 7, t0 + next * 6);
        assert!(*held == before, "a held buffer is never written");
    }

    /// Final review I1: a self-view frame's bytes are BGRA, the order gpui draws, so the stage needs no R/B swap. The
    /// synthetic frame is red (200, 40, 40): blue comes first.
    #[test]
    fn a_self_view_frame_is_bgra() {
        let (tx, rx) = watch::channel(LocalVideos::new());
        let mut view = SelfView::new(SelfViewTap::new(ShareKind::Camera, tx));
        view.offer(&sent(16, 8), 1, Instant::now());
        let px: [u8; 4] = rx.borrow()[&ShareKind::Camera].bgra[..4]
            .try_into()
            .unwrap();
        assert!(
            px[2] > 150 && px[0] < 90 && px[3] == 255,
            "red lands in byte 2 (BGRA), got {px:?}"
        );
    }

    #[test]
    fn nothing_is_copied_while_nobody_views_it() {
        let (tx, rx) = watch::channel(LocalVideos::new());
        drop(rx);
        let mut view = SelfView::new(SelfViewTap::new(ShareKind::Screen, tx.clone()));
        view.offer(&sent(64, 32), 1, Instant::now());
        assert!(tx.borrow().is_empty());
    }
}

#[cfg(test)]
mod edge_tests {
    use super::*;

    fn tone(amplitude: f32) -> Vec<i16> {
        (0..480)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                ((std::f32::consts::TAU * 440.0 * t).sin() * amplitude * 32767.0) as i16
            })
            .collect()
    }

    /// Task 5: the microphone's level is the RMS of each 100 ms it sends (the remote levels' window), none in between.
    #[test]
    fn the_mic_level_is_the_rms_of_each_100_ms_sent() {
        let mut window = LevelWindow::default();
        let loud = tone(0.5);
        for _ in 0..9 {
            assert_eq!(window.push(&loud), None);
        }
        let rms = window.push(&loud).expect("100 ms");
        assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.01, "{rms}");
        let silent = vec![0i16; 480];
        for _ in 0..9 {
            assert_eq!(window.push(&silent), None);
        }
        assert_eq!(window.push(&silent), Some(0.0));
    }

    /// When the microphone's feeder ends (a switch, a lost device, the call), the own ring goes dark at once: no frame
    /// is sent any more to end its hold.
    #[test]
    fn the_own_ring_goes_dark_when_the_feeder_ends() {
        let (tx, rx) = watch::channel(true);
        let guard = DarkOnDrop(tx);
        assert!(*rx.borrow());
        drop(guard);
        assert!(!*rx.borrow());
    }

    /// A deafened speaker plays nothing, but the voice it decoded still lights
    /// the ring (a deafened person still sees who speaks). An unverified device's frames are never played or pushed, so
    /// they light nothing, and a device that stops being verified leaves the speaker and goes dark at once (mid-hold)
    /// until it is verified again.
    #[test]
    fn deafened_still_lights_unverified_plays_nothing_and_lights_nothing() {
        use crate::speaking::RingDetector;
        let loud = tone(0.5);
        let read = |sink: &PlayoutSink, ring: &mut RingDetector, ms: f64| {
            let mut out = [0i16; 480];
            sink.mix(&mut out);
            let mut played = crate::speaking::Played::default();
            sink.take_played(&mut played);
            (out, ring.update(&played, ms))
        };
        // Deafened: the frame is drained unheard, and lights the ring.
        let sink = PlayoutSink::default();
        sink.lights("aa:1", "aa");
        sink.set_deafened(true);
        let mut ring = RingDetector::default();
        let mut playback = Playback::default();
        playback.frame(&sink, "aa:1", &loud, || true);
        let (out, lit) = read(&sink, &mut ring, 0.0);
        assert_eq!(out, [0; 480], "deafened: silence");
        assert!(lit.contains("aa"), "deafened: still lit");
        // Unverified: never pushed, so never played and never lit.
        let sink = PlayoutSink::default();
        sink.lights("bb:1", "bb");
        let mut ring = RingDetector::default();
        let mut playback = Playback::default();
        for n in 0..10 {
            playback.frame(&sink, "bb:1", &loud, || false);
            let (out, lit) = read(&sink, &mut ring, f64::from(n) * 10.0);
            assert_eq!(out, [0; 480], "unverified: nothing plays");
            assert!(lit.is_empty(), "unverified: dark");
        }
        assert_eq!(sink.sources(), 0);
        // Verified: played and lit; then no longer verified: out of the speaker and dark at once, mid-hold.
        playback.frame(&sink, "bb:1", &loud, || true);
        let (out, lit) = read(&sink, &mut ring, 100.0);
        assert_ne!(out, [0; 480]);
        assert!(lit.contains("bb"));
        playback.frame(&sink, "bb:1", &loud, || true);
        playback.verified(&sink, "bb:1", false);
        let (out, lit) = read(&sink, &mut ring, 110.0);
        assert_eq!(out, [0; 480], "what it queued is dropped");
        assert!(lit.is_empty(), "dark at once, inside the 300 ms hold");
        // Verified again: it plays and lights with its next frame.
        playback.frame(&sink, "bb:1", &loud, || true);
        assert!(read(&sink, &mut ring, 120.0).1.contains("bb"));
    }

    /// A closed gate's silence (exact zeros) is not pushed before the stream plays, and asks nothing of the transform.
    #[test]
    fn a_silent_stream_asks_nothing_and_takes_no_slot() {
        let sink = PlayoutSink::default();
        let mut playback = Playback::default();
        let asked = std::cell::Cell::new(0u32);
        for _ in 0..100 {
            playback.frame(&sink, "aa:1", &[0; 480], || {
                asked.set(asked.get() + 1);
                true
            });
        }
        assert_eq!((asked.get(), sink.sources()), (0, 0));
    }

    /// The receive-side first-audio measurement: an edge at each change between quiet and audible frames, none while a
    /// state holds, and never an audible edge for a device whose frames have not authenticated.
    #[test]
    fn decoded_frames_make_an_edge_at_each_change_of_audibility() {
        let mut audible = false;
        let loud = tone(0.5);
        let silent = vec![0i16; 480];
        let faint = tone(0.001);
        assert!(frame_rms(&faint) < AUDIBLE_RMS && frame_rms(&loud) > AUDIBLE_RMS);
        assert_eq!(
            edge_of(&mut audible, ("d", "d:1"), &silent, || true, 1.0),
            None
        );
        assert_eq!(
            edge_of(&mut audible, ("d", "d:1"), &faint, || true, 2.0),
            None
        );
        assert_eq!(
            edge_of(&mut audible, ("d", "d:1"), &loud, || false, 3.0),
            None,
            "unverified audio is not heard"
        );
        let up = edge_of(&mut audible, ("d", "d:1"), &loud, || true, 4.0).expect("audible");
        assert_eq!((up.at_ms, up.audible, up.device.as_str()), (4.0, true, "d"));
        assert_eq!(
            edge_of(&mut audible, ("d", "d:1"), &loud, || true, 5.0),
            None
        );
        let down = edge_of(&mut audible, ("d", "d:1"), &silent, || true, 6.0).expect("quiet");
        assert_eq!((down.at_ms, down.audible), (6.0, false));
    }

    /// The ring-line edges: a -55 dBFS frame (under `AUDIBLE_RMS`, over `RING_RMS`) makes a ring edge and no audible one.
    #[test]
    fn a_frame_over_the_ring_line_makes_a_ring_edge_only() {
        let faint = tone(10f32.powf(-55.0 / 20.0) * 2f32.sqrt());
        let (mut audible, mut ringing) = (false, false);
        assert_eq!(
            edge_of(&mut audible, ("d", "d:1"), &faint, || true, 1.0),
            None
        );
        let up = ring_edge_of(&mut ringing, ("d", "d:1"), &faint, || true, 1.0)
            .expect("over the ring line");
        assert!(up.audible);
        let mut heard = Heard::default();
        heard.restart(0.0);
        heard.record_ring(up);
        assert_eq!(heard.ring.edges.len(), 1);
        assert!(heard.edges.is_empty());
    }

    /// w2-bot-review I-C1: the reader never asks the call's transform (the lock the SFrame path takes) per decoded frame.
    /// A quiet frame asks nothing; a stream asks per frame only until it is verified, then once per 100 ms window.
    #[test]
    fn the_reader_asks_whether_a_device_is_verified_rarely() {
        let loud = tone(0.5);
        let silent = vec![0i16; 480];
        let asked = std::cell::Cell::new(0u32);
        let mut cache = VerifiedCache::default();
        let mut audible = false;
        // A second of silence: no question at all.
        for i in 0..100 {
            let ask = || {
                asked.set(asked.get() + 1);
                true
            };
            edge_of(
                &mut audible,
                ("d", "d:1"),
                &silent,
                || cache.get(ask),
                f64::from(i),
            );
        }
        assert_eq!(asked.get(), 0, "quiet frames never ask");
        // Unverified and loud: asked per loud frame until the answer is yes, then never per frame.
        let verified_after = 3;
        for i in 0..100 {
            let ask = || {
                asked.set(asked.get() + 1);
                asked.get() >= verified_after
            };
            edge_of(
                &mut audible,
                ("d", "d:1"),
                &loud,
                || cache.get(ask),
                f64::from(i),
            );
        }
        assert_eq!(asked.get(), verified_after, "asked until verified");
        assert!(audible);
        // The 100 ms windows refresh it: ten a second.
        for _ in 0..10 {
            cache.refresh(|| {
                asked.set(asked.get() + 1);
                true
            });
        }
        assert_eq!(asked.get(), verified_after + 10);
    }

    fn edge(stream: &str, at_ms: f64, audible: bool) -> AudioEdge {
        AudioEdge {
            device: "d".into(),
            stream: stream.into(),
            at_ms,
            audible,
        }
    }

    /// The call as a whole is audible while any stream is: a device's next track overlapping its last one makes no
    /// gap, and only the last quiet stream makes the call quiet.
    #[test]
    fn the_call_is_heard_while_any_stream_is_audible() {
        let edges = [
            edge("d:1", 1.0, true),
            edge("d:2", 2.0, true),
            edge("d:1", 3.0, false),
            edge("d:2", 4.0, false),
            edge("d:3", 5.0, false),
            edge("d:3", 6.0, true),
        ];
        assert_eq!(heard(&edges), [(1.0, true), (4.0, false), (6.0, true)]);
    }

    /// w2-bot-review M-C4: until a measurement first clears the record, no edge is kept (what is audible is still
    /// followed, so the first clear starts with it).
    #[test]
    fn no_edge_is_kept_until_a_measurement_starts() {
        let mut heard = Heard::default();
        heard.record(edge("d:1", 1.0, true));
        heard.record(edge("d:2", 2.0, true));
        heard.record(edge("d:2", 3.0, false));
        assert!(heard.edges.is_empty());
        heard.restart(4.0);
        assert_eq!(heard.edges.len(), 1, "d:1 is audible now");
        heard.record(edge("d:1", 5.0, false));
        assert_eq!(heard.edges.len(), 2);
    }

    /// A stream whose reader ends while audible ends quiet, and a new record starts with what is audible now.
    #[test]
    fn an_ended_stream_ends_quiet_and_a_restart_keeps_what_is_audible() {
        let tails: Tails = Arc::default();
        let tracker = EdgeTracker {
            heard: tails.clone(),
            device: "d".into(),
            stream: "d:1".into(),
            audible: false,
            ringing: false,
        };
        tails.lock().unwrap().record(edge("d:1", 1.0, true));
        tails.lock().unwrap().record(edge("d:2", 2.0, true));
        tails.lock().unwrap().restart(3.0);
        let kept: Vec<(String, f64)> = tails
            .lock()
            .unwrap()
            .edges
            .iter()
            .map(|e| (e.stream.clone(), e.at_ms))
            .collect();
        assert_eq!(kept, [("d:1".to_owned(), 3.0), ("d:2".to_owned(), 3.0)]);
        let mut tracker = tracker;
        tracker.audible = true;
        drop(tracker);
        let last = tails.lock().unwrap().edges.back().cloned().unwrap();
        assert_eq!((last.stream.as_str(), last.audible), ("d:1", false));
        assert!(!tails.lock().unwrap().audible.contains_key("d:1"));
    }
}

#[cfg(test)]
mod end_tests {
    use super::*;

    /// session.ts `endCodeOf`: a deleted or closed room is the call's end, a removal (a voice takeover, a kick) is
    /// E_REMOVED, and anything else is a lost connection.
    #[test]
    fn a_room_end_says_why_as_the_web_does() {
        assert_eq!(
            RoomEnd::of(DisconnectReason::RoomDeleted),
            RoomEnd::CallEnded
        );
        assert_eq!(
            RoomEnd::of(DisconnectReason::RoomClosed),
            RoomEnd::CallEnded
        );
        assert_eq!(
            RoomEnd::of(DisconnectReason::ParticipantRemoved),
            RoomEnd::Removed
        );
        for other in [
            DisconnectReason::UnknownReason,
            DisconnectReason::SignalClose,
            DisconnectReason::ServerShutdown,
            DisconnectReason::DuplicateIdentity,
        ] {
            assert_eq!(RoomEnd::of(other), RoomEnd::Disconnected, "{other:?}");
        }
        assert_eq!(RoomEnd::CallEnded.code(), "E_CALL_ENDED");
        assert_eq!(RoomEnd::Removed.code(), "E_REMOVED");
        assert_eq!(RoomEnd::Disconnected.code(), "E_DISCONNECTED");
    }

    /// The room's end is said once: the first reason stands, and a room whose events stop with no reason (the SDK
    /// dropped the stream) has ended too, as a lost connection.
    #[test]
    fn the_first_room_end_stands() {
        let (tx, rx) = watch::channel(None);
        end_room(&tx, Some(RoomEnd::Removed));
        end_room(&tx, Some(RoomEnd::Disconnected));
        assert_eq!(*rx.borrow(), Some(RoomEnd::Removed));
        let (tx, rx) = watch::channel(None);
        end_room(&tx, None);
        assert_eq!(*rx.borrow(), Some(RoomEnd::Disconnected));
    }
}

#[cfg(test)]
mod reconnect_tests {
    use super::*;

    /// Connection statistics (Decision 5): LiveKit's Reconnecting and Reconnected reach the call's media events; a
    /// participant joining is no connection event.
    #[test]
    fn reconnecting_and_reconnected_map_to_media_events() {
        assert_eq!(
            reconnect_event(&RoomEvent::Reconnecting),
            Some(MediaEvent::Reconnecting)
        );
        assert_eq!(
            reconnect_event(&RoomEvent::Reconnected),
            Some(MediaEvent::Reconnected)
        );
        assert_eq!(
            reconnect_event(&RoomEvent::ConnectionStateChanged(
                livekit::ConnectionState::Connected
            )),
            None
        );
    }
}

#[cfg(test)]
mod rtt_tests {
    use super::*;
    use livekit::webrtc::stats::{self as st, RtcStats};

    fn pair(id: &str, rtt: f64, nominated: bool, answered: bool) -> RtcStats {
        let mut p = st::CandidatePairStats::default();
        p.rtc.id = id.into();
        p.candidate_pair.current_round_trip_time = rtt;
        p.candidate_pair.nominated = nominated;
        p.candidate_pair.state = Some(st::IceCandidatePairState::Succeeded);
        p.candidate_pair.responses_received = u64::from(answered);
        RtcStats::CandidatePair(p)
    }

    fn transport(selected: &str) -> RtcStats {
        let mut t = st::TransportStats::default();
        t.transport.selected_candidate_pair_id = selected.into();
        RtcStats::Transport(t)
    }

    /// stats.ts `rttOf`: the transport's selected pair's current round-trip time (else a nominated, succeeded pair), in
    /// whole ms; a report with no pair, or a pair never answered, knows none.
    /// Package 8c (stats.ts `linkSample`): the dock's rate is the byte delta of the streams in both reads, as kb/s; a
    /// stream that appeared adds nothing, a counter that went down counts from 0.
    #[test]
    fn the_link_rate_is_the_byte_delta_of_the_streams_in_both_reads() {
        let read = |sent: &[(&str, u64)], received: &[(&str, u64)]| LinkRead {
            rtt_ms: Some(20),
            sent: sent.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
            received: received
                .iter()
                .map(|(k, v)| ((*k).to_owned(), *v))
                .collect(),
            ..LinkRead::default()
        };
        let before = read(&[("a", 1_000)], &[("x", 10_000), ("y", 500)]);
        let now = read(
            &[("a", 6_000), ("new", 90_000)],
            &[("x", 20_000), ("y", 100)],
        );
        // 5 000 bytes in 2 s up: 20 kb/s; down 10 000 + 100 (y restarted) bytes: 40.4 -> 40 kb/s.
        assert_eq!(now.rate_since(&before, 2_000.0), Some((20, 40)));
        assert_eq!(now.rate_since(&before, 0.0), None);
    }

    /// stats.ts `linkSample`'s `lossPct`: the worse of the remote report's `fractionLost` and the inbound streams' lost
    /// share since the previous read, to one decimal; a stream that appeared adds nothing.
    #[test]
    fn loss_is_the_worse_of_the_remote_report_and_the_inbound_delta() {
        let read = |packets: &[(&str, u64, i64)], remote: Option<f64>| LinkRead {
            inbound_packets: packets
                .iter()
                .map(|(k, r, l)| ((*k).to_owned(), (*r, *l)))
                .collect(),
            remote_fraction_lost: remote,
            ..LinkRead::default()
        };
        let before = read(&[("a", 100, 0)], None);
        // 10 lost of 100 since: 10 %, over the remote report's 2 %.
        assert_eq!(
            read(&[("a", 190, 10)], Some(0.02)).loss_since(&before),
            10.0
        );
        // 1 lost of 100: the remote report's 2 % is the worse.
        assert_eq!(read(&[("a", 199, 1)], Some(0.02)).loss_since(&before), 2.0);
        // A stream only in the new read adds nothing.
        assert_eq!(read(&[("b", 50, 50)], None).loss_since(&before), 0.0);
    }

    #[test]
    fn the_ping_is_the_selected_pair_s_round_trip() {
        let report = [
            pair("a", 0.250, true, true),
            pair("b", 0.0124, false, true),
            transport("b"),
        ];
        assert_eq!(
            rtt_ms_of(&report),
            Some(12),
            "the selected pair, not the nominated one"
        );
        assert_eq!(rtt_ms_of(&[pair("a", 0.0456, true, true)]), Some(46));
        assert_eq!(
            rtt_ms_of(&[pair("a", 0.0004, true, true)]),
            Some(0),
            "under 1 ms"
        );
        assert_eq!(
            rtt_ms_of(&[pair("a", 0.0, true, false)]),
            None,
            "never answered"
        );
        assert_eq!(
            rtt_ms_of(&[pair("a", 0.02, false, true)]),
            None,
            "no pair in use"
        );
        assert_eq!(rtt_ms_of(&[]), None);
    }
}

#[cfg(test)]
mod link_path_tests {
    use super::*;
    use livekit::webrtc::stats::{
        self as st, IceCandidateType as Type, IceServerTransportProtocol as Relay, RtcStats,
    };

    /// A report whose selected pair's local candidate is `candidate` over `protocol`, with addresses and ports in
    /// every candidate, so a line that leaked one would show it.
    fn report(candidate: Type, protocol: &str, relay: Option<Relay>) -> Vec<RtcStats> {
        let mut pair = st::CandidatePairStats::default();
        pair.rtc.id = "pair-1".into();
        pair.candidate_pair.local_candidate_id = "local-7".into();
        pair.candidate_pair.remote_candidate_id = "remote-9".into();
        pair.candidate_pair.nominated = true;
        pair.candidate_pair.state = Some(st::IceCandidatePairState::Succeeded);
        let mut transport = st::TransportStats::default();
        transport.transport.selected_candidate_pair_id = "pair-1".into();
        let mut local = st::LocalCandidateStats::default();
        local.rtc.id = "local-7".into();
        local.local_candidate.address = "203.0.113.7".into();
        local.local_candidate.port = 54_321;
        local.local_candidate.protocol = protocol.into();
        local.local_candidate.candidate_type = Some(candidate);
        local.local_candidate.relay_protocol = relay;
        local.local_candidate.url = "turns:turn.example:443?transport=tcp".into();
        local.local_candidate.related_address = "192.168.1.20".into();
        local.local_candidate.related_port = 50_000;
        let mut remote = st::RemoteCandidateStats::default();
        remote.rtc.id = "remote-9".into();
        remote.remote_candidate.address = "198.51.100.4".into();
        remote.remote_candidate.port = 7882;
        remote.remote_candidate.candidate_type = Some(Type::Host);
        vec![
            RtcStats::LocalCandidate(local),
            RtcStats::RemoteCandidate(remote),
            RtcStats::CandidatePair(pair),
            RtcStats::Transport(transport),
        ]
    }

    /// Task 1 of the smooth-video plan: the call's connection is logged as its local candidate's type, its protocol and
    /// its relay protocol only. No address, port, URL or stats id reaches the line.
    #[test]
    fn the_connection_line_names_type_and_protocol_only() {
        let relayed = link_path_of(&report(Type::Relay, "tcp", Some(Relay::Tls))).unwrap();
        assert_eq!(relayed.summary(), "relay/tls");
        assert_eq!(relayed.to_string(), "candidate=relay proto=tcp relay=tls");
        let direct = link_path_of(&report(Type::Host, "udp", None)).unwrap();
        assert_eq!(direct.summary(), "host/udp");
        assert_eq!(direct.to_string(), "candidate=host proto=udp relay=-");
        let reflexive = link_path_of(&report(Type::Srflx, "UDP", None)).unwrap();
        assert_eq!(reflexive.to_string(), "candidate=srflx proto=udp relay=-");
        // A protocol the stats spell in some other way is never echoed.
        let odd = link_path_of(&report(Type::Prflx, "203.0.113.7", None)).unwrap();
        assert_eq!(odd.to_string(), "candidate=prflx proto=? relay=-");
        for path in [relayed, direct, reflexive, odd] {
            let line = link_line("publisher", &path);
            assert!(line.starts_with("call link: "), "{line}");
            assert!(
                !line.chars().any(|c| c.is_ascii_digit()),
                "no address, port or id: {line}"
            );
            for leak in [
                "203.", "198.", "192.", "example", "local-", "remote-", "pair-",
            ] {
                assert!(!line.contains(leak), "{leak} in {line}");
            }
        }
        // No pair in use, or no local candidate for it: nothing to log.
        assert_eq!(link_path_of(&[]), None);
        let mut no_local = report(Type::Host, "udp", None);
        no_local.remove(0);
        assert_eq!(link_path_of(&no_local), None);
    }

    /// The link read names the path it goes by, for the call statistics report: the publisher's connection, else the
    /// subscriber's, as its ping and as the statistics panel's; none while neither has a pair in use.
    #[test]
    fn the_link_read_names_the_path_in_use() {
        let relayed = report(Type::Relay, "udp", Some(Relay::Tcp));
        let direct = report(Type::Srflx, "udp", None);
        let path = LinkRead::of(&relayed, &direct).path.unwrap();
        assert_eq!(path.candidate, Type::Relay);
        assert_eq!(path.relay, Some(Relay::Tcp));
        // The subscriber's path only while the publisher's connection has none.
        let path = LinkRead::of(&[], &direct).path.unwrap();
        assert_eq!(path.candidate, Type::Srflx);
        assert_eq!(path.relay, None);
        assert_eq!(LinkRead::of(&[], &[]).path, None);
        // The statistics panel's read says the same of the same reports.
        let sources = crate::LocalSources::default();
        assert_eq!(
            LinkRead::of(&relayed, &direct).path,
            crate::ConnRead::of(&relayed, &direct, &sources).path
        );
    }

    /// The ping is that of the connection the path is of: a publisher's path without a measured round trip yet says no
    /// ping, not the subscriber's.
    #[test]
    fn the_ping_and_the_path_are_of_one_connection() {
        let answered = |mut report: Vec<RtcStats>, rtt: f64| {
            for s in &mut report {
                if let RtcStats::CandidatePair(p) = s {
                    p.candidate_pair.current_round_trip_time = rtt;
                    p.candidate_pair.responses_received = u64::from(rtt > 0.0);
                }
            }
            report
        };
        let relayed = answered(report(Type::Relay, "udp", Some(Relay::Tcp)), 0.0);
        let direct = answered(report(Type::Srflx, "udp", None), 0.03);
        let sources = crate::LocalSources::default();
        let read = |publisher: &[RtcStats], subscriber: &[RtcStats]| {
            let link = LinkRead::of(publisher, subscriber);
            let conn = crate::ConnRead::of(publisher, subscriber, &sources);
            assert_eq!((link.rtt_ms, link.path), (conn.rtt_ms, conn.path));
            (link.rtt_ms, link.path.map(|p| p.candidate))
        };
        assert_eq!(read(&relayed, &direct), (None, Some(Type::Relay)));
        assert_eq!(read(&direct, &relayed), (Some(30), Some(Type::Srflx)));
        assert_eq!(read(&[], &direct), (Some(30), Some(Type::Srflx)));
        // With no path at all, a ping is still a ping.
        let mut no_local = direct;
        no_local.remove(0);
        assert_eq!(read(&[], &no_local), (Some(30), None));
    }

    /// The line is logged only when a connection's path changes, not on every 2 s link read.
    #[test]
    fn the_connection_line_is_logged_only_on_change() {
        let host = link_path_of(&report(Type::Host, "udp", None));
        let relay = link_path_of(&report(Type::Relay, "tcp", Some(Relay::Tls)));
        let mut last = None;
        assert_eq!(path_changed(&mut last, host), host);
        assert_eq!(path_changed(&mut last, host), None, "the same path again");
        assert_eq!(path_changed(&mut last, None), None, "a read with no pair");
        assert_eq!(path_changed(&mut last, host), None, "still the same path");
        assert_eq!(path_changed(&mut last, relay), relay);
    }
}

#[cfg(test)]
mod publish_settings_tests {
    use super::*;
    use crate::capture_source::ShareResolution;
    use livekit::options::{DegradationPreference, compute_video_encodings};
    use livekit::track::VideoQuality;

    fn share(resolution: ShareResolution, fps: u32) -> ShareOptions {
        ShareOptions { resolution, fps }
    }

    /// The encodings libwebrtc gets for a share of `kind` sent at `size`: the top layer first.
    fn encodings(
        kind: ShareKind,
        quality: ShareOptions,
        size: (u32, u32),
        cap: Option<u64>,
    ) -> Vec<livekit::webrtc::prelude::RtpEncodingParameters> {
        let options = share_publish_options(kind, quality, size, cap);
        compute_video_encodings(size.0, size.1, &options)
    }

    /// Smooth-video plan, "Publish defaults": a screen share is simulcast, with one lower layer (at most 720p, 15 fps and
    /// 1.2 Mb/s) under the chosen one, so a congested viewer gets it instead of a freeze. A camera stays one layer.
    #[test]
    fn a_screen_share_publishes_a_lower_layer() {
        for (quality, size) in [
            (share(ShareResolution::P1080, 30), (1920, 1080)),
            (share(ShareResolution::Source, 60), (3840, 2160)),
            (share(ShareResolution::P1440, 60), (2560, 1440)),
            (share(ShareResolution::P720, 15), (1280, 720)),
            // A portrait window: its shorter side is the width.
            (share(ShareResolution::Source, 30), (1080, 1920)),
        ] {
            let options = share_publish_options(ShareKind::Screen, quality, size, None);
            assert!(options.simulcast, "{size:?}");
            let layers = encodings(ShareKind::Screen, quality, size, None);
            assert_eq!(
                layers.len(),
                2,
                "{size:?}: the chosen layer and one under it"
            );
            let (top, low) = (&layers[0], &layers[1]);
            assert_eq!(top.scale_resolution_down_by, Some(1.0), "{size:?}");
            assert_eq!(top.max_bitrate, Some(quality.bitrate_bps(None)));
            assert_eq!(top.max_framerate, Some(f64::from(quality.fps)));
            let short = f64::from(size.0.min(size.1));
            let low_short = short / low.scale_resolution_down_by.unwrap();
            assert!(
                low_short <= 720.0,
                "{size:?}: the lower layer is {low_short}p"
            );
            assert!(low_short < short, "{size:?}: the lower layer is smaller");
            assert!(low.max_framerate.unwrap() <= 15.0, "{size:?}");
            assert!(low.max_bitrate.unwrap() <= 1_200_000, "{size:?}");
            assert!(low.max_bitrate < top.max_bitrate, "{size:?}");
        }
        // The default 1080p share's lower layer is 720p at 15 fps.
        let layers = encodings(
            ShareKind::Screen,
            share(ShareResolution::P1080, 30),
            (1920, 1080),
            None,
        );
        assert_eq!(layers[1].scale_resolution_down_by, Some(1.5));
        assert_eq!(layers[1].max_framerate, Some(15.0));
        assert_eq!(layers[1].max_bitrate, Some(1_200_000));

        let camera = share_publish_options(
            ShareKind::Camera,
            share(ShareResolution::P720, 30),
            (1280, 720),
            None,
        );
        assert!(!camera.simulcast);
        let layers = encodings(
            ShareKind::Camera,
            share(ShareResolution::P720, 30),
            (1280, 720),
            None,
        );
        assert_eq!(layers.len(), 1);
        // VP8 stays (dilla-sframe/1's prefix rules; no H.264 hardware path in this batch).
        assert_eq!(
            share_publish_options(
                ShareKind::Screen,
                ShareOptions::default(),
                (1920, 1080),
                None
            )
            .video_codec,
            livekit::options::VideoCodec::VP8
        );
    }

    /// The top layer's bitrate is `min(estimate, instance cap)`: Source/60 no longer asks for 19.2 Mb/s on an instance
    /// that allows 8, and the lower layer stays under the top one even under a small cap.
    #[test]
    fn the_bitrate_respects_the_instance_cap() {
        let source60 = share(ShareResolution::Source, 60);
        let top = |cap| encodings(ShareKind::Screen, source60, (3840, 2160), cap)[0].max_bitrate;
        assert_eq!(top(None), Some(19_200_000), "no cap: the estimate");
        assert_eq!(top(Some(8_000_000)), Some(8_000_000));
        assert_eq!(
            top(Some(40_000_000)),
            Some(19_200_000),
            "a cap over the estimate"
        );
        let small = encodings(ShareKind::Screen, source60, (3840, 2160), Some(1_000_000));
        assert_eq!(small[0].max_bitrate, Some(1_000_000));
        assert!(small[1].max_bitrate.unwrap() < 1_000_000);
        // A camera is held to the cap too.
        let camera = encodings(
            ShareKind::Camera,
            share(ShareResolution::P1080, 30),
            (1920, 1080),
            Some(2_000_000),
        );
        assert_eq!(camera[0].max_bitrate, Some(2_000_000));
    }

    /// Under pressure a camera keeps its frame rate (it loses resolution); a screen share balances the two instead of
    /// LiveKit's default for it (keep the resolution, drop to a few fps).
    #[test]
    fn degradation_preference_per_source() {
        let pref = |kind| {
            share_publish_options(kind, ShareOptions::default(), (1920, 1080), None)
                .degradation_preference
        };
        assert_eq!(
            pref(ShareKind::Camera),
            Some(DegradationPreference::MaintainFramerate)
        );
        assert_eq!(
            pref(ShareKind::Screen),
            Some(DegradationPreference::Balanced)
        );
    }

    /// A viewer joins with adaptive stream and dynacast on (the SFU picks a layer per viewer, and a layer no one watches
    /// is not encoded). The Rust SDK reports no viewport, and with adaptive stream the SFU starts a viewer on the LOW
    /// layer: each simulcast video asks for the top one, which the SFU still lowers when the link cannot carry it.
    #[test]
    fn subscribers_use_adaptive_stream_and_dynacast() {
        let mut options = RoomOptions::default();
        subscribe_settings(&mut options);
        assert!(options.auto_subscribe);
        assert!(options.adaptive_stream);
        assert!(options.dynacast);
        assert_eq!(first_quality(true), Some(VideoQuality::High));
        assert_eq!(first_quality(false), None, "one layer: nothing to ask");
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;
    use crate::gate::SensitivityConfig;

    /// Voice activity with the automatic line (the default settings).
    pub(super) const VAD: InputConfig = InputConfig {
        gain: 1.0,
        gate: SensitivityConfig {
            enabled: true,
            auto: true,
            threshold_db: -50.0,
        },
    };
    /// Push to talk: the gate is off.
    const PTT: InputConfig = InputConfig {
        gain: 1.0,
        gate: SensitivityConfig {
            enabled: false,
            auto: true,
            threshold_db: -50.0,
        },
    };

    fn feeder(cfg: InputConfig) -> (Feeder, watch::Sender<InputConfig>) {
        let (feeder, tx, _) = restartable(cfg);
        (feeder, tx)
    }

    /// Task 8: the feeder answers the meter every 100 ms of what is sent (a muted frame reads 0), and a muted
    /// microphone's zeros never light the own ring.
    #[test]
    fn the_feeder_answers_the_meter_every_100_ms_and_a_mute_lights_nothing() {
        let (mut feeder, _tx) = feeder(PTT);
        let mut meter = 0;
        for _ in 0..10 {
            let mut f = vec![8000i16; 480];
            if feeder.frame(&mut f, Voice::Unknown, true).is_some() {
                meter += 1;
            }
            assert!(!feeder.speaking(), "muted: dark");
        }
        assert_eq!(meter, 1);
    }

    /// Test 8 (the own ring, the remote rings' rule): any sent 10 ms frame at or over `RING_RMS` lights it at once, and
    /// it holds 300 ms (30 frames) after the last one; a frame under the line lights nothing.
    #[test]
    fn a_sent_frame_over_the_ring_line_lights_the_own_ring_at_once_and_holds_300_ms() {
        use crate::speaking::RING_RMS;
        let (mut feeder, _tx) = feeder(PTT);
        // Just over the line: -59 dBFS of a constant (its RMS is its value).
        let faint = (RING_RMS * 1.15 * 32768.0) as i16;
        let under = (RING_RMS * 0.8 * 32768.0) as i16;
        // Push to talk sends each frame one frame late (the gate's lookahead): the ring follows the frame sent.
        let mut send = |level: i16| {
            let mut f = vec![level; 480];
            feeder.frame(&mut f, Voice::Unknown, false);
            (f[0], feeder.speaking())
        };
        for _ in 0..20 {
            assert!(!send(under).1, "under the line");
        }
        assert!(!send(faint).1, "not sent yet");
        assert_eq!(
            send(0),
            (faint, true),
            "lit by the one frame, as it is sent"
        );
        for n in 1..30 {
            assert!(send(0).1, "held at {} ms", n * 10);
        }
        assert!(!send(0).1, "dark 300 ms after the frame");
    }

    /// The own ring reads what is sent, after the gate: a closed gate's zeros light nothing, however loud the room.
    #[test]
    fn a_closed_gate_never_lights_the_own_ring() {
        let (mut feeder, _tx) = feeder(VAD);
        for n in 0..100 {
            let mut f: Vec<i16> = (0..480)
                .map(|i| (((n * 480 + i) as f32 * 0.0576).sin() * 10_000.0) as i16)
                .collect();
            feeder.frame(&mut f, Voice::Frame(0.0), false);
            assert!(silent(&f), "the gate sends zeros");
            assert!(!feeder.speaking());
        }
    }

    fn restartable(cfg: InputConfig) -> (Feeder, watch::Sender<InputConfig>, Arc<AtomicBool>) {
        let (tx, rx) = watch::channel(cfg);
        let processor = NoiseProcessor::new(NoiseMode::Off).expect("the off processor");
        let restart = Arc::new(AtomicBool::new(false));
        (
            Feeder::new(processor, None, rx, restart.clone()),
            tx,
            restart,
        )
    }

    /// A deterministic signal source: white noise and a continuous sine, by the frame.
    struct Synth {
        seed: u32,
        n: usize,
    }

    impl Synth {
        fn new() -> Self {
            Self {
                seed: 0x9e37_79b9,
                n: 0,
            }
        }

        /// One frame of white noise at `db` dBFS RMS (a uniform signal's RMS is its peak over the square root of 3).
        fn noise(&mut self, db: f32) -> Vec<i16> {
            let peak = 10f32.powf(db / 20.0) * 3f32.sqrt() * 32767.0;
            (0..FRAME_SAMPLES)
                .map(|_| {
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 17;
                    self.seed ^= self.seed << 5;
                    let u = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                    (u * peak) as i16
                })
                .collect()
        }

        /// One frame of a 440 Hz sine at `amplitude` (0..1), its phase carried on from the frame before.
        fn speech(&mut self, amplitude: f32) -> Vec<i16> {
            let frame = (0..FRAME_SAMPLES)
                .map(|i| {
                    let t = (self.n * FRAME_SAMPLES + i) as f32 / RATE as f32;
                    ((std::f32::consts::TAU * 440.0 * t).sin() * amplitude * 32767.0) as i16
                })
                .collect();
            self.n += 1;
            frame
        }

        /// A keyboard in a quiet room: noise at -60 dB, and every 15th frame a 10 ms click at -50 dB (under the line the
        /// room sets, -45 dB).
        fn keyboard(&mut self, frame: usize) -> Vec<i16> {
            if frame % 15 == 7 {
                self.noise(-50.0)
            } else {
                self.noise(-60.0)
            }
        }

        /// Typing in a quiet room (gpui13 Task 7, Jonas live on 2026-12-05): noise at -60 dB and every 120 ms a key
        /// click, a 2.5 ms burst peaking near -10 dBFS that dies away, well over the line the room sets (-45 dB).
        fn typing(&mut self, frame: usize) -> Vec<i16> {
            let mut out = self.noise(-60.0);
            if frame % 12 == 5 {
                let peak = 10f32.powf(-10.0 / 20.0) * 32767.0;
                for (i, s) in out.iter_mut().skip(144).take(120).enumerate() {
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 17;
                    self.seed ^= self.seed << 5;
                    let u = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                    let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    let decay = (-(i as f32) / 40.0).exp();
                    let click = sign * (0.5 + 0.5 * u.abs()) * peak * decay;
                    *s = (f32::from(*s) + click).clamp(-32768.0, 32767.0) as i16;
                }
            }
            out
        }
    }

    /// A PCM microphone's feeder as a call runs it: `noise` and RNNoise's voice probability, the input stage `cfg`.
    fn detecting_feeder(cfg: InputConfig, noise: NoiseMode) -> Feeder {
        let (_tx, rx) = watch::channel(cfg);
        let processor = NoiseProcessor::new(noise).expect("the noise processor");
        Feeder::new(
            processor,
            Some(VoiceDetector::new()),
            rx,
            Arc::new(AtomicBool::new(false)),
        )
    }

    /// The feeder as a call's microphone runs it by default: Settings -> Voice's defaults (voice activity, the
    /// automatic line, 100 %) on a Lightweight (libwebrtc) microphone, as `call_options(VoiceValues::default())`.
    pub(super) fn default_feeder() -> Feeder {
        detecting_feeder(VAD, NoiseMode::Standard)
    }

    /// tests/data/speech.wav (a person saying "Front Center"; its licence beside it) as 10 ms frames.
    pub(super) fn speech_frames() -> Vec<Vec<i16>> {
        let wav = include_bytes!("../tests/data/speech.wav");
        assert_eq!(&wav[36..40], b"data", "a plain 44-byte WAV header");
        let samples: Vec<i16> = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        samples
            .as_chunks::<FRAME_SAMPLES>()
            .0
            .iter()
            .map(|f| f.to_vec())
            .collect()
    }

    /// After typing, a real voice is sent: the frame RNNoise first hears as a voice opens the gate, and what is sent
    /// starts two frames later (the level stage's lookahead) with the frame 30 ms before it (the onset buffer,
    /// onset-gate.ts), so no word start is clipped and nothing earlier goes out.
    #[test]
    fn a_voice_after_typing_is_sent_within_the_onset_delay_and_the_lookahead() {
        let mut feeder = default_feeder();
        // The same frames through a second, identical chain, to find what the feeder's own chain hears.
        let mut probe = NoiseProcessor::new(NoiseMode::Standard).expect("the standard processor");
        let mut detector = VoiceDetector::new();
        let mut hear = |frame: &[i16]| {
            let mut f = frame.to_vec();
            probe.process(&mut f).expect("processed");
            let p = detector.probability(&f);
            (f, p)
        };
        let mut synth = Synth::new();
        let typing: Vec<Vec<i16>> = (0..200).map(|f| synth.typing(f)).collect();
        for f in &typing {
            hear(f);
        }
        assert!(
            send(&mut feeder, &typing)[100..].iter().all(|f| silent(f)),
            "typing is not sent"
        );
        let speech = speech_frames();
        let heard: Vec<(Vec<i16>, f32)> = speech.iter().map(|f| hear(f)).collect();
        let first = heard
            .iter()
            .position(|(_, p)| *p >= crate::voice::OPEN_AT)
            .expect("RNNoise hears the voice");
        assert!(
            first >= crate::voice::ONSET_FRAMES,
            "the voice starts {first} frames in"
        );
        let sent = send(&mut feeder, &speech);
        assert!(
            sent[..first + LOOKAHEAD].iter().all(|f| silent(f)),
            "nothing is sent before the voice is heard"
        );
        // Whole, but for the stage's 16-bit round trip (x / 32768 * 32767): the onset buffer's frames, from the one
        // 30 ms before the voice was heard, leave two frames after it was.
        for k in 0..crate::voice::ONSET_FRAMES {
            let whole = sent[first + LOOKAHEAD + k]
                .iter()
                .zip(&heard[first + k - crate::voice::ONSET_FRAMES].0)
                .all(|(a, b)| (i32::from(*a) - i32::from(*b)).abs() <= 1);
            assert!(whole, "the onset buffer's frame {k} goes out whole");
        }
        let voiced = heard
            .iter()
            .filter(|(_, p)| *p >= crate::voice::OPEN_AT)
            .count();
        // The last frames are still in the buffers when the recording ends.
        let out =
            sent.iter().filter(|f| !silent(f)).count() + crate::voice::ONSET_FRAMES + LOOKAHEAD;
        assert!(
            out >= voiced,
            "{out} frames sent of a recording RNNoise hears as a voice in {voiced}"
        );
    }

    /// Fail closed (rnnoise-worklet.ts: "VAD has no voice probability until RNNoise loads"): without a probability voice
    /// activity sends nothing, a voice included; push to talk needs none.
    #[test]
    fn without_a_voice_probability_voice_activity_sends_nothing() {
        let speech = speech_frames();
        let (mut vad, _tx) = feeder(VAD);
        for frame in &speech {
            let mut out = frame.clone();
            vad.frame(&mut out, Voice::Unknown, false);
            assert!(silent(&out), "a frame was sent without a voice probability");
        }
        let (mut ptt, _tx) = feeder(PTT);
        for k in 0..speech.len() {
            let mut out = speech[k].clone();
            ptt.frame(&mut out, Voice::Unknown, false);
            if k > 0 {
                assert_eq!(out, speech[k - 1], "push to talk sends frame {}", k - 1);
            }
        }
    }

    /// Push to talk bypasses every gate: with RNNoise running, typing is sent while the key is held.
    #[test]
    fn push_to_talk_sends_typing_while_held() {
        let mut feeder = detecting_feeder(PTT, NoiseMode::Off);
        let mut synth = Synth::new();
        let typing: Vec<Vec<i16>> = (0..100).map(|f| synth.typing(f)).collect();
        let mut sent = Vec::new();
        for frame in &typing {
            let mut out = frame.clone();
            // No probability given: the feeder's own detector takes it, as for an application's microphone.
            feeder.frame(&mut out, Voice::Unknown, false);
            sent.push(out);
        }
        for k in 1..typing.len() {
            assert_eq!(sent[k], typing[k - 1], "frame {} sent", k - 1);
        }
    }

    /// Enhanced (deepfilter-worker.ts with lookahead-gate.ts): the probability of the raw frame ahead of DeepFilterNet3
    /// decides, one frame late; typing is not sent and a voice is.
    #[test]
    fn enhanced_gates_on_the_raw_voice_ahead_of_the_model() {
        let mut feeder = detecting_feeder(VAD, NoiseMode::Enhanced);
        let mut synth = Synth::new();
        let typing: Vec<Vec<i16>> = (0..200).map(|f| synth.typing(f)).collect();
        let sent = send(&mut feeder, &typing);
        let typed = sent.iter().filter(|f| !silent(f)).count();
        assert!(
            typed * 100 <= sent.len() * 5,
            "{typed} frames of typing sent"
        );
        let speech = speech_frames();
        let sent = send(&mut feeder, &speech);
        let spoken = sent.iter().filter(|f| !silent(f)).count();
        assert!(
            spoken >= speech.len() / 4,
            "{spoken} of {} frames of a voice sent",
            speech.len()
        );
    }

    /// gpui13 Task 7 (Jonas, live on 2026-12-05: "we hear noise from the keyboards without the other person lighting up
    /// as sending"): key clicks over the level line, faster than its 400 ms hold, are not sent. Only a voice opens voice
    /// activity, as RNNoise's voice probability did in the web client (gate.ts `VoiceGate`).
    #[test]
    fn key_clicks_over_the_line_are_not_sent() {
        let mut feeder = default_feeder();
        let mut synth = Synth::new();
        let typing: Vec<Vec<i16>> = (0..300).map(|f| synth.typing(f)).collect();
        let loudest = typing
            .iter()
            .map(|f| crate::gate::db_of(frame_rms(f)))
            .fold(f32::MIN, f32::max);
        assert!(
            loudest > -30.0,
            "the clicks are over any automatic line: {loudest} dB"
        );
        let sent = send(&mut feeder, &typing);
        let silent_frames = sent.iter().filter(|f| silent(f)).count();
        assert!(
            silent_frames * 100 >= sent.len() * 95,
            "{} of {} frames of typing were sent",
            sent.len() - silent_frames,
            sent.len()
        );
        assert!(
            sent[100..].iter().all(|f| silent(f)),
            "typing is not sent once the room is measured"
        );
    }

    /// How many frames late the level stage sends a frame while a gate runs (it opens on the second of two loud
    /// frames, and the first is sent whole).
    const LOOKAHEAD: usize = 2;

    /// The voice gate open throughout for a feeder without a detector of its own: a probability of 1 ahead of each frame
    /// adds no onset delay, so a test of the level gate sees it alone (from the second frame on).
    const VOICED: Voice = Voice::Ahead(1.0);

    /// Runs `input` through the feeder unmuted, each frame [`VOICED`] (a feeder with a detector takes its own
    /// probability); answers what is sent, frame by frame.
    pub(super) fn send(feeder: &mut Feeder, input: &[Vec<i16>]) -> Vec<Vec<i16>> {
        input
            .iter()
            .map(|frame| {
                let mut out = frame.clone();
                feeder.frame(&mut out, VOICED, false);
                out
            })
            .collect()
    }

    pub(super) fn silent(frame: &[i16]) -> bool {
        frame.iter().all(|s| *s == 0)
    }

    /// Room noise and soft keyboard clicks under the line are never sent: every frame is silence (which the encoder's DTX
    /// turns into no packet at all), and the level the own tile reads is 0. RNNoise takes this white noise with its
    /// bursts for a voice after a while; the level gate in series still keeps it out, its line the room's floor plus
    /// its margin.
    #[test]
    fn room_noise_alone_is_sent_as_silence() {
        let mut feeder = detecting_feeder(VAD, NoiseMode::Off);
        let mut synth = Synth::new();
        let mut levels = Vec::new();
        for frame in 0..200 {
            let mut samples = synth.keyboard(frame);
            assert!(!silent(&samples));
            // No probability given: the feeder's own detector takes it, as for an application's microphone.
            if let Some(level) = feeder.frame(&mut samples, Voice::Unknown, false) {
                levels.push(level);
            }
            assert!(silent(&samples), "frame {frame} was sent");
        }
        assert_eq!(levels, vec![0.0; 20], "the level of what is sent");
    }

    /// With the voice gate open, speech over the line opens the level gate at its second frame, and its first frame is
    /// sent whole two frames late (the lookahead): no word start is clipped. After the speech the gate holds 400 ms,
    /// then the room is silence again.
    #[test]
    fn speech_level_opens_the_gate() {
        let (mut feeder, _tx) = feeder(VAD);
        let mut synth = Synth::new();
        let room: Vec<Vec<i16>> = (0..100).map(|f| synth.keyboard(f)).collect();
        assert!(send(&mut feeder, &room).iter().all(|f| silent(f)));
        // About -23 dBFS: well over the room's line.
        let speech: Vec<Vec<i16>> = (0..50).map(|_| synth.speech(0.1)).collect();
        let sent = send(&mut feeder, &speech);
        // The second speech frame opens the gate and sends the delayed room frame as the ramp opens; every later one
        // sends the speech frame two before it, whole.
        for k in LOOKAHEAD..speech.len() {
            assert_eq!(
                sent[k],
                speech[k - LOOKAHEAD],
                "speech frame {} sent whole",
                k - LOOKAHEAD
            );
        }
        // Quiet again: the hold keeps the gate open 400 ms, the 60 ms release ramps it down, then nothing is sent.
        let after: Vec<Vec<i16>> = (0..100).map(|_| synth.noise(-60.0)).collect();
        let sent = send(&mut feeder, &after);
        assert!(!silent(&sent[5]), "the hold sends the room for 400 ms");
        assert!(
            !silent(&sent[35]),
            "a soft word ending 350 ms on is still sent"
        );
        assert!(
            sent[50..].iter().all(|f| silent(f)),
            "closed after the hold"
        );
    }

    /// Under push to talk the gate is off: the key governs the microphone, and the room is sent while it is held.
    #[test]
    fn ptt_mode_bypasses_the_gate() {
        let (mut feeder, _tx) = feeder(PTT);
        let mut synth = Synth::new();
        let room: Vec<Vec<i16>> = (0..100).map(|f| synth.keyboard(f)).collect();
        let sent = send(&mut feeder, &room);
        for k in 1..room.len() {
            assert_eq!(sent[k], room[k - 1], "frame {} sent", k - 1);
        }
    }

    /// The mute wins over everything: a muted frame is silence whatever the gate says, and nothing captured before the
    /// mute is sent after it (the lookahead frame is dropped).
    #[test]
    fn a_muted_frame_is_silence_and_the_frame_before_the_mute_is_never_sent() {
        let (mut feeder, _tx) = feeder(PTT);
        let mut synth = Synth::new();
        let mut before = synth.speech(0.1);
        feeder.frame(&mut before, VOICED, false);
        let mut muted = synth.speech(0.1);
        feeder.frame(&mut muted, VOICED, true);
        assert!(silent(&muted));
        let mut first = synth.speech(0.1);
        feeder.frame(&mut first, VOICED, false);
        assert!(
            silent(&first),
            "the frame from before the mute is not sent after it"
        );
    }

    /// A switch to another input (input-stage-worklet.ts `restart`): the new room is measured from the start, so the
    /// automatic line follows a noisier input within its first 100 ms instead of creeping up at 3 dB a second while the
    /// old room's floor stays in the window; and nothing from before the switch is sent after it.
    #[test]
    fn a_switched_input_measures_its_room_again() {
        let (mut feeder, _tx, restart) = restartable(VAD);
        let mut synth = Synth::new();
        let quiet: Vec<Vec<i16>> = (0..100).map(|_| synth.noise(-80.0)).collect();
        send(&mut feeder, &quiet);
        let quiet_line = feeder.stage.threshold();
        assert!(quiet_line <= -38.0, "a quiet room's line: {quiet_line}");
        restart.store(true, Ordering::SeqCst);
        let noisy: Vec<Vec<i16>> = (0..10).map(|_| synth.noise(-50.0)).collect();
        let sent = send(&mut feeder, &noisy);
        assert!(sent.iter().all(|f| silent(f)), "the new room is not sent");
        let line = feeder.stage.threshold();
        assert!((line + 32.0).abs() <= 1.0, "the new room's line: {line}");
        assert!(!restart.load(Ordering::SeqCst), "the switch was taken up");
    }

    /// A new input setting (a manual line lowered from 0 dB to -100 dB, then the input volume) applies from the next
    /// frame, in the call.
    #[test]
    fn a_new_input_setting_applies_at_the_next_frame() {
        let line = |threshold_db| InputConfig {
            gain: 1.0,
            gate: SensitivityConfig {
                enabled: true,
                auto: false,
                threshold_db,
            },
        };
        let (mut feeder, tx) = feeder(line(0.0));
        let mut synth = Synth::new();
        let speech: Vec<Vec<i16>> = (0..20).map(|_| synth.speech(0.1)).collect();
        assert!(
            send(&mut feeder, &speech).iter().all(|f| silent(f)),
            "under a 0 dB line"
        );
        tx.send_replace(line(-100.0));
        let speech: Vec<Vec<i16>> = (0..3).map(|_| synth.speech(0.1)).collect();
        let sent = send(&mut feeder, &speech);
        assert_eq!(sent[1], speech[0], "sent from the frame after the change");
        // The input volume: 50 % halves what is sent.
        tx.send_replace(InputConfig {
            gain: 0.5,
            ..line(-100.0)
        });
        let speech: Vec<Vec<i16>> = (0..3).map(|_| synth.speech(0.1)).collect();
        let sent = send(&mut feeder, &speech);
        let peak = |f: &[i16]| f.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        let ratio = f32::from(peak(&sent[2])) / f32::from(peak(&speech[1]));
        assert!((ratio - 0.5).abs() < 0.01, "{ratio}");
    }
}

#[cfg(test)]
mod strict_gate_tests;

#[cfg(test)]
mod late_tests;

#[cfg(test)]
mod switch_tests;

#[cfg(test)]
mod stop_tests;
