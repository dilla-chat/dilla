//! The vendored LiveKit SDK's start-bitrate patch (core/vendor/README.md, "livekit 0.11.0", the second change), run as
//! code. Cargo cannot test the vendored crate from this workspace: the crate is outside it and has dev-dependencies. So
//! this takes the patched code out of the vendored file as text, puts it between stand-ins for libwebrtc's types,
//! compiles that with `rustc --test` and runs it. Taken out:
//!
//! - upstream's start-bitrate rules (`compute_start_bitrate_kbps` and its constants), with upstream's tests of them;
//! - `apply_start_bitrate`, the patch's call into libwebrtc;
//! - the block of `create_and_send_offer` that calls it, from the hint's decision to the one-shot latch;
//! - upstream's rewrite of the offer (`munge_x_google_start_bitrate`), which the patched block no longer calls.
//!
//! The stand-ins record what they are given, and the tests in [`TESTS`] read it: the first offer after a video publish
//! gives libwebrtc the start bitrate once, in bits per second, with no minimum and no maximum, and the offer that
//! becomes the local description is the one that came in, byte for byte.
//!
//! And no line of the vendored file calls that rewrite as `Self::munge_x_google_start_bitrate(`, inside the block or
//! outside it ([`calls_the_rewrite`]).
//!
//! The pin fails when a piece is not found, when the pieces do not compile, when a test fails, and when the tests that
//! passed are not exactly the expected ones. The `_fails_the_pin` tests below show it failing: each changes the
//! vendored text in one place and expects the failure.
//!
//! Linux only. The patch is the same Rust on every OS, and one OS's compiler is enough to run it.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

const SOURCE: &str =
    include_str!("../../../../core/vendor/livekit/src/rtc_engine/peer_transport.rs");

/// Upstream's tests of `compute_start_bitrate_kbps` in livekit 0.11.0, by name. An SDK update that adds, drops or
/// renames one fails the pin until this list follows: the value the patch hands to libwebrtc comes from that function.
const UPSTREAM_TESTS: [&str; 5] = [
    "slow_connection_setup_leaves_screen_share_uncapped",
    "start_bitrate_caps_camera_but_not_screen_share",
    "start_bitrate_is_ninety_percent_of_target",
    "start_bitrate_ramps_down_with_connection_setup_time",
    "start_bitrate_skipped_below_target_floor",
];

/// The pin's own tests ([`TESTS`]), by name.
const OWN_TESTS: [&str; 6] = [
    "a_screen_share_starts_at_ninety_percent_of_its_target",
    "a_start_bitrate_libwebrtc_refuses_is_given_again_with_the_next_offer",
    "an_offer_before_any_video_publish_gives_no_start_bitrate",
    "an_offer_libwebrtc_refuses_does_not_spend_the_hint",
    "the_first_video_offer_gives_libwebrtc_the_start_bitrate_and_is_not_rewritten",
    "the_start_bitrate_is_given_once_per_connection",
];

/// What stands in for the `log` crate, libwebrtc's types and the SDK's own, around the code taken from the vendored
/// file. `PeerConnection` records what it is given and can be told to refuse it.
const STAND_INS: &str = r#"#![allow(dead_code, unused_assignments, unused_mut, unused_variables)]

use std::cell::{Cell, RefCell};
use std::time::Duration;

