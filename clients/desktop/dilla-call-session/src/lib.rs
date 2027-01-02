//! One call driver for every client (phone voice plan, section 2): the parts of a call's media session that need
//! neither a window nor a share, moved (not copied) out of dilla-desktop's `screens/voice/session.rs`. The desktop
//! and the phones join only through `Client::voice().join`; what the client hands the media layer ([`MediaLink`]) is
//! followed here: its epochs into the media ([`feed_epochs`]), the person's switches into the call's
//! [`MuteSwitch`] ([`follow_call`], closed on every way out), who speaks ([`speaking_set`]), and the join's end
//! ([`until_over`]). `scripts/check-one-call-driver.mjs` keeps it the only copy.
//!
//! The audio loop itself is [`CallSession`] ([`session`]): one per process, on a runtime of its own, behind a
//! [`Platform`] (the microphone's permission, push to talk or not, the platform's hold, route changes, the input stage).
//! Its features, both off by default (the phones' build): `share` (camera and screen shares, their sound, the video
//! frames) and `sounds` (the soundboard and the About theme in the call's speaker mix); the desktop turns both on.
//!
//! [`MediaLink`]: dilla_client::features::voice::MediaLink
//! [`MuteSwitch`]: dilla_media::MuteSwitch

pub mod conn;
mod epochs;
mod link;
mod mic;
mod platform;
pub mod session;
mod speaking;
pub mod stats_report;

// apply_epoch, follow_mute, drive, mic_open and speaking_due stay inside the crate until S2's driver needs them outside.
pub use epochs::{MediaSlot, feed_epochs, token_of};
pub use link::{CallOver, is_current, same_join, session_closed, superseded, until_over};
pub use mic::{MicInputs, follow_apart, follow_call, mic_want, own_gate, own_switches};
pub use platform::{Platform, PlatformControls};
pub use session::{CallSession, Parts};
#[cfg(feature = "sounds")]
pub use session::{CallSounds, SoundArm, ThemeWatch};
#[cfg(feature = "share")]
pub use session::{ShareParts, VideoFeed};
pub use speaking::{hex, publish_speaking, speaking_set, unhex};

#[cfg(test)]
mod test_support {
    use std::sync::Arc;

    use dilla_client::features::voice::MediaLink;
    use tokio::sync::watch;
    use zeroize::Zeroizing;

    /// The call `call_id` as the client hands it to the media layer.
    pub(crate) fn media_link(call_id: [u8; 16]) -> Arc<MediaLink> {
        Arc::new(MediaLink {
            channel: dilla_client::state::ChannelId([1; 16]),
            call_id,
            group_id: [3; 16],
            url: String::new(),
            token: Zeroizing::new(String::new()),
            ice_servers: Vec::new(),
            max_share_bitrate_bps: None,
            epochs: watch::channel(None).1,
        })
    }

    /// `link` again with a new token, within the same join.
    pub(crate) fn renewed(link: &MediaLink) -> Arc<MediaLink> {
        Arc::new(MediaLink {
            channel: link.channel,
            call_id: link.call_id,
            group_id: link.group_id,
            url: link.url.clone(),
            token: Zeroizing::new("renewed".to_owned()),
            ice_servers: Vec::new(),
            max_share_bitrate_bps: None,
            epochs: link.epochs.clone(),
        })
    }
}

/// A build with the test hooks says so (scripts/check-engine-so.sh refuses a phone library that exports it): this crate's
/// `test-hooks` feature is on. Never called.
#[cfg(feature = "test-hooks")]
#[allow(unsafe_code)] // only a symbol's name, in a build that never ships
#[unsafe(no_mangle)]
pub extern "C" fn dilla_testing_build_call_session_hooks() {}
#[cfg(feature = "test-hooks")]
dilla_media::testing_build_string!(b"DILLA_TESTING_BUILD dilla-call-session test-hooks");

/// A build with the test hooks says so (scripts/check-engine-so.sh refuses a phone library that exports it): this crate's
/// `testing` feature is on. Never called.
#[cfg(feature = "testing")]
#[allow(unsafe_code)] // only a symbol's name, in a build that never ships
#[unsafe(no_mangle)]
pub extern "C" fn dilla_testing_build_call_session() {}
#[cfg(feature = "testing")]
dilla_media::testing_build_string!(b"DILLA_TESTING_BUILD dilla-call-session testing");
