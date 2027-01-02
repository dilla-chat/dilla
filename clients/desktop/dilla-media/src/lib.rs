//! Voice media for the desktop client: a LiveKit call whose every frame is `dilla-sframe/1`
//! (protocol/05), sealed and opened by `dilla_core::sframe` behind the encoded-frame hook of the
//! vendored webrtc-sys (`core/vendor/webrtc-sys`, `dilla_transform`).
//!
//! - [`Call::join`] connects to the call's LiveKit room with the token dillad minted for this
//!   device, installs every epoch key the call group hands it ([`EpochKeys`]) and publishes the
//!   microphone; [`Call::set_mic`], [`Call::set_muted`], [`Call::leave`],
//!   [`Call::remote_audio_levels`].
//! - [`transform`]: the per-frame transform (the browser media worker's pipeline in Rust).
//! - [`devices`]: the microphones and speakers (cpal), listing and watching.
//! - [`capture`], [`playout`], [`apm`]: the device microphone and speaker with echo cancellation
//!   (libwebrtc's audio processing module, the render side fed by the speaker), and the enhanced
//!   noise mode on the device microphone.
//! - [`speaking`]: the speaking ring's rule, one for every ring: what is played (or sent) over -60 dBFS lights it.
//! - [`resample`]: the streaming linear resampler the devices and the soundboard's clips share.
//! - [`noise`]: the microphone's noise suppression modes (off, standard, enhanced).
//! - [`stop`]: a camera, a screen share or an application's sound that stops itself at the press of its stop.
//! - [`gate`], [`voice`]: the microphone's input stage: voice activity on RNNoise's voice probability, then the level
//!   gate.
//!
//! Fail closed everywhere: no PeerConnection exists without the hook, a frame that cannot be sealed
//! is dropped, a frame that does not authenticate is never decoded.

pub mod apm;
#[cfg(feature = "app-audio")]
pub mod app_audio;
mod backlog;
pub mod capture;
pub mod capture_source;
mod conn_stats;
pub mod devices;
pub mod ffi;
pub mod gate;
pub mod noise;
mod pacing;
pub mod playout;
#[cfg(feature = "testing")]
pub mod probe;
pub mod resample;
pub mod ring;
pub mod room;
pub mod sources;
pub mod speaking;
pub mod stop;
pub mod tls;
pub mod transform;
pub mod voice;

pub use capture_source::{
    CaptureSource, Frame, PixelFormat, Pull, ShareKind, ShareOptions, ShareResolution, TestPattern,
};
pub use conn_stats::*;
pub use livekit::webrtc::peer_connection_factory::IceServer;
pub use room::{
    AUDIBLE_RMS, AudioEdge, Call, CallOptions, LinkRead, LiveKitToken, LocalVideos, Mic, MicSwitch,
    MuteSwitch, Preview, RemoteFrame, RemoteLevels, RemoteVideos, RoomCloses, RoomEnd,
    SELF_VIEW_FPS, StreamKey, gain_group, heard,
};

/// Which device an event is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The microphone.
    Input,
    /// The speaker.
    Output,
}

/// Something the audio devices did that the user should see (never swallowed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaEvent {
    /// `NoiseMode::Enhanced` was asked for but its model did not load: `Standard` runs instead.
    EnhancedUnavailable,
    /// The microphone ([`Side::Input`]) or speaker ([`Side::Output`]) went away (or was never there) and the system
    /// default took over.
    DevicesChanged(Side),
    /// The speaker the person picked could not be opened (a call's saved output at the join, or a pick during the
    /// call): the system default plays instead. Nothing went away, so this is not
    /// [`DevicesChanged`](Self::DevicesChanged).
    SpeakerNotOpened,
    /// A stream on "System default" moved with the system default (the person picked another default in the desktop's
    /// sound settings). Nothing failed: no notice is shown.
    DefaultFollowed,
    /// The microphone is gone and there is no default to take over: nothing is captured.
    MicLost,
    /// The speaker is gone and there is no default to take over: nothing is played.
    SpeakerLost,
    /// The enhanced noise processor failed on a frame: that frame was silenced.
    EnhancedFailed,
    /// The room's connection dropped and the SDK is reconnecting (connection statistics: the pill says "Connecting").
    /// No notice is shown.
    Reconnecting,
    /// The room's connection came back after [`Reconnecting`](Self::Reconnecting): one reconnect counted.
    Reconnected,
}