mod log {
    macro_rules! line {
        ($($t:tt)*) => {{
            let _ = format!($($t)*);
        }};
    }
    pub(crate) use line as debug;
    pub(crate) use line as info;
    pub(crate) use line as warn;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BitrateSettings {
    pub min_bitrate_bps: Option<u64>,
    pub start_bitrate_bps: Option<u64>,
    pub max_bitrate_bps: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtcErrorType {
    InvalidState,
}

#[derive(Debug)]
pub struct RtcError {
    pub error_type: RtcErrorType,
    pub message: String,
}

fn refused() -> RtcError {
    RtcError { error_type: RtcErrorType::InvalidState, message: "refused".into() }
}

#[derive(Debug, Clone, Copy)]
pub struct SdpType;

/// An offer: its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDescription(pub String);

impl SessionDescription {
    /// Upstream's rewrite parses what it wrote; the patched block parses nothing.
    pub fn parse(sdp: &str, _: SdpType) -> Result<Self, String> {
        Ok(Self(sdp.to_owned()))
    }

    pub fn sdp_type(&self) -> SdpType {
        SdpType
    }
}

#[derive(Default)]
pub struct PeerConnection {
    pub refuse_bitrate: Cell<bool>,
    pub refuse_offer: Cell<bool>,
    pub bitrates: RefCell<Vec<BitrateSettings>>,
    pub local: RefCell<Vec<SessionDescription>>,
}

impl PeerConnection {
    pub fn set_bitrate(&self, settings: BitrateSettings) -> Result<(), RtcError> {
        if self.refuse_bitrate.get() {
            return Err(refused());
        }
        self.bitrates.borrow_mut().push(settings);
        Ok(())
    }

    pub async fn set_local_description(&self, offer: SessionDescription) -> Result<(), RtcError> {
        if self.refuse_offer.get() {
            return Err(refused());
        }
        self.local.borrow_mut().push(offer);
        Ok(())
    }
}

/// The fields of the SDK's `TransportInner` that the block reads and writes.
#[derive(Default)]
pub struct TransportInner {
    pub max_send_bitrate_bps: Option<u64>,
    pub max_send_bitrate_is_screen_share: bool,
    pub connection_setup_time: Option<Duration>,
    pub start_bitrate_applied: bool,
}

#[derive(Default)]
pub struct PeerTransport {
    pub peer_connection: PeerConnection,
}
"#;

/// The pin's tests, and what drives the block's one `.await`.
const TESTS: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;

    /// The stand-ins never wait, so one poll finishes the block.
    fn run<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(out) = future.as_mut().poll(&mut cx) {
                return out;
            }
        }
    }

    /// The shape of the SDK's single PC offer once a camera is published: a receive-only section for a subscribed
    /// microphone and one for a subscribed camera, and a send-only section for the own camera.
    const OFFER: &str = "v=0\r\n\
o=- 0 0 IN IP4 127.0.0.1\r\n\
s=-\r\n\
t=0 0\r\n\
a=group:BUNDLE 0 1 2\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n\
a=mid:0\r\n\
a=recvonly\r\n\
a=rtpmap:111 opus/48000/2\r\n\
a=fmtp:111 minptime=10;useinbandfec=1\r\n\
m=video 9 UDP/TLS/RTP/SAVPF 96 97\r\n\
a=mid:1\r\n\
a=recvonly\r\n\
a=rtpmap:96 VP8/90000\r\n\
a=rtpmap:97 rtx/90000\r\n\
a=fmtp:97 apt=96\r\n\
m=video 9 UDP/TLS/RTP/SAVPF 96 97\r\n\
a=mid:2\r\n\
a=sendonly\r\n\
a=rtpmap:96 VP8/90000\r\n\
a=rtpmap:97 rtx/90000\r\n\
a=fmtp:97 apt=96\r\n";

    const AUDIO_ONLY: &str = "v=0\r\n\
o=- 0 0 IN IP4 127.0.0.1\r\n\
s=-\r\n\
t=0 0\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n\
a=mid:0\r\n\
a=sendonly\r\n\
a=rtpmap:111 opus/48000/2\r\n";

    /// A transport whose video publish set `target_bps`, on a connection that was set up fast.
    fn publishing(target_bps: u64, screen: bool) -> TransportInner {
        TransportInner {
            max_send_bitrate_bps: Some(target_bps),
            max_send_bitrate_is_screen_share: screen,
            connection_setup_time: Some(Duration::from_millis(60)),
            start_bitrate_applied: false,
        }
    }

    fn offer(sdp: &str) -> SessionDescription {
        SessionDescription(sdp.to_owned())
    }

    fn start_only(bps: u64) -> BitrateSettings {
        BitrateSettings { min_bitrate_bps: None, start_bitrate_bps: Some(bps), max_bitrate_bps: None }
    }

    #[test]
    fn the_first_video_offer_gives_libwebrtc_the_start_bitrate_and_is_not_rewritten() {
        let transport = PeerTransport::default();
        let mut inner = publishing(4_500_000, false);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert_eq!(
            *transport.peer_connection.local.borrow(),
            [offer(OFFER)],
            "the offer that becomes the local description is the one that came in, byte for byte"
        );
        // A camera's start is capped at 1000 kb/s; libwebrtc takes bits per second, and no min or max.
        assert_eq!(*transport.peer_connection.bitrates.borrow(), [start_only(1_000_000)]);
        assert!(inner.start_bitrate_applied);
    }

    #[test]
    fn a_screen_share_starts_at_ninety_percent_of_its_target() {
        let transport = PeerTransport::default();
        let mut inner = publishing(8_400_000, true);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert_eq!(*transport.peer_connection.bitrates.borrow(), [start_only(7_560_000)]);
        assert_eq!(*transport.peer_connection.local.borrow(), [offer(OFFER)]);
    }

    #[test]
    fn the_start_bitrate_is_given_once_per_connection() {
        let transport = PeerTransport::default();
        let mut inner = publishing(4_500_000, false);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        // A later offer, with a larger target: libwebrtc is not asked again (a start resets a converged estimate).
        inner.max_send_bitrate_bps = Some(8_400_000);
        inner.max_send_bitrate_is_screen_share = true;
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert_eq!(*transport.peer_connection.bitrates.borrow(), [start_only(1_000_000)]);
        assert_eq!(*transport.peer_connection.local.borrow(), [offer(OFFER), offer(OFFER)]);
    }

    #[test]
    fn an_offer_before_any_video_publish_gives_no_start_bitrate() {
        // No target yet: the offer holds the subscribed camera's section, and no video was published.
        let transport = PeerTransport::default();
        let mut inner = TransportInner::default();
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert!(transport.peer_connection.bitrates.borrow().is_empty());
        assert!(!inner.start_bitrate_applied);
        // A target, and an offer with no video codec in it.
        let mut inner = publishing(4_500_000, false);
        run(transport.offer(&mut inner, offer(AUDIO_ONLY))).unwrap();
        assert!(transport.peer_connection.bitrates.borrow().is_empty());
        assert!(!inner.start_bitrate_applied);
        assert_eq!(*transport.peer_connection.local.borrow(), [offer(OFFER), offer(AUDIO_ONLY)]);
    }

    #[test]
    fn a_start_bitrate_libwebrtc_refuses_is_given_again_with_the_next_offer() {
        let transport = PeerTransport::default();
        let mut inner = publishing(4_500_000, false);
        transport.peer_connection.refuse_bitrate.set(true);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert!(!inner.start_bitrate_applied, "a refused start does not spend the one-shot hint");
        assert_eq!(*transport.peer_connection.local.borrow(), [offer(OFFER)], "the offer goes on");
        transport.peer_connection.refuse_bitrate.set(false);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert_eq!(*transport.peer_connection.bitrates.borrow(), [start_only(1_000_000)]);
        assert!(inner.start_bitrate_applied);
    }

    #[test]
    fn an_offer_libwebrtc_refuses_does_not_spend_the_hint() {
        let transport = PeerTransport::default();
        let mut inner = publishing(4_500_000, false);
        transport.peer_connection.refuse_offer.set(true);
        assert!(run(transport.offer(&mut inner, offer(OFFER))).is_err());
        assert!(!inner.start_bitrate_applied);
        transport.peer_connection.refuse_offer.set(false);
        run(transport.offer(&mut inner, offer(OFFER))).unwrap();
        assert_eq!(transport.peer_connection.bitrates.borrow().last(), Some(&start_only(1_000_000)));
        assert!(inner.start_bitrate_applied);
    }

    // Upstream's tests of `compute_start_bitrate_kbps`, as the vendored file has them.
