# Vendored crates

Third-party crates that dilla builds from a patched copy, through `[patch.crates-io]` in the root
`Cargo.toml`. Each copy is the published crate as it was downloaded from crates.io, minus the
registry's `.cargo-ok` and `Cargo.lock`, plus the changes listed below. Every change is marked
`DILLA PATCH` in the source. The directory is excluded from the workspace, so `cargo fmt`, `cargo
clippy` and the workspace lints do not touch it.

## libsqlite3-sys 0.39.1

Upstream: <https://github.com/rusqlite/rusqlite> (`libsqlite3-sys/`; `.cargo_vcs_info.json` has the
commit). MIT.

Two changes. The second is what the native store builds with today.

### 2. `bundled-sqlite3mc`: SQLite3 Multiple Ciphers, no OpenSSL (Task 6b, 2026-11-12)

A new feature, `bundled-sqlite3mc = ["bundled", "dep:sqlite3mc-src"]`, with the build-dependency
`sqlite3mc-src = "=206.1.0"` (SQLite3MC 2.6.1 on SQLite 3.54.0; MIT, with the CC0-1.0 / Unlicense
parts `deny.toml` already allows for that crate). It is the same release, from the same crate,
that the browser core compiles through sqlite-wasm-rs 0.6.3, so the native and browser stores are
one cipher implementation. Edits, all marked `DILLA PATCH`:

- `Cargo.toml` and `Cargo.toml.orig`: the feature and the optional build-dependency.
- `build.rs`:
  - a `compile_error!` when `bundled-sqlcipher` and `bundled-sqlite3mc` are both on (one SQLite
    per binary);
  - `build_bundled` compiles `sqlite3mc_src::source_dir()/sqlite3mc_amalgamation.c` instead of
    `sqlite3/sqlite3.c`, with the usual bundled flags plus `-DCODEC_TYPE=CODEC_TYPE_CHACHA20` (the
    default cipher), `-DSQLITE3MC_SECURE_MEMORY=1` (makes `PRAGMA memory_security = fill`
    available: freed SQLite memory is wiped; sqlite3mc has no mlock), `-DSQLITE_TEMP_STORE=2` and
    `-DHAVE_STDINT_H=1`. The crypto is sqlite3mc's own C code; nothing links OpenSSL or a system
    crypto library (`cargo tree -i openssl-sys` is empty).

Rusqlite has no such feature, so each native crate that opens a store (`dilla-core`,
`dilla-bot-core`, `clients/desktop/dilla-client`, `testkit`) asks for
`rusqlite = { features = ["bundled"] }` plus `libsqlite3-sys = { features = ["bundled-sqlite3mc"] }`,
and feature unification hands rusqlite that one copy.

Known leftovers:
- The committed `sqlite3/bindgen_bundled_version.rs` (SQLite **3.54.1** headers) is used against
  the **3.54.0** library, so the compile-time `SQLITE_VERSION*` constants say 3.54.1 while
  `sqlite3_libversion()` / `SELECT sqlite_version()` report 3.54.0. Patch releases add no API, so
  the bindings are sound. `buildtime_bindgen` is not supported with this feature (the
  amalgamation's header is `sqlite3mc_amalgamation.h`, not `sqlite3.h`).
- `DEP_SQLITE3_INCLUDE` points at the sqlite3mc directory, which has no `sqlite3.h` (commented in
  `build.rs`); nothing in the graph reads it.

Legacy stores: sqlite3mc opens SQLCipher 4 files that are clean or in WAL mode (a hot WAL
included), but not one with a hot **rollback journal** from SQLCipher, whose journal checksums
cover ciphertext where sqlite3mc's cover plaintext; `dilla_core::native_store` refuses such a file
untouched (`KeyError::LegacyHotJournal`).

Why: dilla-core's SQLCipher linked vendored OpenSSL, and LiveKit's prebuilt libwebrtc carries
BoringSSL with an incomplete rename list, so the desktop client could not link dilla-core and
LiveKit into one binary (208 duplicate symbols; Jonas's ruling R14). Regression tests:
`core/dilla-core/tests/sqlite3mc_build.rs` (sqlite3mc linked, SQLite >= 3.54.0, no
openssl-sys / sqlcipher-src in Cargo.lock), `core/dilla-core/tests/native_store.rs` (ChaCha20
stores, and SQLCipher 4 files from the old build still open) and
`clients/desktop/dilla-media/tests/link.rs` (one binary uses both).

RUSTSEC-2026-0459 is fixed in SQLite 3.54.0, which sqlite3mc-src 206.1.0 bundles.

Keep this patch until upstream libsqlite3-sys can build SQLite3 Multiple Ciphers itself.

### 1. `sqlcipher-src` 420 (RUSTSEC-2026-0459; no longer built)

No crate enables `bundled-sqlcipher` since Task 6b, so this pin is dormant (sqlcipher-src and
openssl-sys left Cargo.lock); it stays so the feature still builds a fixed SQLite if anyone turns
it on, and is dropped with the copy.

One change, in `Cargo.toml` (and the same line in `Cargo.toml.orig`): the `sqlcipher-src`
build-dependency requirement moves from `=419.0.6` to `=420.0.0`. Nothing else is edited; `build.rs`
uses the same `sqlcipher_src::source_dir()` / `SOURCE_FILE` API, which 420.0.0 keeps unchanged
(its `src/` differs from 419.0.6 only in the version constants).

Why: RUSTSEC-2026-0459 / CVE-2026-119375 (SQLite before 3.54.0 can return uninitialized
page-cache memory when a database is opened with a crafted sibling `-wal` file of a different page
size). The advisory itself notes that `bundled-sqlcipher` in libsqlite3-sys 0.39.x stays affected. rusqlite 0.41.1 / libsqlite3-sys 0.39.1, the newest release, pins `sqlcipher-src =419.0.6`,
which bundles SQLCipher 4.19.0 on SQLite 3.53.4, so the native store dilla-core, dilla-bot-core and
the testkit build with `bundled-sqlcipher-vendored-openssl` stayed vulnerable even with the
advisory resolved in Cargo.lock. `sqlcipher-src 420.0.0` bundles SQLCipher 4.20.0 on SQLite 3.54.1.
Its regression test, `core/dilla-core/tests/sqlcipher_build.rs`, became `sqlite3mc_build.rs` in
Task 6b.

Known leftover: the pre-generated `sqlcipher/bindgen_bundled_version.rs` still comes from the
3.53.4 headers, so the compile-time `SQLITE_VERSION*` constants in the bindings say 3.53.4. The
runtime (`sqlite3_libversion*`, `SELECT sqlite_version()`) reports 3.54.1; SQLite's C ABI is
append-only, so older bindings against the newer library are sound.

The browser core (`wasm32-unknown-unknown`) does not use libsqlite3-sys; it compiles SQLite3MC
from sqlite-wasm-rs, which carries its own SQLite. That side is fixed without a vendored copy:
sqlite-wasm-rs 0.6.3 builds SQLite3MC 2.6.1 on SQLite 3.54.0 (`sqlite3mc-src =206.1.0`), see
"Retired" below.

Since Task 6b the native store builds its own SQLite3MC too (change 2), from the same
`sqlite3mc-src` release.

## webrtc-sys 0.3.54

Upstream: <https://github.com/livekit/rust-sdks> (`webrtc-sys/`; `.cargo_vcs_info.json` has the
commit). Apache-2.0. The published copy is the first commit that adds it (`vendor: webrtc-sys 0.3.53
as published`), so `git diff` of that commit's successor shows the whole patch. Moved to 0.3.54 for
livekit 0.11.0 (Task 3 of the GPUI GUI-gaps plan, 2026-11-19) by applying upstream's own 0.3.53 to
0.3.54 diff over the patched copy: `KeyProvider` refuses an out-of-range key index and clamps
`key_ring_size` (`include/livekit/frame_cryptor.h`, `src/frame_cryptor.{cpp,rs}`), plus the version
and changelog. It touches none of the dilla changes below and names the same `webrtc-sys-build
0.3.21`, so the prebuilt libwebrtc is the same archive. `Cargo.toml` asks for it exactly
(`=0.3.21`, DILLA PATCH), and `clients/phone-engine`, a workspace of its own, patches these copies too
(`scripts/check-phone-engine-patches.mjs`).

Patched into the root workspace (`[patch.crates-io]` in `Cargo.toml`, Task 11) for `dilla-media`,
which installs its hook (`dilla_media::transform::Router`) before the process's first
PeerConnection. `experiments/gpui-voice-proof` (its own workspace and `[patch.crates-io]`) holds the
original evidence, `experiments/gpui-voice-proof/REPORT.md`; `clients/desktop/dilla-media/tests/`
(`glue.rs`, `hook_enforced.rs`, `hook_exit.rs`, `call.rs`) covers the current glue.

What it adds: a process-wide encoded-frame hook for dilla-sframe/1 (protocol/05), on LiveKit's
prebuilt libwebrtc as it is downloaded (libwebrtc itself is not rebuilt). LiveKit's Rust SDK exposes
no transformer of its own (its `FrameCryptor` writes LiveKit's AES-GCM frame format, and its packet
trailer transformer only adds metadata), so the hook is glue implementing libwebrtc's
`FrameTransformerInterface`:

- New files, wholly dilla's: `include/livekit/dilla_transform.h`, `src/dilla_transform.cpp`,
  `src/dilla_transform.rs` (the cxx bridge and the Rust API: `dilla_transform::install(Box<dyn
  FrameTransform>)`, `FrameTransform::{attached, detached, transform, hold_expired, pass_refused,
  sif_trailer, key_frame_requests}`, `Verdict::{Drop, Replace, Hold, PassUnchanged}`, `drain`,
  `request_key_frame`, `receiver_handle` / `sender_handle`).
- Test support, only with the crate feature `dilla-test-frames` (which only dilla-media's
  dev-dependency enables, so no shipping binary contains it): `include/livekit/dilla_transform_testing.h`,
  `src/dilla_transform_testing.{cpp,rs}` (`webrtc_sys::dilla_transform_testing`: a transformer fed
  synthetic frames without a PeerConnection, through libwebrtc's own test-mock frame class names,
  which the prebuilt library does not define); `build.rs` compiles them and defines
  `DILLA_TEST_FRAMES` only then.
- `build.rs`, `src/lib.rs`: build and export the new bridge.
- The desktop client's camera (GPUI parity plan Package 1, 2026-11-15; macOS GPUI gaps Task 6,
  2026-11-19): `include/livekit/dilla_camera.h`, `src/dilla_camera.{cpp,rs}`
  (`webrtc_sys::dilla_camera`: `dilla_camera_devices`, `dilla_camera_open(id, sink)`,
  `DillaCamera::start(w, h, fps)`). On Linux and Windows it wraps libwebrtc's own
  `VideoCaptureModule` of the prebuilt library (V4L2, DirectShow), converts each frame to I420 there
  and hands the planes to a Rust sink (`dilla_camera_deliver`, shared); the destructor stops the
  capture and deregisters the sink before it returns. On Linux `start` calls `StartCapture` with the
  ask as it is, without `GetBestMatchedCapability` (2026-12-12: its V4L2 capability probe is one
  uvcvideo USB round trip per format and size, 4.3 s of a 4.5 s open on a USB webcam); V4L2 picks the
  format and the real size is read from the first frame. Windows keeps the match. macOS's prebuilt has no `VideoCaptureModule`
  implementation, so there the same bridge is `src/dilla_camera_mac.mm`, AVFoundation directly:
  the cameras of an `AVCaptureDeviceDiscoverySession` (built-in first, then external and Continuity),
  an `AVCaptureSession` + `AVCaptureVideoDataOutput` in NV12 at the device format nearest the ask,
  each frame converted with libyuv `NV12ToI420` into a `webrtc::I420Buffer` and handed to the same
  sink; the destructor stops the session, detaches the delegate and drains its capture queue before
  it returns. Camera authorisation: `Denied`/`Restricted` opens nothing (null, at once);
  `NotDetermined` asks the system once per process and waits up to 60 s for the answer. `build.rs`
  compiles the `.mm` as its own library (`webrtcsys-camera`) with `-fobjc-arc` (the upstream `.mm`
  files are manual retain/release) and links AVFoundation, CoreMedia, CoreVideo. Test support, only
  with `dilla-test-frames` on macOS: `include/livekit/dilla_camera_testing.h`,
  `src/dilla_camera_testing.rs` (`webrtc_sys::dilla_camera_testing::force`: the authorisation gate
  with a forced status instead of TCC's; while forced, `TEST_CAMERA` opens a deviceless camera whose
  `start` calls are counted). Covered by `clients/desktop/dilla-media/src/sources/camera.rs`
  (its packing test; on macOS the denied/restricted/refused gate) and, on a Mac with Camera access,
  `DILLA_MAC_CAPTURE=1 cargo test -p dilla-media --test capture mac_camera`, plus the manual
  `capture-probe camera`.