/// The call group's media keys, as `ClientCore::call_media_epoch` gives them for each epoch.
pub trait EpochKeys: Send + Sync {
    /// Registers `f`, called with `(epoch, &base_key, roster as (leaf, device_id), own_leaf)` for
    /// the current epoch at once (when one is known) and then for every later one. The call stops
    /// publishing until the first call.
    #[allow(clippy::type_complexity)]
    fn on_epoch(&self, f: Box<dyn Fn(u64, &[u8; 16], Vec<(u16, [u8; 16])>, u16) + Send + Sync>);

    /// As [`on_epoch`](EpochKeys::on_epoch), for a registration that ends: `f` answers false once
    /// its call has ended, and an implementation that can drops it then ([`EpochFeed`] does). The
    /// default keeps it registered and ignores the answer.
    #[allow(clippy::type_complexity)]
    fn on_epoch_while(
        &self,
        f: Box<dyn Fn(u64, &[u8; 16], Vec<(u16, [u8; 16])>, u16) -> bool + Send + Sync>,
    ) {
        self.on_epoch(Box::new(move |e, k, r, l| {
            f(e, k, r, l);
        }));
    }
}

type EpochCallback = Box<dyn Fn(u64, &[u8; 16], Vec<(u16, [u8; 16])>, u16) + Send + Sync>;
type WhileCallback = Box<dyn Fn(u64, &[u8; 16], Vec<(u16, [u8; 16])>, u16) -> bool + Send + Sync>;

/// One epoch's media keys: `ClientCore::call_media_epoch` decoded (dilla-client's `calls`).
#[derive(Clone)]
pub struct MediaEpoch {
    pub epoch: u64,
    pub base_key: zeroize::Zeroizing<[u8; 16]>,
    pub roster: Vec<(u16, [u8; 16])>,
    pub own_leaf: u16,
}

/// The plain [`EpochKeys`]: whoever follows the call group (dilla-client's call controller)
/// [`publish`](EpochFeed::publish)es each epoch, and every registered call installs it. A call that
/// registers late gets the newest epoch at once. Epochs only move forward: an older one is ignored.
#[derive(Default)]
pub struct EpochFeed {
    inner: std::sync::Mutex<(Option<MediaEpoch>, Vec<WhileCallback>)>,
}

impl EpochFeed {
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::default()
    }

    pub fn publish(&self, epoch: MediaEpoch) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.0.as_ref().is_some_and(|e| e.epoch >= epoch.epoch) {
            return;
        }
        // A registration whose call has ended answers false and is dropped.
        let (_, callbacks) = &mut *inner;
        callbacks.retain(|f| {
            f(
                epoch.epoch,
                &epoch.base_key,
                epoch.roster.clone(),
                epoch.own_leaf,
            )
        });
        inner.0 = Some(epoch);
    }

    /// How many registrations are live.
    pub fn registrations(&self) -> usize {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).1.len()
    }

    /// The newest epoch published.
    pub fn current(&self) -> Option<u64> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .0
            .as_ref()
            .map(|e| e.epoch)
    }
}

impl EpochKeys for EpochFeed {
    fn on_epoch(&self, f: EpochCallback) {
        self.on_epoch_while(Box::new(move |e, k, r, l| {
            f(e, k, r, l);
            true
        }));
    }

