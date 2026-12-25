//! Android only: keeps the `Java_livekit_org_webrtc_*` functions of LiveKit's library in ours, and exported, so its Java
//! classes find them. `webrtc-sys`'s own build script asks for the same, but cargo gives a script's link arguments to its
//! own package only.

use std::{env, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LK_CUSTOM_WEBRTC");
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    // configure_jni_symbols() downloads the library, without a digest check, when this names no folder. This covers that call
    // only: webrtc-sys's own build script may run first, and m0calls (scripts/env.sh) is what stops that one.
    let library = env::var_os("LK_CUSTOM_WEBRTC").unwrap_or_default();
    assert!(
        Path::new(&library).join("lib/libwebrtc.a").is_file(),
        "LK_CUSTOM_WEBRTC names no WebRTC library: scripts/fetch-webrtc.sh, then scripts/env-android.sh"
    );
    webrtc_sys_build::configure_jni_symbols().expect("the Java symbols of LiveKit's library");
}