- Dilla's own macOS share picker (GPUI gaps Task 45, D22, 2026-11-23): `include/livekit/dilla_screen.h`,
  `src/dilla_screen.rs` (`webrtc_sys::dilla_screen`, macOS only: `dilla_screen_access(request)`,
  `dilla_screen_list`, `dilla_screen_thumbnails`, `dilla_screen_open(...)`, `DillaScreenCapture::set_fps`) and
  `src/dilla_screen_mac.mm`, ScreenCaptureKit directly. libwebrtc's ScreenCaptureKit capturer lists
  nothing with the system picker off and its window capturer cannot take an `SCContentFilter`, so
  this replaces it on macOS for the picker's sources. `SCShareableContent` (on-screen windows, no
  desktop windows; waited at most 5 s) lists the displays (named by `NSScreen.localizedName`) and the
  windows, each with its owning application's pid, bundle id and name as the WindowServer records
  them, unfiltered (dilla-media's `sources::mac_list` filters). On macOS 14+ `SCScreenshotManager`
  takes one thumbnail per source, all at once (at most 3 s together, BGRA, no cursor). The capture is
  an own `SCStream` (32BGRA at the source's pixel size, `queueDepth` 3, no audio, a serial output
  queue) with a display filter (everything on it, Dilla included) or a window filter
  (`initWithDesktopIndependentWindow:`); an open re-resolves its id and refuses a window whose owner
  is no longer the listed pid. Complete frames go to a Rust sink (`DillaScreenSink::on_frame`), and
  `stream:didStopWithError:` once to `on_end`; the destructor stops the stream (at most 2 s), removes
  its output and drains the output queue before it returns. Screen Recording: every listing, thumbnail
  and open first checks `CGPreflightScreenCaptureAccess()` and without it never touches
  `SCShareableContent` (which would prompt); only `dilla_screen_access(true)`, the app's picker
  opening, calls `CGRequestScreenCaptureAccess()`, once per process. Nothing logs a title, an
  application name or a pid. `build.rs` compiles the `.mm` into the camera's ARC library
  (`webrtcsys-camera`), now silenced with `-Wno-everything` instead of `-w` so the file's own
  `#pragma clang diagnostic error "-Wunguarded-availability-new"` holds (`dilla_camera_mac.mm`
  carries the same pragma): every 12.3 and 14.0 symbol is behind `@available` and weak-imported.
  The floor is real because the root `.cargo/config.toml` sets `MACOSX_DEPLOYMENT_TARGET = "13.0"`,
  which rustc's link (`LC_BUILD_VERSION` minos 13.0) and every cc build (`-mmacosx-version-min=13.0`)
  take; without it cc built for the host SDK and the 14.0 symbols were linked strongly.
  desktop-gpui.yml checks the shipped binary's minos and that `SCScreenshotManager` and
  `AVCaptureDeviceTypeContinuityCamera` are weak imports. ScreenCaptureKit and CoreGraphics were
  linked already. `DillaScreenCapture` is `Send` only (`set_fps` reconfigures without a lock). Covered by `clients/desktop/dilla-media/src/sources/mac_list.rs`
  (the filtering and naming, on every OS), `desktop.rs` and `desktop_mac.rs` (the listed owner, the
  frame packing), `clients/desktop/dilla-desktop/tests/share.rs` (a refused listing, the listed owner
  reaching the window's sound) and, from a terminal that holds Screen Recording,
  `cargo test -p dilla-media --test capture mac_picker -- --ignored` (a real display with its
  thumbnail; a helper app's window, `tests/support/mac_window.swift`, listed with its pid, captured,
  and ending when the app is killed).
- `src/peer_connection_factory.cpp`: the hook is mandatory. `create_peer_connection` throws
  `E_DILLA_NO_FRAME_HOOK` when no hook is installed, so a missing or late `install` can never fall
  back to LiveKit's own FrameCryptor or to no transform
  (`clients/desktop/dilla-media/tests/hook_enforced.rs`).
- `src/peer_connection.cpp`: `add_track`, `add_transceiver` and `add_transceiver_for_media`
  attach a `DillaFrameTransformer` to the new sender before the negotiation that starts its RTP (a
  sender without a track gets one bound to no track, which drops every frame), so no sender exists
  without one; `OnTrack` attaches one to the receiver synchronously, before Rust learns of the
  track.
- `src/rtp_sender.cpp`: `set_track` never replaces a sender's transformer. libwebrtc's ChannelSend
  takes one transformer delegate per stream (a second is an `RTC_DCHECK`), so under the hook a
  sender takes back only the track its transformer was attached for (after a null swap); any other
  track is refused (`set_track` answers false). dilla-media never needs one: it switches the
  microphone device under the same track. (Task 2's glue attached a fresh transformer here; upstream
  dereferenced a null track here.)
- `include/livekit/frame_cryptor.h`: LiveKit's `KeyProvider::set_sif_trailer` (the room's
  server-injected-frame trailer from the join response) is also handed to the hook, which drops a
  frame ending in it before any SFrame header is parsed.
- `src/frame_cryptor.cpp`, `src/packet_trailer.cpp`: while a hook is installed, LiveKit's
  `FrameCryptorTransformer`, its chained packet-trailer transformer and the packet-trailer handlers
  are never set on a sender or receiver, so nothing replaces the hook (protocol/05 refuses packet
  trailers anyway).

Every transformer has an opaque handle, process-unique and never reused, which Rust learns when the
transformer is attached (`attached`) and which names it in every later call. A receiver is bound by
that handle, found from the subscribed track's own C++ object (`receiver_handle`, compared by
identity; see libwebrtc 0.4.1 below), never by a track id string the SFU chose; dilla-media refuses a
second bind of a handle.

