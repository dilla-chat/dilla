//! With `voice`, LiveKit's prebuilt libwebrtc defines Objective-C categories that Apple's linker keeps only with `-ObjC`:
//! without them the first PeerConnectionFactory aborts ("unrecognized selector" in `MaxSupportedLevelForProfile`, the
//! video encoder factory's codecs, even for a voice-only call). A dependency's `rustc-link-arg` reaches only that
//! package's own targets, so this crate's tests and binaries (tests/voice_live.rs on a Mac) need it here, as dilla-media's
//! and dilla-desktop's build scripts do. The iPhone app links the static library itself: its flag is the Xcode project's
//! (clients/ios/App/project.yml).
fn main() {
    let apple = matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("macos" | "ios")
    );
    if apple && std::env::var_os("CARGO_FEATURE_VOICE").is_some() {
        println!("cargo:rustc-link-arg=-ObjC");
    }
}
