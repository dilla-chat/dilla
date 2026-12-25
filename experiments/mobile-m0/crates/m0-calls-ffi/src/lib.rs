//! `dilla-media` behind UniFFI, for Swift and Kotlin. Its functions come in Task 12c; so far it proves the link, and of the
//! join path only: connect, microphone, playout, received video, leave. Nothing calls the other async functions of a call
//! (`publish_video`, `link`, `set_mic`, `set_speaker`, …), so no code is made for them and the link says nothing about them.

#[cfg(target_os = "android")]
pub mod android;

/// Holds the join path in the library until Task 12c exports a call: nothing else reaches `dilla-media` yet, and what
/// nothing reaches is dropped before the linker would miss a symbol of it. Task 12c removes this.
#[used]
static CALL_IS_LINKED: fn(
    dilla_media::LiveKitToken,
    std::sync::Arc<dyn dilla_media::EpochKeys>,
) -> JoinedCall = |token, keys| Box::pin(dilla_media::Call::join(token, keys));

type JoinedCall =
    std::pin::Pin<Box<dyn Future<Output = Result<dilla_media::Call, dilla_media::MediaError>>>>;