The transformer has no pass-through of its own: every frame goes to Rust, and only a frame Rust
answers `Replace` (sealed or authenticated bytes) or `PassUnchanged` goes on. `PassUnchanged` is
enforced in C++: it forwards only a zero-byte Opus frame on an audio transformer and drops (and
reports, `pass_refused`) anything else so answered. `Hold` keeps the frame in a strict
per-transformer FIFO bounded by protocol/05's 2 000 ms, 256 frames and 8 MiB; the FIFO is retried on
every later frame, on every `drain` (dilla-media calls it after each key install and each binding)
and every 20 ms on the hook's own timer thread, so a held frame of a silent track still expires.
Past a bound the oldest is dropped and reported, never released unauthenticated. The same timer
sends the key-frame requests the hook asks for (`key_frame_requests`) through
`VideoTrackSourceInterface::GenerateKeyFrame` on the receiving track's source, which libwebrtc turns
into an RTCP PLI to the publisher. The timer thread (`dilla-hold-tick`) belongs to the C++ glue,
which stops and joins it when `exit()` runs the static destructors; the hook and the transformer
registry are never destroyed, because libwebrtc's own threads, which nothing joins, can still run a
transformer then (the registry used to be freed under the timer at exit, a SIGSEGV after the
dilla-desktop voice tests had passed; `tests/hook_exit.rs`).

Remove this copy when upstream exposes an equivalent custom frame transformer.

Also added (GPUI parity plan Package 12, inline video): a standalone video decoder for the desktop's attachment
player, wholly dilla's: `include/livekit/dilla_video_decoder.h`, `src/dilla_video_decoder.{cpp,rs}`
(`webrtc_sys::dilla_video_decoder::VideoDecoder`), built and exported from `build.rs` and `src/lib.rs`. It makes
libwebrtc's own software decoders directly (libvpx VP8/VP9, dav1d AV1, the bundled FFmpeg H.264 on Linux and
Windows; the macOS prebuilt's FFmpeg has no H.264, so macOS sends H.264 to the system player). VideoToolbox (macOS
H.264/H.265, through LiveKit's `VideoDecoderFactory`) only with the webrtc-sys feature `dilla-video-toolbox` (`cargo build -p dilla-desktop --features webrtc-sys/dilla-video-toolbox`)
(`DILLA_VIDEO_TOOLBOX`), off by default. Its decode test failed on macOS CI: first a SIGSEGV, and by the 2026-11-16
run (each format decoded in a child process) exit 101, the same failure a Mac shows. The SIGSEGV does not reproduce on
macOS 27. The cause, found on a Mac (2026-11-18): VideoToolbox answers each picture on its own thread after `Decode`
returns, so the pictures of the last units fed were still in flight when the feeding stopped at the end of the file,
and were never collected (15 or 16 of 20). The fix: for an asynchronous decoder, `decode` waits (at most 100 ms) until
the callback for the unit just fed has come, picture or none. With every picture in, a second fault showed: libwebrtc's
VideoToolbox decoder asks for full-range NV12 (`kCVPixelFormatType_420YpCbCr8BiPlanarFullRange`) and tags no colour
space, so the glue converted its samples as video range (dark pictures darker, light ones lighter); its pictures now
convert as full range. Teardown releases the decoder before dropping its
callback, and a callback during teardown keeps nothing. `webrtc_sys::dilla_video_decoder::VIDEO_TOOLBOX` tells
dilla-desktop's tests which build they run in. It feeds the decoder access units Rust demuxed from the decrypted file, and converts
each picture to BGRA with libyuv (the colour matrix the bitstream names, BT.601 when it names none), scaled down to
fit the box Rust gives. No PeerConnection, transformer or network is involved, and nothing in libwebrtc is rebuilt.

Also changed (winter batch Task 4, 2026-12-23): the C++ glue's error text is owned by the exception. On Windows,
`build.rs` compiles the glue with libwebrtc's `webrtc.ninja` defines, which include `_HAS_EXCEPTIONS=0`. There
MSVC's `std::exception` is `stdext::exception`, which keeps only the `const char*` it is given, so
`throw std::runtime_error(serialize_error(..))` left `what()` pointing at a temporary `std::string` that was freed
before cxx's `catch (const std::exception&)` copied it. The text arrived garbled (`hook_enforced` skipped its
`E_DILLA_NO_FRAME_HOOK` check on Windows), or, when the heap reused the block, the debug `copy_nonoverlapping`
precondition aborted the test process. `include/livekit/rtc_error.h` adds `OwnedError` (a `std::exception` that owns
its `std::string` and returns it from the virtual `what()`) and `throw_error(std::string)`; every throw under `src/`
(except the vendored NVIDIA SDK in `src/nvidia/`, whose exceptions own their text; `NvCodecUtils.h`'s
`std::invalid_argument` is a known exclusion) and `include/` (the `src/*.cpp` error paths, `frame_cryptor.h`'s
key-index errors and `yuv_helper.h`'s `THROW_ON_ERROR`) goes through it, each marked `DILLA PATCH`. Linux and macOS
behave as before (their `std::runtime_error` already copied). Guard:
`clients/desktop/dilla-desktop/tests/vendored_patches.rs` (`webrtc_sys_throws_only_owned_errors`)
scans the whole text of every file under those directories (skipping `src/nvidia/`), with comments and string literals masked, and fails on any `throw` of a std exception type
(`runtime_error`, `logic_error`, `invalid_argument`, ...), spelled `std::` or `::std::` or bare, followed by
parentheses or brace-init, even when split across lines; and
`clients/desktop/dilla-media/tests/hook_enforced.rs` checks the reason on every OS. Drop this when upstream owns its
messages or the glue stops inheriting `_HAS_EXCEPTIONS=0`.

## libwebrtc 0.4.1

Upstream: <https://github.com/livekit/rust-sdks> (`libwebrtc/`; `.cargo_vcs_info.json` has the
commit). Apache-2.0. The published copy is the first commit that adds it (`vendor: libwebrtc 0.4.0 as
published`), so the diff of that commit's successor shows the whole patch. Patched into the root
workspace (`[patch.crates-io]`, Task 11). Moved to 0.4.1 for livekit 0.11.0 (2026-11-19) by applying
upstream's own 0.4.0 to 0.4.1 diff over the patched copy: the `KeyProvider` index checks, libwebrtc's
log severities mapped onto `log` levels (`src/native/peer_connection_factory.rs`), webrtc-sys 0.3.54,
the version and changelog. The dilla change below is untouched.

The one change (`src/media_stream_track.rs`, `DILLA PATCH`): `sys_handle()` of `RtcAudioTrack`,
`RtcVideoTrack` and `MediaStreamTrack` is public instead of `pub(crate)`, so dilla-media can hand a
subscribed track's own C++ object to `webrtc_sys::dilla_transform::receiver_handle` and bind the
receiver's transformer by identity rather than by a track id the SFU chose.

Remove this copy when upstream makes the handle public or the webrtc-sys hook is upstreamed.

## livekit 0.11.0

Upstream: <https://github.com/livekit/rust-sdks> (`livekit/`; `.cargo_vcs_info.json` has the commit).
Apache-2.0. The published copy is the first commit that adds it (`vendor: livekit 0.11.0 as
published`): the published crate minus its `Cargo.lock`, so the diff of that commit's successor
shows the whole patch. Patched into the root workspace (`[patch.crates-io]`, 2026-11-22).