"#;

/// What the block of `create_and_send_offer` stands in: the method the tests call. `sdp` is the offer's text, as in the
/// SDK. [`BLOCK_TAIL`] closes the block's last `if`, the method and the `impl`.
const BLOCK_HEAD: &str = "
    pub async fn offer(
        &self,
        inner: &mut TransportInner,
        mut offer: SessionDescription,
    ) -> Result<(), RtcError> {
        let sdp = offer.0.clone();
";

const BLOCK_TAIL: &str = "
        }
        Ok(())
    }
}
";

/// The lines of `source` from its one line that starts with `first` to the next line that is `last`, both included.
fn piece(source: &str, first: &str, last: &str) -> Result<String, String> {
    let lines: Vec<&str> = source.lines().collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].starts_with(first))
        .collect();
    let &[start] = starts.as_slice() else {
        return Err(format!(
            "`{}` starts {} lines of the vendored file, not one",
            first.trim(),
            starts.len()
        ));
    };
    let len = lines[start..]
        .iter()
        .position(|l| *l == last)
        .ok_or_else(|| format!("no `{last}` line after `{}`", first.trim()))?;
    Ok(lines[start..=start + len].join("\n"))
}

/// The one line of `source` that starts with `first`.
fn one_line<'a>(source: &'a str, first: &str) -> Result<&'a str, String> {
    let mut lines = source.lines().filter(|l| l.starts_with(first));
    match (lines.next(), lines.next()) {
        (Some(line), None) => Ok(line),
        _ => Err(format!(
            "`{}` does not start exactly one line of the vendored file",
            first.trim()
        )),
    }
}

