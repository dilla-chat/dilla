# dilla desktop (GPUI preview)

Native Rust/GPUI desktop client — see `docs/superpowers/specs/2026-11-12-gpui-desktop-design.md`.

Crates: `dilla-client` (store, keychain, HTTP, gateway, sync, calls), `dilla-media` (LiveKit Rust SDK with
`dilla-sframe/1`), `dilla-desktop-ui` (Signal tokens, fonts, icons, components), `dilla-desktop` (the app),
`parity` (the golden-screen harness: it draws a fixture with the app and compares the frame with its reference; see
[docs/dev/testing.md](../../docs/dev/testing.md)).

## Windows

Windows installs from the Microsoft Store: <https://apps.microsoft.com/detail/9MVL8G660SP7>. Until the Store listing
is live (the release notes say when), install the setup file from the release page.

## Releasing

Alphas are released from a `desktop-v<X.Y.Z>-alpha.<N>` tag by `.github/workflows/desktop-release.yml` and `desktop-sign.yml`;
see [RELEASING.md](../../RELEASING.md). The packaging inputs (desktop entry, metainfo, icons, nfpm config, AppRun) are in
`packaging/linux/`.

## Building

- **Linux:** clang 21 or newer (LiveKit's prebuilt libwebrtc ships a hermetic libc++ that needs it):
  `CC=clang-21 CXX=clang++-21 cargo run -p dilla-desktop`. X11 and Wayland dev packages: see
  `.github/workflows/desktop-gpui.yml`.
- **macOS:** Xcode with its Metal Toolchain, which GPUI compiles its shaders with (a separate download in recent Xcode
  versions: `xcodebuild -downloadComponent MetalToolchain`, once); `dilla-media` and `dilla-desktop` pass `-ObjC` to the linker in their build scripts.
- **Windows:** libwebrtc uses the static MSVC runtime, so build with
  `$env:RUSTFLAGS="-C target-feature=+crt-static"; cargo run -p dilla-desktop`
  (`.cargo/config.toml` deliberately carries no rustflags).