Three changes, and one unused import removed (`src/room/track/remote_audio_track.rs`, `DILLA PATCH`:
`AudioTrackFeature`, which warned in every build of the path dependency).

The first change (`src/rtc_engine/rtc_session.rs`, `DILLA PATCH`): a closed session's fast-publish
negotiation stops. dillad's SFU asks for fast publish, and `execute_negotiation_with_retry` sends the
publisher's offer and then waits up to 10 s for the answer, holding the session (both
PeerConnections, every transceiver and its dilla frame transformer). A room closed while an offer
was out (a leave during a publish or an unpublish renegotiation, including the one `Room::close`
itself starts) never gets that answer, so the closed call's media stayed alive for 10 s after the
leave. `SessionInner::close` now wakes the wait (`negotiation_queue.waker.notify_one()`, which keeps
the wake-up for a negotiation about to wait), and the loop ends when the session is closed. Found by
the desktop's dock-leave test on CI; pinned by dilla-media's
`leaving_while_the_publisher_renegotiates_releases_every_frame_transformer` (tests/call.rs), which
leaves right after publishing a camera and failed every time before the patch.

Drop this change when upstream stops the negotiation on close.

The second change (winter follow-ups Task 13, 2026-12-24, in this form since its fix round of 2026-12-25;
`src/rtc_engine/peer_transport.rs`, `DILLA PATCH`): the start bitrate of a first video publish goes to libwebrtc
through its API, and the offer is not rewritten for it.

What upstream does. On the first offer made after a video publish, the SDK computes a start bitrate
(`compute_start_bitrate_kbps`: 90 % of the track's target; a camera at most 1000 kb/s, less on a connection that was
slow to set up; a screen share uncapped) and `munge_x_google_start_bitrate` writes it as `x-google-start-bitrate` into
the fmtp of every video codec, in every `m=video` section. The SFU's answer returns it for the published section, and
libwebrtc, applying that answer, starts the connection's bandwidth estimate there and not at its 300 kb/s default.

Why that broke. 0.11.0 uses one PeerConnection for publish and subscribe by default (`single_peer_connection: true`), so
that offer also holds a receive-only section for each subscribed video. The rewrite changed their receive codecs, and
libwebrtc destroyed and recreated every video receive stream (`~VideoReceiveStream2` with `codec_params: {}`, then
`VideoReceiveStream2` with `{x-google-start-bitrate: 1000}`). For a person in a call, every video they watched froze
for about half a second when they started their first camera or screen share. A packet in flight during the
recreation could also leave a stream without its sink for good (libwebrtc then logs "VideoReceiveStreamInterface not
connected to a VideoSink" for each decoded frame), and that video stayed frozen until it was subscribed again. Found as
a 1-in-6 failure of dilla-media's three-peer live test.

What the patch does. Three edits, each marked:

- `apply_start_bitrate` (new) calls `PeerConnection::set_bitrate` (in libwebrtc 0.4.1 as published) with the start in
  bits per second, and no minimum or maximum: those would bound everything the connection sends. Inside libwebrtc the
  call ends where the fmtp parameter ended: `RtpBitrateConfigurator::UpdateConstraints`, then the estimator's
  `OnTargetRateConstraints` (webrtc-sdk/webrtc `m150_release`, `call/rtp_bitrate_configurator.cc` and
  `call/rtp_transport_controller_send.cc`). The start is kept for a network route change in the same way.
- `create_and_send_offer` calls it where upstream rewrote and parsed the offer. The conditions around the call are
  upstream's, untouched: once per PeerConnection, on the first offer made after a video publish set a target of
  300 kb/s or more, with the one-shot latch set when that offer has become the local description. A start that
  libwebrtc refuses does not set the latch.
- `munge_x_google_start_bitrate` and `is_video_codec` stay where they are, with upstream's ten tests, under
  `#[allow(dead_code)]`. Nothing calls them.

No offer and no answer carries the hint any more, so no video section differs from another.

Measured on 2026-12-25 with two call-peer processes against dilla-testhost's SFU, from libwebrtc's own log
(`BWE Setting start bitrate to:` in `delay_based_bwe.cc`, and `SetStartBitrate` in `video_stream_encoder.cc`, the
bitrate the encoder of the published video starts at):

| First video publish | Hint in the SDP | Through the API (this patch) |
|---|---|---|
| Camera, 4.5 Mb/s target | 1000 kb/s, `SetStartBitrate 1000000` | 1000 kb/s, `SetStartBitrate 1000000` |
| Screen share, 4.5 Mb/s target | 4050 kb/s, `SetStartBitrate 4050000` | 4050 kb/s, `SetStartBitrate 4050000` |
| Screen share, 1080p at 60 fps, 8.4 Mb/s target | 7560 kb/s, `SetStartBitrate 7560000` | 7560 kb/s, `SetStartBitrate 7560000` |
| Camera, 250 kb/s target: under the floor, no start is given | | `SetStartBitrate 300000`, libwebrtc's default |

With the patch no receive stream was rebuilt, and libwebrtc logged no "not connected to a VideoSink" and no codec
collision for a video payload type.

The table is one run per row over loopback. Not measured: a camera and a share in one offer (one start, from whichever
set its target last); a second video published later (no new start: the latch is one-shot); a slow or lossy link, and a
connection that was slow to set up (its start is lower); a reconnect, an ICE restart or a network route change; two
PeerConnections.

What it costs:

- libwebrtc gets the start when the offer is made. The fmtp parameter took effect when the answer was applied, one
  signalling round trip later (6 to 7 ms in the runs above). So the start is given one round trip before there is
  video to use it. In between, the estimate moves on feedback for what the connection already sends, a microphone for
  instance. Congestion in that window can lower it, and the start is then lost, because it is given once: the video
  starts at the lower estimate. That follows from the code and has not been seen: the runs above are over loopback,
  where the window is a few milliseconds. Not measured over a long round trip.
- The start is given before the offer becomes the local description. If libwebrtc then refuses the offer, the latch
  stays unset and the next offer gives the start once more.
- libwebrtc clamps a start given through the API between the connection's minimum and maximum of that moment. In
  single PC mode the join has negotiated audio and video sections before anything is published, and the runs above
  show no clamp. With two PeerConnections (the SDK's fallback when a server declines single PC mode; dillad's SFU
  accepts it) a video can be the publisher connection's first section, and its start is then given under libwebrtc's
  factory limits. `m150_release` has a 30 kb/s minimum and no maximum there (`pc/peer_connection_factory.cc`). Not
  measured.
- Upstream's rewrite stays in the file as dead code, and the SDK's log line still says "Applying
  x-google-start-bitrate".

The first form of this change (2026-12-24) kept the rewrite and limited it to video sections that
send. The same payload type then had a different fmtp in the sending section, so libwebrtc logged "A BUNDLE group
contains a codec collision" at error level, twice for every later local offer, with the hint's value in the line. The
desktop's default log filter lets libwebrtc's errors into the person's log file, and a screen share's hint follows its
resolution and frame rate. That is why the rewrite went.

libwebrtc still logs the same collision line for payload type 111, and not from this change: twice for each answer once
a microphone is published, because the SFU returns `usedtx=1` in the published section only. It names opus parameters
and nothing of a share. The desktop's logger drops that line (`is_opus_collision` in
`clients/desktop/dilla-desktop/src/logging.rs`), and with it any other collision of two opus codecs on payload type 111,
whichever parameter differs: a future one of another kind would be hidden too. A collision for a video payload type
still reaches the log, because it is the sign that this patch was lost. libwebrtc accepts those answers; the field trial
`WebRTC-SdpBundlePayloadTypeCollisionCheck` would make it refuse them, and the dropped line would be the reason. Check
that when the prebuilt libwebrtc changes.

Pinned by:

- dilla-media's `tests/vendored_livekit.rs`, in CI's `cargo test` of the desktop crates, on Linux. Cargo refuses
  `cargo test -p livekit` from this workspace, because the package is outside it and has dev-dependencies. So the test
  takes `compute_start_bitrate_kbps` with its constants, `apply_start_bitrate`, the block of `create_and_send_offer`
  around the call and upstream's rewrite out of the vendored file as text, puts them between stand-ins for
  libwebrtc's types, compiles that with `rustc --test` and runs it: six tests of its own and upstream's five of
  `compute_start_bitrate_kbps`. They hold that the first video offer gives libwebrtc the start once, in bits per
  second, with no minimum or maximum, and that the offer which becomes the local description is the one that came in,
  byte for byte. They also hold that nothing else in the file calls the rewrite as
  `Self::munge_x_google_start_bitrate(`, the one spelling they search for. The same file shows the pin failing on
  upstream's rewrite, inside the block and before it, on a start in kilobits, on a maximum beside the start, and on a
  file without the patch.