/// Each `#[test]` of the vendored file's `mod tests` that calls `compute_start_bitrate_kbps`, whole.
fn upstream_tests(source: &str) -> Result<Vec<String>, String> {
    let lines: Vec<&str> = source.lines().collect();
    let tests_at = lines
        .iter()
        .position(|l| *l == "mod tests {")
        .ok_or("the vendored file has no `mod tests {`")?;
    let mut found = Vec::new();
    let mut i = tests_at;
    while i + 1 < lines.len() {
        if lines[i] == "    #[test]" && lines[i + 1].starts_with("    fn ") {
            let len = lines[i..]
                .iter()
                .position(|l| *l == "    }")
                .ok_or("a test of the vendored file has no end")?;
            let test = &lines[i..=i + len];
            if test
                .iter()
                .any(|l| l.contains("compute_start_bitrate_kbps("))
            {
                found.push(test.join("\n"));
            }
            i += len;
        }
        i += 1;
    }
    Ok(found)
}

/// The program the pin compiles: the stand-ins, the vendored code inside `impl PeerTransport`, and the tests.
fn program(source: &str) -> Result<String, String> {
    let mut out = String::from(STAND_INS);
    out.push_str("\nimpl PeerTransport {\n");
    for name in [
        "MAX_START_BITRATE_KBPS",
        "MIN_TARGET_BITRATE_KBPS",
        "SETUP_TIME_FOR_MAX_BITRATE",
        "SETUP_TIME_FOR_MIN_BITRATE",
    ] {
        let line = one_line(source, &format!("    const {name}: "))?;
        if !line.ends_with(';') {
            return Err(format!("the constant {name} is not one line"));
        }
        out.push_str(line);
        out.push('\n');
    }
    for name in [
        "compute_start_bitrate_kbps",
        "apply_start_bitrate",
        "is_video_codec",
        "munge_x_google_start_bitrate",
    ] {
        out.push('\n');
        out.push_str(&piece(source, &format!("    fn {name}("), "    }")?);
        out.push('\n');
    }
    // The block: from the decision whether this offer gives the hint, through the offer becoming the local
    // description, to the latch.
    let block = piece(
        source,
        "        let mut applied_start_bitrate = false;",
        "            inner.start_bitrate_applied = true;",
    )?;
    out.push_str(BLOCK_HEAD);
    out.push_str(&block);
    out.push_str(BLOCK_TAIL);
    out.push_str(TESTS);
    for test in upstream_tests(source)? {
        out.push('\n');
        out.push_str(&test);
        out.push('\n');
    }
    out.push_str("}\n");
    Ok(out)
}

