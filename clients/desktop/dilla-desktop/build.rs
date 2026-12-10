//! The app links dilla-media, whose LiveKit libwebrtc needs `-ObjC` on macOS to keep its Objective-C
//! categories; a dependency's `rustc-link-arg` does not reach this package's binary, so it is set here.
//!
//! On Windows the exe carries the Dilla icon as an `RT_GROUP_ICON` with id 1 (windows/dilla.rc): GPUI's window
//! class loads id 1, and Explorer, the Start-menu shortcut and Add/Remove Programs read the exe's lowest icon id.
//! The target decides, not the host, so a cross check on Linux compiles the resource only for a Windows target.
fn main() {
    println!("cargo:rerun-if-changed=windows/dilla.rc");
    println!("cargo:rerun-if-changed=../assets/brand/dilla.ico");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => println!("cargo:rustc-link-arg=-ObjC"),
        Ok("windows") => embed_resource::compile("windows/dilla.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embedding the Dilla icon (windows/dilla.rc) failed"),
        _ => {}
    }
}