- dilla-media's `starting_a_camera_does_not_rebuild_the_videos_being_watched` (tests/live.rs, in CI's media call
  tests): Bob watches Alice's camera and starts his own. Across that, his receive stream for hers asks for no key frame,
  and it decoded as many frames as he was shown (`Call::received_video`, the inbound PLI count and decoded frames). On
  upstream's SDK it asked for one, because a recreated stream starts without a key frame; a recreated stream also
  counts its decoded frames from zero.

Not pinned by a test: that libwebrtc's `SetBitrate` still moves the estimate. Check it by hand when the prebuilt
libwebrtc or the SDK changes. It needs a logger, and the committed `call-peer` installs none, so make two temporary
edits and commit neither:

1. In `clients/desktop/dilla-media/examples/call-peer.rs`, at the start of `main`: a `log::Log` that writes every record
   to stderr, installed with `log::set_boxed_logger`, and `log::set_max_level(log::LevelFilter::Debug)`. libwebrtc's own
   lines arrive with the target `libwebrtc`.
2. In `clients/desktop/dilla-media/tests/support/live.rs`, `Peer::start_with`: the peer's stderr to a file, where it is
   `Stdio::null()`.

Then run `starting_a_camera_does_not_rebuild_the_videos_being_watched`. Each peer's log must hold
`BWE Setting start bitrate to: 1000 kbps` (at the offer, after a `300 kbps` line from the join) and
`SetStartBitrate 1000000` (at the answer). `SetStartBitrate 300000` means the start no longer takes effect.

Drop this change when upstream gives libwebrtc the start bitrate without rewriting a receive-only section.

The third change (2027-01-02, `src/room/participant/mod.rs`, `DILLA PATCH`): a local track's mutes reach the SFU in the
order they were made. Upstream's `add_publication` spawned a task for each mute and each unmute, and each task sent its
own press's value. Two presses a moment apart ran as two tasks at once, and the later one could reach the SFU first.
The SFU then kept the track muted behind a microphone the person had unmuted, forwarded none of it, and nobody heard
them until their next press; or the other way round, the SFU showed them unmuted while muted (the track itself stayed
disabled, so no audio left). dilla-media's `a_mute_during_a_pending_republish_is_on_the_new_track` met it on PR #341's
CI: the republish's track is muted as it is attached and unmuted a few milliseconds later. Now a task waits for its
turn (one `tokio::sync::Mutex` per publication, `tell_mute`) and sends the publication's mute as it is then. The last
turn starts after the last press and reads what that press left, and each turn sends before the next begins, so the
SFU's last message is the track's state. A burst of presses still sends at least one message per press, as upstream
did: a press through `LocalTrackPublication::mute` or `unmute` (dilla-media's reconnect path) sends two, one from the
track's hook and one from the publication's own callback.

Pinned by dilla-media's `quick_presses_leave_the_sfu_where_the_switch_ends` (tests/call.rs, in CI's media call tests):
40 bursts of 20 quick press pairs. After each of the 20 that end unmuted Bob must hear Alice; on the SDK as published
about 1 such round in 7 failed (3 of 4 runs of 10 rounds). After each of the 20 that end muted Bob must hear nothing.
That half holds the client's mute after a burst, not the SFU's: a muted track is disabled and its feeder sends nothing,
so Bob hears nothing whatever the SFU was told. What the SFU shows others (muted or not) is not read by any test.

Drop this change when upstream tells the SFU a track's mutes in order. Remove this copy when all three changes are gone.

## cpal 0.18.2

Upstream: <https://github.com/RustAudio/cpal> (`.cargo_vcs_info.json` has the commit). Apache-2.0. The copy is the
published crate (its `.crate` has the checksum the lock held, `6f02e8d0327b42d3e2e4ab2119af397344eb9fc54a34bf0ddeaa1277af8681f1`)
minus `.cargo-ok` and `Cargo.lock`. Every platform builds this copy; the change is in the Linux PulseAudio host only.

One change (2026-12-25), marked `DILLA PATCH`: in `src/host/pulseaudio/mod.rs`, `make_record_buffer_attr` no longer sends
a fixed buffer's length as the record stream's `max_length`, only as its `fragment_size`. `max_length` keeps the protocol's
"server decides" value (`u32::MAX`, `BufferAttr`'s default). It is upstream's own fix, commit
d558e572de0912e8d7058f992bce73e3bd5dfab7 ("fix(pulseaudio): don't cap record max_length at one fragment", 2026-09-26, on
master as `src/host/pulseaudio.rs`), without its changelog line; that commit leaves the playback attributes alone, and so
does this copy.

Why: dilla asks for 10 ms (`with_buffer` in `clients/desktop/dilla-media/src/devices.rs`). pipewire-pulse raises a capped
maximum to four fragments (40 ms) and no further, so a graph cycle longer than that (2048 samples, 42.7 ms, on a headset in
the Pro Audio profile) never fitted, and the server skipped all but its newest 10 ms: a robotic, choppy microphone.
Measured on a private PipeWire 1.6.12, share of the audio that arrived before and after: 23.4 % and 99.7 % at quantum 2048,
10.2 % and 100.6 % at 4096, 100.1 % both at 1024 and 256. The callbacks stay 480 samples and the reported latency stays
the same (median 34 ms at 1024, 13 ms at 256). PulseAudio itself was not run; by its protocol the open maximum is 4 MiB and
the fragment still sets the delivery. Tests: `a_quantum_over_40_ms_loses_no_audio` and
`an_open_maxlength_keeps_the_10_ms_fragments_and_loses_nothing` in `clients/desktop/dilla-media/tests/mic_bursts.rs`, run by
hand with `scripts/private-pipewire-burst.sh` (CI has no PipeWire).

What it changes besides: audio captured while this process stalls is now kept by the server and delivered afterwards.
dilla-media throws such a backlog away (more than 200 ms waiting: all but the newest 20 ms, `src/backlog.rs`), so a call is
back in real time at once, and it judges a mute by when a frame was captured, so nothing said while muted is sent late.
Test: `a_stall_leaves_no_delay_in_the_call` in `clients/desktop/dilla-media/src/room/late_tests.rs`, by hand as above.

Drop this copy (the directory, the `[patch.crates-io]` line and the `cpal` entry in `.github/dependabot.yml`) when a cpal
release after 0.18.2 leaves a record stream's `max_length` open.

## gpui-pre-wgpu 0.3.12

Upstream: <https://crates.io/crates/gpui-pre-wgpu> (Zed's GPUI, wgpu renderer and cosmic-text system). Apache-2.0. The
copy is the published crate minus `.cargo-ok` and `Cargo.lock`.

**Platform coverage: Linux only** (the fourth change is mirrored for macOS and Windows, see `gpui-pre-apple` and
`gpui-pre-windows`). `gpui-pre-platform` pulls this crate in only under `cfg(target_os = "linux")`. Windows
renders with GPUI's DirectX renderer (`directx_renderer.rs`, `shaders.hlsl`) and lays text out with DirectWrite; macOS
renders with Metal and Core Text. Every patch below therefore changes Linux only; on Windows and macOS the client draws
upstream's colour-emoji fallback, dash pattern and gradient geometry until the matching follow-ups land (a DirectX/HLSL
port next to the Metal one, each with its own tolerances measured), a known parity gap there, not a crash.

One change (Task 10, ruling R20, 2026-11-13), marked `DILLA PATCH`: in `src/cosmic_text_system.rs`, `load_family`'s
`allowed_bad_font_names` gains `"NotoColorEmoji"`. `load_family` skips every face whose cmap has no `'m'` (the editor measures
with its width), and Noto Color Emoji has none, so `font_family("Noto Color Emoji")` loaded nothing and cosmic-text's unix
fallback list reached the monochrome Noto Sans Symbols faces before the colour emoji face: a reaction chip drew a flat heart
where the web draws the colour one. Test: `noto_color_emoji_family_loads_a_face` in
`clients/desktop/dilla-desktop/tests/reactions.rs` (the chip of a heart shows red pixels; skipped where the font is not
installed).

Keep this patch until upstream lets a colour emoji face load as a named family.