    fn on_epoch_while(&self, f: WhileCallback) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = &inner.0
            && !f(e.epoch, &e.base_key, e.roster.clone(), e.own_leaf)
        {
            return;
        }
        inner.1.push(f);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// Another encoded-frame hook was installed in this process first.
    #[error("E_DILLA_HOOK: another frame hook owns this process")]
    Hook,
    /// Another call is live in this process (one publisher per device and call, protocol/05 N2).
    #[error("E_CALL_BUSY: another call is live in this process")]
    Busy,
    /// The call has ended.
    #[error("E_CALL_CLOSED: the call has ended")]
    Closed,
    /// A transformer handle was bound twice.
    #[error("E_ALREADY_BOUND: transformer {0} is already bound")]
    AlreadyBound(u64),
    /// A key could not be installed.
    #[error("E_KEYS: {0}")]
    Keys(String),
    /// No key arrived in time: nothing was published.
    #[error("E_NO_EPOCH: no media key arrived")]
    NoEpoch,
    /// LiveKit refused or lost the connection.
    #[error("E_ROOM: {0}")]
    Room(String),
    /// An audio device or processor failed.
    #[error("E_AUDIO: {0}")]
    Audio(String),
    /// The request is not possible on this call (for example switching between microphone kinds,
    /// which would replace a sender's transformer).
    #[error("E_UNSUPPORTED: {0}")]
    Unsupported(String),
}

impl MediaError {
    /// The stable code for a log line: only the `E_*` code, never the text after it (a room's or a device's
    /// message may carry an address, a device name, a track name or a path).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Hook => "E_DILLA_HOOK",
            Self::Busy => "E_CALL_BUSY",
            Self::Closed => "E_CALL_CLOSED",
            Self::AlreadyBound(_) => "E_ALREADY_BOUND",
            Self::Keys(_) => "E_KEYS",
            Self::NoEpoch => "E_NO_EPOCH",
            Self::Room(_) => "E_ROOM",
            Self::Audio(_) => "E_AUDIO",
            Self::Unsupported(_) => "E_UNSUPPORTED",
        }
    }
}

#[cfg(test)]
mod code_tests {
    use super::MediaError;

    /// Every variant has a stable `E_*` code, and the text a variant carries never reaches it.
    #[test]
    fn every_media_error_has_a_code() {
        let all = [
            MediaError::Hook,
            MediaError::Busy,
            MediaError::Closed,
            MediaError::AlreadyBound(7),
            MediaError::Keys("k".into()),
            MediaError::NoEpoch,
            MediaError::Room("r".into()),
            MediaError::Audio("a".into()),
            MediaError::Unsupported("u".into()),
        ];
        for e in &all {
            assert!(e.code().starts_with("E_"), "{e:?}");
        }
        assert_eq!(
            MediaError::Room("secret track name".into()).code(),
            "E_ROOM"
        );
    }
}

/// A build with the test hooks says so (scripts/check-engine-so.sh refuses a phone library that exports it): this crate's
/// `testing` feature is on. Never called.
#[cfg(feature = "testing")]
#[allow(unsafe_code)] // only a symbol's name, in a build that never ships
#[unsafe(no_mangle)]
pub extern "C" fn dilla_testing_build_media() {}

/// The same in an iPhone app, which links with dead-stripping and exports nothing, so a `dilla_testing_build_*` marker is gone
/// from it: a string in a section Apple's linker keeps whatever refers to it (`no_dead_strip`).
/// clients/ios/scripts/check-release.sh refuses an app that holds `DILLA_TESTING_BUILD`. Give it a byte string that starts so
/// and names the crate and the feature, under that feature's `cfg`.
#[doc(hidden)]
#[macro_export]
macro_rules! testing_build_string {
    ($text:literal) => {
        const _: () = {
            #[allow(unsafe_code)] // Apple's link_section
            #[used]
            #[cfg_attr(
                target_vendor = "apple",
                unsafe(link_section = "__DATA,__dilla_testing,regular,no_dead_strip")
            )]
            static KEPT: [u8; $text.len()] = *$text;
        };
    };
}

#[cfg(feature = "testing")]
testing_build_string!(b"DILLA_TESTING_BUILD dilla-media testing");