/// The compiler beside the cargo that runs this test, else the one on the PATH.
fn rustc() -> PathBuf {
    std::env::var_os("CARGO")
        .map(|cargo| PathBuf::from(cargo).with_file_name("rustc"))
        .filter(|rustc| rustc.exists())
        .unwrap_or_else(|| PathBuf::from("rustc"))
}

/// A directory of this test's own under cargo's scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "vendored-livekit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the pin on `source` (the text of a `peer_transport.rs`): the names of the tests that passed, or why it failed.
fn pin(source: &str) -> Result<Vec<String>, String> {
    // One compiler at a time: the tests of this file run side by side.
    static ONE: Mutex<()> = Mutex::new(());
    let program = program(source)?;
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let scratch = Scratch::new();
    let (file, binary) = (scratch.0.join("pin.rs"), scratch.0.join("pin"));
    std::fs::write(&file, program).unwrap();
    let compiled = Command::new(rustc())
        .args(["--edition", "2021", "--test", "-A", "warnings"])
        .args(["-C", "debuginfo=0", "-o"])
        .arg(&binary)
        .arg(&file)
        .output()
        .map_err(|e| format!("rustc did not start: {e}"))?;
    if !compiled.status.success() {
        return Err(format!(
            "the code taken from the vendored file does not compile:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        ));
    }
    let ran = Command::new(&binary)
        .arg("--test-threads=1")
        .output()
        .map_err(|e| format!("the compiled tests did not start: {e}"))?;
    let stdout = String::from_utf8_lossy(&ran.stdout).into_owned();
    if !ran.status.success() {
        return Err(format!("a test of the vendored code failed:\n{stdout}"));
    }
    let mut passed: Vec<String> = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("test tests::")?.strip_suffix(" ... ok"))
        .map(str::to_owned)
        .collect();
    passed.sort();
    Ok(passed)
}

/// `source` with its one `from` replaced by `to`.
fn changed(source: &str, from: &str, to: &str) -> String {
    assert_eq!(
        source.matches(from).count(),
        1,
        "the vendored file has `{from}` once"
    );
    source.replacen(from, to, 1)
}

/// Whether the SDK's own code in `source` rewrites an offer for the start bitrate, anywhere: the block that [`pin`] runs
/// is only a part of the file. Only the spelling `Self::` is searched, which is the one livekit 0.11.0 uses: upstream's
/// tests of the rewrite write `PeerTransport::` and do not count, and a call of the SDK's own in that spelling would be
/// missed.
fn calls_the_rewrite(source: &str) -> bool {
    source.contains("Self::munge_x_google_start_bitrate(")
}

/// The patch's statement in `create_and_send_offer`.
const PATCHED_CALL: &str = "                applied_start_bitrate =
                    Self::apply_start_bitrate(&self.peer_connection, start_kbps);
";

/// What livekit 0.11.0 has in its place: the rewrite of the offer.
const UPSTREAM_REWRITE: &str =
    "                let munged = Self::munge_x_google_start_bitrate(&sdp, start_kbps);
                if munged != sdp {
                    log::debug!(\"SDP munged successfully for video codec\");
                    match SessionDescription::parse(&munged, offer.sdp_type()) {
                        Ok(parsed) => {
                            offer = parsed;
                            applied_start_bitrate = true;
                        }
                        Err(e) => log::warn!(
                            \"Failed to parse munged SDP, falling back to original offer: {e}\"
                        ),
                    }
                } else {
                    log::debug!(\"SDP munging produced no changes\");
                }
";

/// The patch as vendored: the pin's own tests and upstream's all ran and passed, and nothing else ran in their place.
#[test]
fn the_start_bitrate_goes_through_libwebrtc_s_api_and_the_offer_is_not_rewritten() {
    let passed = pin(SOURCE).unwrap_or_else(|why| panic!("{why}"));
    let mut expected: Vec<&str> = OWN_TESTS.iter().chain(&UPSTREAM_TESTS).copied().collect();
    expected.sort_unstable();
    assert_eq!(passed, expected);
    assert!(
        !calls_the_rewrite(SOURCE),
        "the vendored SDK writes the start bitrate into the offer again"
    );
}

/// Upstream's rewrite before the block, beside the patch's call: the block passes, and the call is seen.
#[test]
fn a_rewrite_outside_the_block_is_seen() {
    let start = "        let mut applied_start_bitrate = false;\n";
    let moved = changed(
        SOURCE,
        start,
        &format!("        sdp = Self::munge_x_google_start_bitrate(&sdp, 1000);\n{start}"),
    );
    assert!(pin(&moved).is_ok(), "the block alone does not show it");
    assert!(calls_the_rewrite(&moved));
}

/// Upstream's rewrite back in the block: the offer that becomes the local description is no longer the one that came
/// in (every video section has the hint), and libwebrtc's API is not called.
#[test]
fn upstream_s_rewrite_of_the_offer_fails_the_pin() {
    let why = pin(&changed(SOURCE, PATCHED_CALL, UPSTREAM_REWRITE)).unwrap_err();
    assert!(
        why.contains("the_first_video_offer_gives_libwebrtc_the_start_bitrate_and_is_not_rewritten ... FAILED"),
        "{why}"
    );
    assert!(why.contains("x-google-start-bitrate=1000"), "{why}");
}

/// The start handed over in kilobits: libwebrtc would start the call's video at 1000 bits a second.
#[test]
fn a_start_bitrate_in_kilobits_fails_the_pin() {
    let why = pin(&changed(
        SOURCE,
        "start_bitrate_bps: Some(u64::from(start_bitrate_kbps) * 1000),",
        "start_bitrate_bps: Some(u64::from(start_bitrate_kbps)),",
    ))
    .unwrap_err();
    assert!(
        why.contains("the_first_video_offer_gives_libwebrtc_the_start_bitrate_and_is_not_rewritten ... FAILED"),
        "{why}"
    );
}

/// A maximum beside the start: it would cap everything the connection sends, not one track.
#[test]
fn a_maximum_beside_the_start_fails_the_pin() {
    let why = pin(&changed(
        SOURCE,
        "start_bitrate_bps: Some(u64::from(start_bitrate_kbps) * 1000),",
        "start_bitrate_bps: Some(u64::from(start_bitrate_kbps) * 1000),
            max_bitrate_bps: Some(u64::from(start_bitrate_kbps) * 1000),",
    ))
    .unwrap_err();
    assert!(
        why.contains("the_first_video_offer_gives_libwebrtc_the_start_bitrate_and_is_not_rewritten ... FAILED"),
        "{why}"
    );
}

/// A file without the patch's function (livekit 0.11.0 as published, or a later copy the patch was not carried to).
#[test]
fn a_file_without_the_patch_fails_the_pin() {
    let call = piece(SOURCE, "    fn apply_start_bitrate(", "    }").unwrap();
    let why = pin(&changed(SOURCE, &call, "")).unwrap_err();
    assert!(
        why.contains("`fn apply_start_bitrate(` starts 0 lines"),
        "{why}"
    );
}