A second change (Task 6c, 2026-11-13; final review I7, 2026-11-14), marked `DILLA PATCH`: in `src/shaders.wgsl`, a dashed
border thinner than 3 CSS px dashes 3 widths on and 2 off (Blink's `StrokeData` ratios for thin strokes) instead of
upstream's 2 on and 1 off, so the rail's 1px dashed "+" circle has the web's dash count (about 23 at scale 2, upstream drew
about 39). Thicker borders keep upstream's pattern. Blink's threshold is in CSS px, so the shader divides the device width
by the scene's scale factor: `GlobalParams`' padding word (`src/wgpu_renderer.rs`, same size) carries
`Scene::scale_factor` (a gpui-pre patch, below). Until 2026-11-14 it compared device px, so at scale 2 a 2px border (the
drop overlay) or a 1.5px one fell back to 2:1, and at scale 3 every 1px dash did. Test:
`the_dashed_border_follows_blink_s_pattern` and `the_scene_carries_the_scale_it_was_painted_at` in
`clients/desktop/dilla-desktop/tests/vendored_patches.rs`. Linux only (see above).

A third change (Task 28 parity lane, 2026-11-13), marked `DILLA PATCH`: in `src/shaders.wgsl`, `gradient_color`'s linear
gradient follows CSS (`linear-gradient(135deg, ...)`): the angle is a true angle and the gradient line, through the centre,
is `|w sin a| + |h cos a|` long. Upstream stretched the direction to the box's aspect and measured `t` along the longer
side, so a 135deg band on a 258 x 52 box ran almost left to right (the profile preview's band: 5-6 levels off at its right
end; the colour gate failed at 0.63 %). Test: `parity_user_settings_profile` in `clients/desktop/dilla-desktop/tests/
user_settings.rs` (the band against the web's). Linux only (see above): the DirectX renderer of Windows and the Metal
renderer of macOS keep upstream's stretched geometry until their ports' tolerances are measured.

A fourth change (live bugs #37, Jonas 2026-12-04), marked `DILLA PATCH`: in `src/shaders.wgsl`, `fs_shadow`'s drop path
multiplies its alpha by `saturate(0.5 + d)`, `d` the signed distance to the shadow's own element (`element_bounds` and
`element_corner_radii`, which gpui-pre's `paint_drop_shadows` already fills for every shadow). A drop shadow is never painted
under or inside its element, as CSS clips an outer box-shadow out of the border box. Upstream filled the whole box, so a
clear element's 2px focus ring (`dilla_desktop_ui::metrics::focus_ring`, a spread shadow) drew as an accent fill, the look
of a chosen toggle. Inset shadows are unchanged. The same change is in the Metal (`gpui-pre-apple`) and Direct3D
(`gpui-pre-windows`) shaders, below, so every renderer the client ships agrees. Tests: `focus_never_fills_a_clear_button`,
`focus_never_fills_an_icon_button` and `focus_never_fills_a_call_bar_control` in `clients/desktop/dilla-desktop/tests/
voice.rs` (a focused element's frame: the ring outside its edge, no accent inside), with their goldens
`focus-ring-*-2x.png`.

## gpui-pre-apple 0.3.12

Upstream: <https://crates.io/crates/gpui-pre-apple> (Zed's GPUI, Metal renderer for macOS). Apache-2.0. The copy is the
published crate minus `.cargo-ok` and `Cargo.lock`.

One change (live bugs #37, Jonas 2026-12-04), marked `DILLA PATCH`: in `src/shaders.metal`, `shadow_fragment`'s drop path
gets gpui-pre-wgpu's fourth change line for line (a drop shadow is never painted inside its own element). Compiled and run
only on macOS: CI's macOS jobs prove it (this repository's Linux hosts cannot compile Metal).

## gpui-pre-windows 0.3.12

Upstream: <https://crates.io/crates/gpui-pre-windows> (Zed's GPUI, Direct3D 11 renderer for Windows). Apache-2.0. The copy
is the published crate minus `.cargo-ok` and `Cargo.lock`.

One change (live bugs #37, Jonas 2026-12-04), marked `DILLA PATCH`: in `src/shaders.hlsl`, `shadow_fragment`'s drop path
gets gpui-pre-wgpu's fourth change line for line (a drop shadow is never painted inside its own element). `build.rs`
compiles the HLSL with `fxc.exe`, which exists only on Windows: CI's Windows jobs prove it.

A second change (desktop alpha.30, Task 8; Jonas 2026-12-10: "can't get from fullscreen back to windowed"), marked
`DILLA PATCH`: in `src/window.rs`, `zoom` is a toggle, as macOS's and Linux's are. A maximised window is restored
(`SW_RESTORE`), any other maximised (`SW_MAXIMIZE`); upstream only maximised, so the title bar's maximise button and its
double click never brought a maximised window back, and a maximised window has no resize frame. Keep it until upstream's
`zoom` restores.

## gpui-pre-linux 0.3.12

Upstream: <https://crates.io/crates/gpui-pre-linux> (Zed's GPUI, the Linux platform: Wayland, X11, xkb). Apache-2.0. The
copy is the published crate minus `.cargo-ok` and `Cargo.lock`. Linux only (nothing else builds it).

One change (Package 9, 2026-11-15), marked `DILLA PATCH`: AltGr's state is kept for the app. xkb's Level3
(ISO_Level3_Shift) is none of gpui's `Modifiers`, so AltGr with a key arrived as the bare key, and push to talk (which
refuses Control, Alt, Shift and Super with its key, as the web's ptt.ts refuses those and `AltGraph`) opened the microphone.
`src/linux/platform.rs` `modifiers_from_xkb`, which both backends call on every modifier change, records whether
`LevelThree` (or `Mod5`, for libxkbcommon before 1.8) is active in a thread-local on the thread that handles the keyboard's
events (the app's); `level3_shift_active()` reads it and `set_level3_shift_active()` sets it (tests), both re-exported from
`src/linux.rs` and `src/gpui_linux.rs`. gpui's own key handling is unchanged: AltGr still types its characters in text
fields. Test: `altgr_with_the_ptt_key_does_not_open_the_mic` in `clients/desktop/dilla-desktop/tests/voice.rs` and
`altgr_s_state_is_kept_for_the_app` in `clients/desktop/dilla-desktop/tests/vendored_patches.rs`.

Keep this patch until gpui reports AltGr itself (a Level3 modifier on `Modifiers`).

A second change (2026-11-19), marked `DILLA PATCH`: system notifications close and replace by tag.
`src/linux/system_notifications.rs` keeps the notification server's id per tag (`LiveIds`, from `NotificationHandle::id()`
before `wait_for_action` consumes the handle). A same-tag `show` passes the old id as `replaces_id`, and `dismiss(tag)` sends
`org.freedesktop.Notifications.CloseNotification(id)` on the session bus, off the UI thread, so a ring that ends or a
conversation that is read leaves no stale notification in the shade. notify-rust has no close-by-id, so `Cargo.toml` adds
`zbus` 6.2.1 (the version notify-rust 4.19 already uses) as a direct dependency. Not pinned in `vendored_patches.rs`: that file needs a window and this has none.
Shows of one tag are serialised (a second waits for the first's id, then replaces it; after 5 s without an answer it goes
out without a replace). Every show and dismiss takes a ticket on the calling thread: a show superseded before it ran is
dropped, so a withdrawn ring does not come back, and only the newest show's thread reports a click (the server keeps one
id for all of them and notify-rust wakes every thread waiting on it). A `dismiss` while a `Notify` is in flight closes the
notification when its id arrives. The `LiveIds` unit tests and `dismiss_sends_close_notification_and_show_replaces` cover
these (the last mocks the notification server and runs only with `DILLA_PRIVATE_BUS=1`, under `dbus-run-session`; the desktop
workflow runs it that way on Linux).

Keep this patch until gpui closes and replaces system notifications itself.

A third change (2026-11-19, final review), marked `DILLA PATCH`: notifications name the app's desktop entry and icon.
`set_app_identity` in `src/linux/platform.rs` dropped its identifier, and notify-rust adds no `desktop-entry` hint or icon
by itself, so Plasma and GNOME showed a generic icon (worst on a hidden start, with no window to match by pid). The platform
now keeps the identifier (`app_id`, `chat.dilla.Dilla` from `window_app_id()`), and `show` in
`src/linux/system_notifications.rs` sends it as the `desktop-entry` hint and as the icon name. Test: the mock in
`dismiss_sends_close_notification_and_show_replaces` asserts both.

Keep this patch until gpui sends the app's desktop entry with its notifications.

A fourth change (2026-12-18, the global menu), marked `DILLA PATCH (global menu)`: a Wayland window can name its
`com.canonical.dbusmenu` address to KDE. On Plasma the Global Menu finds a Wayland window's menu through
`org_kde_kwin_appmenu` (`wayland-protocols-plasma`'s `appmenu`, already built for the blur), and gpui keeps the window's
`wl_surface` and its Wayland connection private. The other route, making the protocol object in the app from GPUI's raw
handles, needs `unsafe` FFI and a second event queue reading GPUI's Wayland socket in the app (plan D4), so the crate
does it. `src/linux/wayland/client.rs` binds `org_kde_kwin_appmenu_manager` (versions 1 to 2) beside the blur manager,
adds its two no-event `delegate_noop!` lines, and keeps the thread's client in a thread-local (`CURRENT`, weak, so a
switch to headless leaves nothing to reach). `src/linux/wayland/window.rs` keeps each window's `org_kde_kwin_appmenu`
(made on the first address, re-used for a new one) and releases it in `Drop` before the surface goes, beside the blur.
`src/linux/wayland.rs` adds the one public function, `set_kde_appmenu_address(surface, service, path) -> bool` (the
surface is the window's raw handle; false without the manager or without such a window), re-exported from
`src/linux.rs` and `src/gpui_linux.rs` beside `level3_shift_active`; without the `wayland` feature a stub answers false.
The desktop's `src/native/global_menu/register.rs` calls it. Tested by hand on KWin (Plasma 6, `WAYLAND_DEBUG=1` shows
`org_kde_kwin_appmenu_manager.create` and `set_address`); CI has no compositor, so, like the notification patch's
window-less note, it is not pinned in `vendored_patches.rs`.

Keep this patch until gpui exposes KDE's appmenu or the window's Wayland objects.

## Retired: sqlite-wasm-vfs 0.2.0

Vendored from 2026-10-08 until the RUSTSEC-2026-0459 fix moved the browser core to sqlite-wasm-rs
0.6.3 and sqlite-wasm-vfs 0.3.0. The one change was in `src/sahpool.rs` `xCheckReservedLock`: it
answered 0 ("no other connection holds a RESERVED lock") instead of 1, because SQLite plays a
leftover rollback journal back only when no connection holds RESERVED. With 1, the journal of a
write that a page unload interrupted was never played back, and the next open read the half-written
database (`.superpowers/sdd/2026-10-08-dilla-web-2c/opfs-report.md`).

sqlite-wasm-vfs 0.3.0 answers from the handle's own lock level (`self.lock_level >=
LockLevel::Reserved`), so a fresh connection reports no RESERVED lock and plays the journal back.
Covered across the upgrade by the browser core's `sqlite_compat` test (a hot journal
written by the 0.5.5 build is played back by the current one); the browser core has since been removed.

## gpui-pre 0.3.12

Upstream: <https://crates.io/crates/gpui-pre> (Zed's GPUI). Apache-2.0. The copy is the published crate minus `.cargo-ok`,
`.cargo_vcs_info.json`, `Cargo.lock` and `examples/` (with their `[[example]]` targets dropped from `Cargo.toml`).

**Platform coverage: every platform.** This crate is GPUI's platform-neutral core (layout, elements, the window), so its
patches below apply on Linux, Windows and macOS alike; none has a `cfg(target_os)`. The fourth only carries a value that
just the Linux renderer reads.

One change (Task 6c, 2026-11-13), marked `DILLA PATCH`: in `src/taffy.rs`, `layout_bounds` snaps a box's outer edges to
whole logical px, half up, when the scale factor is whole; upstream rounds them to device px, midpoints toward zero. The web
client's frames (Chromium, `deviceScaleFactor: 2`) paint a box laid out at 51.5px from 52px (two device px further than
upstream GPUI), so every centred control, avatar, tile and field with a half-px offset (the 28px header buttons in the 43px
bar, the 30px panel avatar in the 63px panel, the 28px search field in the 44px top bar, the 17px `@` glyph in its 38px tile)
drew one device px off, which read as anti-aliasing on their rounded edges. With the patch `shell/conversation` goes from
0.21 % to 0.09 % chrome difference. A fractional scale keeps upstream's device-pixel snapping, so edges stay crisp there.

Before that snap, at a whole scale factor, authored lengths lie on Chromium's layout unit (1/64 css px, truncated toward zero as `LayoutUnit(float)` is, a whole unit off only by f32 noise kept whole:
`util::layout_length`) and measured sizes (text) are ceiled onto it (`util::measured_length`), where upstream rounds
both to whole device px: a box's fractions (a 42.609375px button whose "3" is 6.609375px) carry to the edge snap as
in Chromium. A fractional scale keeps upstream's device-px lengths.

The edge rule is `util::snap_layout_edge`, re-exported with the two length rules and their shared unit rule as `gpui::{snap_layout_edge, layout_length, measured_length, whole_layout_units}` so the client can
pin them. `util::whole_layout_units` (Task 28) is the shared "a whole unit but
for f32 noise" rule both length rules use; the client's text painter (`dilla-desktop-ui/src/text.rs`) reads it too. Tests: `box_edges_snap_as_chromium_paints_them` and `lengths_lay_out_on_chromiums_layout_unit` in `clients/desktop/dilla-desktop-ui/src/metrics.rs`.

`Window::laid_out_size` (with `TaffyLayoutEngine::laid_out_size`, Task 28) answers a box's laid-out size before its edges
snap (a prepaint read, as `Window::layout_bounds` is: it asserts so in debug builds). Chromium decides `text-overflow: ellipsis` against that width, in layout units; the snapped box can be up to 1px
narrower, so a decision on it kept whole a text that overflowed by under a pixel (the web shows "…"). The client's text
painter (`dilla-desktop-ui/src/text.rs`, `LinePaint`) reads it; the test `laid_out_size_is_the_unsnapped_box` in
`clients/desktop/dilla-desktop/tests/vendored_patches.rs` pins it, and `laid_out_size_is_asked_in_prepaint_only` its assert.

Keep this patch while the Linux parity references are Chromium frames.

A second change (Task 28 wave 2, 2026-11-14), marked `DILLA PATCH` in `src/elements/div.rs`: a focused element with a
click listener arms its keyboard click (Enter or Space key-down, fired on the matching key-up) from a recorder that
`paint_keyboard_listeners` registers after the element's own key-down listeners (`Interactivity::pending_activation_recorder`);
upstream registers it before them, in `paint_mouse_listeners`. A key-down the element handles itself (it stops propagation
or prevents the default) therefore no longer also clicks it on key-up, as a browser runs a button's activation behaviour
only for a keydown whose default was not prevented. Upstream, Enter on a member row opened its card on key-down and the
key-up click closed it again; every row, chip and menu item that handles Enter on the focused element itself did the
same. A key-down handler on an ancestor of the focused clickable still runs after the recorder, so that pattern would
still click as well (none is used today). Upstream's place keeps the half of the recorder that disarms (final review
M2): every key-down that reaches the element clears an armed activation first, so a key-down the element handles between
an activation key's down and up (Escape while Space is held) still cancels the click, as upstream's did. Tests:
`a_key_down_the_element_handles_does_not_also_click`, `a_key_down_that_prevents_the_default_does_not_also_click`,
`a_handled_key_down_between_cancels_an_armed_activation` and `enter_on_a_member_row_leaves_its_card_open` in
`clients/desktop/dilla-desktop/tests/vendored_patches.rs`. Keep it until upstream checks the key-down's handling before
arming the click.

A third change (Task 28 wave 2), marked `DILLA PATCH` in `src/window.rs`: `Window::line_height` answers the text style's
line height on Chromium's layout unit (`util::layout_length`) at a whole scale factor, where upstream rounds it to a whole
px. gpui-component's inputs and textareas lay their lines out by it, so a 13px textarea at 1.5 drew its lines 20px apart
where the web's are 19.5px. `TextStyle::line_height_in_pixels` (the text elements' own path) keeps upstream's rounding;
a fractional scale keeps it too. Test: `the_line_height_lies_on_the_layout_unit` in the same file.

So there are two line heights at a whole scale (final review M3): `Window::line_height` in 1/64 units and
`TextStyle::line_height_in_pixels` in whole px. Upstream's `TextView` `max_lines` (`text_view.rs`) and inline flow mix the
two, so a clamp can show a sliver (about 5 device px at scale 2) of the line after the last; dilla's client uses neither
today. A client change that does must take one of them for both the clamp and the lines.

The first change also rounds a stretched size onto the layout unit in `TaffyLayoutEngine` (`src/taffy.rs`, the size of an
`auto` box handed in from outside; marked since final review M4), and the long upstream comment on pixel snapping there
now carries a note that its device-pixel rules hold only at a fractional scale. `util::measured_length` ceils a measured
size onto the layout unit, but a size that is a whole unit but for f32 noise is kept whole, which may round it down by up
to about 0.03 units: a latent wrap or ellipsis risk for a text measured exactly at a unit boundary, not seen in the parity
screens.

A fourth change (final review I7, 2026-11-14), marked `DILLA PATCH`: `Scene` gains `scale_factor`, set by
`Window::draw` from the window's scale before the frame finishes (`src/scene.rs`, `src/window.rs`), and
`Window::painted_scale_factor` (test support) reads it back. The wgpu renderer (gpui-pre-wgpu, above) hands it to its
shader to measure dashed borders in CSS px; the Metal and DirectX renderers ignore it. Test:
`the_scene_carries_the_scale_it_was_painted_at` in `clients/desktop/dilla-desktop/tests/vendored_patches.rs`.

A fifth change (Package 11, screen readers, 2026-11-15), marked `DILLA PATCH`, test support only: the test platform's
window has no AccessKit adapter, so nothing ever switches its accessibility tree on and no test could see one.
`Window::activate_a11y_for_test` does what a platform adapter's activation callback does (`A11y::activate_for_test` sets
the window's active flag) and refreshes; `Window::a11y_tree_update` hands back the last frame's `TreeUpdate`
(`A11y::last_tree_update`, from the copy `A11yDebug` already keeps for `debug_a11y_tree_json`). Both are
`#[cfg(any(test, feature = "test-support"))]` (`src/window.rs`, `src/window/a11y.rs`, `src/window/a11y/debug.rs`), so a
release build has neither. The automation build's `a11y` command reads the tree through them and
`clients/desktop/dilla-desktop/tests/a11y.rs` lints it per screen. Keep it until upstream's test window can be activated.

A sixth change (screen readers on macOS, 2026-11-16, owner's decision D3), marked `DILLA PATCH`
(`src/window.rs`, `src/window/a11y.rs`): a window whose AccessKit adapter activates lazily (macOS and Windows,
`a11y::BUILDS_BEFORE_ACTIVATION`) builds its accessibility tree from the first frame and keeps each frame's whole tree
(`A11y::keep_latest_tree`), and the activation callback hands that tree over (`a11y::tree_for_activation`) instead of
upstream's root-only placeholder; updates still go to the adapter only once it is activated. Why: gpui-pre-macos's
`accesskit_macos::SubclassingAdapter` activates inside the first accessibility query (VoiceOver, or an AX client such
as System Events) and answers it from whatever the callback returned. Upstream returned the root alone and forced a
refresh, but that frame comes later, AccessKit raises no event when it adds children under the root, and a hidden or
occluded window (its display link stopped) draws no frame at all. On a real Mac (macOS 27, Dilla.app 0d26bf33d) every
window's tree was therefore `AXWindow > AXGroup` with no children. Linux is unchanged (AT-SPI activates the adapter
before any query, so the forced frame lands first) and builds nothing until then. Cost on macOS and Windows: the tree is
built and cloned every frame even with no screen reader. Test-support hooks `Window::build_a11y_before_activation_for_test`
and `Window::a11y_tree_for_activation`; tests `activation_hands_a_lazy_adapter_the_whole_tree` in
`clients/desktop/dilla-desktop/tests/vendored_patches.rs` and `activation_hands_over_the_last_frames_whole_tree` in
`src/window/a11y.rs`. Keep it until upstream's activation callback returns a full tree.

A seventh change (Task 11 of the desktop test-flakes plan, 2026-11-26), marked `DILLA PATCH`, test support only:
`Window::painted_sprites` (`src/window.rs`) answers the last frame's pictures (polychrome sprites), as upstream's
`Window::painted_quads` answers its quads; `rendered_frame` is private, so a test outside this crate could not see a
picture's bounds or corner radii. `#[cfg(any(test, feature = "test-support"))]`, so a release build has none. Tests: the
`dilla-desktop-ui` attachment and picture tests (a GIF tile paints one picture; a picture's corners follow its box).
Keep it until upstream exposes the painted sprites.

An eighth change (desktop polish 2, task 8 fix rounds 1 and 2, 2026-12-01), marked `DILLA PATCH` (`src/paint_probe.rs`,
`src/text_system/line.rs`, `src/window.rs`), compiled only under `cfg(any(test, feature = "test-support"))`: probes a test
build installs with `gpui::set_paint_probe`. `ShapedLine::paint` and `WrappedLine::paint` report each row of text they paint
(its string, every glyph's bytes and advance in the window, the row's top and height, whether any glyph shows, and a number
that every row of one paint call shares), and `Window::paint_quad` reports the box and corner radii of every opaque quad.
The desktop client's automation interface builds `text-bounds` from them (the strings of the native goldens' text
sidecars, minus or cut by what a later opaque layer or a clip hides): the client's own text painter reports its lines
itself, but plain styled text and gpui-component's editors paint through GPUI. A shipping build has none of these probes:
they are not compiled without `test-support`, which only the automation feature enables. Tests:
`plain_styled_text_is_reported`, `a_wrapped_plain_text_is_one_group`, `invisible_text_is_not_reported`,
`a_glyph_shows_when_half_its_advance_does`, `a_row_is_listed_when_half_its_height_is`, `a_cover_in_the_middle_splits_a_row_into_pieces`
and `a_clipped_first_row_does_not_lend_its_group` in `clients/desktop/dilla-desktop/src/automation.rs`. Keep it while the native
goldens carry text sidecars.
The same change added `Window::painting_opacity` (`src/window.rs`), which is in every build, a shipping one too (seasonal
effects, 2026-12-25): the opacity the element being drawn is drawn at, its own times its ancestors', in prepaint or paint. The
text probes read it, and so do the client's ledges (`clients/desktop/dilla-desktop-ui/src/ledge.rs`), which record how faint
their host is for the effects layer. Test: `a_ledge_is_as_faint_as_its_host_is_drawn` in
`clients/desktop/dilla-desktop-ui/tests/ledges.rs`. Keep it until upstream makes `Window::element_opacity` public.

A drop-shadow change (live bugs #37, 2026-12-04), marked `DILLA PATCH`: in `src/window.rs`, `paint_drop_shadows` hands the
renderers the element as `snap_bounds` snaps it (the snap `paint_quad` paints its fill at), not `cover_bounds`. The renderers
now clip a drop shadow out of its element (gpui-pre-wgpu's fourth change, and the matching Metal and Direct3D changes), and
`cover_bounds` (near edge floored, far edge ceiled) can be one device px larger than the fill at an off-grid offset, which
would cut the ring's inner edge short of the box. Inset shadows keep `cover_bounds` as their clip, unchanged.

A window-control change (desktop alpha.30, Task 8, 2026-12-10), marked `DILLA PATCH`, test support only: the test
platform's window keeps the window-control hit test the window registers (`on_hit_test_window_control`, the callback
Windows' `WM_NCHITTEST` handler calls) but nothing could run it. `TestWindow::simulate_hit_test_window_control`
(`src/platform/test/window.rs`) runs it and `VisualTestContext::hit_test_window_control` (`src/app/test_context.rs`)
reads it for a test window, at the pointer's last position. Both live in the test platform, which a build without
`test-support` does not compile. Test: `the_titlebar_is_a_drag_area_but_its_controls_are_not` in
`clients/desktop/dilla-desktop/tests/shell.rs`. Keep it until upstream's test window exposes the hit test.

A screen reader action change (voice room, 2026-12-28), marked `DILLA PATCH`, test support only:
`Window::a11y_action_for_test` (`src/window.rs`) runs an action a screen reader asks for, as the platform adapter's action
callback does; `handle_a11y_action` is private to the crate, so no client test could press a node. Without a listener of the
element's own, GPUI answers a click by a mouse press at the centre of its box, which for a tile that is scrolled away is
another control. Test: `a_screen_reader_s_press_stays_on_its_tile` in `clients/desktop/dilla-desktop/tests/voice.rs`. Keep it
until upstream's test window takes accessibility actions.

A reused-paint change (Windows title-bar drag areas, 2026-12-18), marked `DILLA PATCH` in `src/window.rs`: `PaintIndex`
gains `window_control_hitboxes_index`, filled by `paint_index()`, and `reuse_paint` copies that range of the rendered frame's
`window_control_hitboxes` into the next frame (it copied the scene, listeners, cursors and tab stops, but not these, and
`Frame::clear` empties the list every frame). Without it a frame that reuses a cached view's paint (the app view's own notify,
every video frame in a call) left the title bar, which sits in cached views, with no drag hitbox, so Windows'
`WM_NCHITTEST` answered client area and the window could not be moved until a full refresh. The hitbox ids stay valid
because `reuse_prepaint` copies the hitboxes as they are. macOS and Linux move the window from mouse listeners, which were
already copied. Tests: `a_cached_view_keeps_its_window_control_area_when_its_paint_is_reused` and
`the_titlebar_is_a_drag_area_but_its_controls_are_not` (which sweeps the bar after a frame that reuses the cached shell) in
`clients/desktop/dilla-desktop/tests/shell.rs`; the crate's own lib tests do not build from this copy (upstream's assets and
dev-dependencies are not vendored), so the tests live in the client. Keep it until upstream's `reuse_paint` copies them.
