//! Application audio (GPUI parity plan Package 3; beta.5 `native-audio.ts` and `packages/desktop/native/*`, ported
//! in-process): the sound of one chosen application, captured from that application's own playback streams only,
//! never a sink or the system monitor, and never Dilla's own process tree (its call audio). The capture is 48 kHz
//! stereo f32, handed over in 10 ms frames ([`FRAME_SAMPLES`] interleaved samples), each sample checked finite and
//! clamped to [-1, 1] ([`PcmFrames`]). [`crate::Call::publish_app_audio`] publishes it as the screen-audio slot,
//! sealed like every other frame; a sender that cannot be bound to that slot sends nothing.
//!
//! - Linux ([`linux`]): PipeWire. The capture stream (`dilla-application-capture`) does not connect on its own: it is
//!   linked port by port to the chosen process's `Stream/Output/Audio` nodes (and to any it opens later).
//! - Windows (`windows.rs`, build 19041 and later): WASAPI process loopback for the chosen process and its child
//!   processes; [`AppAudioError::Unsupported`] on older builds.
//! - macOS (`macos.rs`, 14.2 and later): a CoreAudio process tap on the chosen process (and its playing descendants)
//!   in a private aggregate device, converted to 48 kHz when the device runs at another rate;
//!   [`AppAudioError::Unsupported`] on older versions.
//!
//! The platform-independent half (frame cutting, the sample check, the own-tree exclusion, the list's bounds) is
//! `frames.rs`, shared by every platform.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

mod frames;
#[cfg(target_os = "linux")]
// What finds a shared window's sound is called with `share` only.
#[cfg_attr(not(feature = "share"), allow(dead_code))]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub use frames::{PcmFrames, ProcFacts, app_of_window, app_of_wine_window, cap_sources, in_tree};

/// 48 kHz, stereo.
pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// One 10 ms frame: 480 sample frames, interleaved stereo (beta.5 `PCMFrames`: 960 samples).
pub const FRAME_SAMPLES: usize = 960;
/// beta.5 `parseAudioSources`: at most 256 applications, a label of at most 512 characters.
pub const MAX_SOURCES: usize = 256;
pub const MAX_LABEL: usize = 512;
/// beta.5's chunk bound: a larger chunk is refused.
pub const MAX_CHUNK_BYTES: usize = 1024 * 1024;
/// Process loopback's first build (Windows 10 2004).
pub const MIN_WINDOWS_BUILD: u32 = 19_041;

/// One application that is playing: its first playback stream's serial and its process id (beta.5's `serial:pid`), and
/// the name it gives itself.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppSource {
    pub serial: u64,
    pub pid: u32,
    pub label: String,
}

impl AppSource {
    /// Every application's sound but Dilla's own (a whole screen's share, Jonas 2026-12-16): no one process, so no
    /// serial and no pid (a listed source always has both, [`cap_sources`]), and no name of its own (the UI names it).
    /// [`start`] captures every playback stream outside Dilla's process tree, those that open later included; where
    /// [`all_but_own_supported`] is false it is [`AppAudioError::Unsupported`].
    pub fn all_but_own() -> Self {
        Self {
            serial: 0,
            pid: 0,
            label: String::new(),
        }
    }

    /// Whether this is [`AppSource::all_but_own`].
    pub fn is_all_but_own(&self) -> bool {
        self.serial == 0 && self.pid == 0
    }
}

/// Whether this system can capture every application's sound but Dilla's own ([`AppSource::all_but_own`]): Linux
/// (PipeWire) only.
pub fn all_but_own_supported() -> bool {
    cfg!(target_os = "linux")
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppAudioError {
    /// This system has no application capture (macOS before 14.2, Windows before build 19041).
    #[error("application audio is not available on this system")]
    Unsupported,
    /// The audio server refused or could not be reached.
    #[error("the audio server: {0}")]
    Server(String),
    /// The chosen application is gone.
    #[error("the application is no longer playing")]
    Gone,
    /// A malformed frame or chunk: the capture ends (beta.5 stops on an invalid sample).
    #[error("invalid audio: {0}")]
    Invalid(&'static str),
}

impl AppAudioError {
    /// The variant's name for a log line, never its text (the audio server's message can name an application).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Server(_) => "server",
            Self::Gone => "gone",
            Self::Invalid(_) => "invalid",
        }
    }
}

/// Whether this system can capture an application's sound at all: Linux (PipeWire), Windows build 19041 and later,
/// macOS 14.2 and later; nowhere else. The same version check [`sources`] and [`start`] answer
/// [`AppAudioError::Unsupported`] with, read once and kept: it asks no permission, lists nothing and starts no capture,
/// so the UI may call it on every frame.
pub fn supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            true
        }
        #[cfg(target_os = "windows")]
        {
            windows::supported().is_ok()
        }
        #[cfg(target_os = "macos")]
        {
            macos::supported().is_ok()
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            false
        }
    })
}

/// Whether Windows `major`.`build` has process loopback (Windows 10 build [`MIN_WINDOWS_BUILD`], and any later major).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_build_supported(major: u32, build: u32) -> bool {
    major > 10 || (major == 10 && build >= MIN_WINDOWS_BUILD)
}

/// The applications that are playing now, Dilla's own process tree left out (`excluded`: this process).
pub fn sources() -> Result<Vec<AppSource>, AppAudioError> {
    #[cfg(target_os = "linux")]
    {
        linux::sources(std::process::id()).map(cap_sources)
    }
    #[cfg(target_os = "windows")]
    {
        windows::sources(std::process::id()).map(cap_sources)
    }
    #[cfg(target_os = "macos")]
    {
        macos::sources(std::process::id()).map(cap_sources)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Err(AppAudioError::Unsupported)
    }
}

/// #37: why a shared window brings no sound. Logged by its [`NoWindowSound::code`] only: never a pid, a title or an
/// application's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWindowSound {
    /// The system portal chose the source: Dilla never learns the window.
    Portal,
    /// The window's owner could not be read (or the source is a whole screen).
    OwnerUnknown,
    /// Neither the owner nor its descendants play anything, or the application list could not be read.
    OwnerNotPlaying,
}

impl NoWindowSound {
    /// The log code: `portal`, `owner_unknown` or `owner_not_playing`.
    pub fn code(self) -> &'static str {
        match self {
            NoWindowSound::Portal => "portal",
            NoWindowSound::OwnerUnknown => "owner_unknown",
            NoWindowSound::OwnerNotPlaying => "owner_not_playing",
        }
    }
}

#[cfg(all(feature = "share", not(any(target_os = "android", target_os = "ios"))))]
/// The application whose sound a shared window plays ([`window_sound`]); `None` for any reason.
pub fn sound_of_window(source: &crate::sources::desktop::DesktopSource) -> Option<AppSource> {
    window_sound(source).ok()
}

#[cfg(all(feature = "share", not(any(target_os = "android", target_os = "ios"))))]
/// The application whose sound a shared window plays, or why there is none:
/// [`crate::sources::desktop::window_owner_pid`], then [`sources`], then [`app_of_window`] with this platform's parents:
/// - Linux: `linux::parent`, `/proc`.
/// - Windows: one `windows::parents()` snapshot.
/// - macOS: `macos::parent`.
///
/// Blocking: off the UI thread.
pub fn window_sound(
    source: &crate::sources::desktop::DesktopSource,
) -> Result<AppSource, NoWindowSound> {
    // A screen, the portal and an unreadable owner cost no audio-server round trip.
    if crate::sources::desktop::portal() {
        return Err(NoWindowSound::Portal);
    }
    let owner =
        crate::sources::desktop::window_owner_pid(source).ok_or(NoWindowSound::OwnerUnknown)?;
    let listed = match sources() {
        Ok(listed) => listed,
        Err(e) => {
            log::debug!(
                "app audio: no application list for a shared window ({})",
                e.code()
            );
            return Err(NoWindowSound::OwnerNotPlaying);
        }
    };
    found_of_window(owner, &listed).ok_or(NoWindowSound::OwnerNotPlaying)
}

#[cfg(all(feature = "share", not(any(target_os = "android", target_os = "ios"))))]
/// [`app_of_window`] for `owner` among `listed`, with this platform's parents; on Linux [`app_of_wine_window`], so a
/// Wine or Proton window finds its game's sound in another Wine process of its prefix.
fn found_of_window(owner: u32, listed: &[AppSource]) -> Option<AppSource> {
    let own = std::process::id();
    #[cfg(target_os = "linux")]
    {
        app_of_wine_window(owner, own, listed, linux::parent, linux::facts)
    }
    #[cfg(target_os = "windows")]
    {
        let parents = windows::parents();
        app_of_window(owner, own, listed, |pid| parents.get(&pid).copied())
    }
    #[cfg(target_os = "macos")]
    {
        app_of_window(owner, own, listed, macos::parent)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (owner, own, listed);
        None
    }
}

/// Starts capturing `source` (its whole process: every playback stream it has or opens; [`AppSource::all_but_own`]:
/// every playback stream outside Dilla's process tree). Each 10 ms frame goes to `frames`; when the application goes
/// away or the server ends the capture, `ended` is called once. Dropping the handle stops the capture.
pub fn start(
    source: &AppSource,
    frames: Box<dyn FnMut(Vec<f32>) + Send>,
    ended: Box<dyn FnOnce() + Send>,
) -> Result<AppCapture, AppAudioError> {
    #[cfg(target_os = "linux")]
    {
        linux::start(source, std::process::id(), frames, ended)
    }
    #[cfg(target_os = "windows")]
    {
        if source.is_all_but_own() {
            return Err(AppAudioError::Unsupported);
        }
        windows::start(source, std::process::id(), frames, ended)
    }
    #[cfg(target_os = "macos")]
    {
        if source.is_all_but_own() {
            return Err(AppAudioError::Unsupported);
        }
        macos::start(source, std::process::id(), frames, ended)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (source, frames, ended);
        Err(AppAudioError::Unsupported)
    }
}

/// A running application capture. Dropping it stops it (the capture thread ends within 100 ms).
pub struct AppCapture {
    stop: Arc<AtomicBool>,
    label: String,
}

impl AppCapture {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "windows", target_os = "macos")),
        allow(dead_code)
    )]
    pub(crate) fn new(stop: Arc<AtomicBool>, label: String) -> Self {
        Self { stop, label }
    }

    /// The application's name (the tray's "Sharing application sound: {label}").
    pub fn label(&self) -> &str {
        &self.label
    }
}

impl Drop for AppCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// A process's parent from `/proc/<pid>/stat` (the field after the command's closing parenthesis and the state).
pub fn parent_from_stat(stat: &str) -> Option<u32> {
    let end = stat.rfind(')')?;
    let mut fields = stat.get(end + 2..)?.split_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse().ok()
}

/// Little-endian f32 samples to 16-bit PCM (the encoder's input), clamped.
pub fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn a_non_finite_sample_or_an_oversized_chunk_ends_the_capture() {
        let mut p = PcmFrames::default();
        let mut bad = vec![0.0f32; FRAME_SAMPLES];
        bad[5] = f32::NAN;
        assert_eq!(
            p.push(&le(&bad), |_| {}),
            Err(AppAudioError::Invalid("sample"))
        );
        let mut p = PcmFrames::default();
        bad[5] = f32::INFINITY;
        assert!(p.push(&le(&bad), |_| {}).is_err());
        assert_eq!(
            PcmFrames::default().push(&vec![0; MAX_CHUNK_BYTES + 1], |_| {}),
            Err(AppAudioError::Invalid("chunk"))
        );
    }

    /// native-audio.ts `parseAudioSources`: one entry per id, a name for every source, at most 256, labels at most 512.
    #[test]
    fn the_source_list_is_bounded_and_named() {
        let s = |serial, pid, label: &str| AppSource {
            serial,
            pid,
            label: label.to_owned(),
        };
        let long = "x".repeat(600);
        let out = cap_sources(vec![
            s(1, 10, "Music"),
            s(1, 10, "Music again"),
            s(2, 11, " "),
            s(3, 12, &long),
            s(0, 13, "no serial"),
            s(4, 0, "no pid"),
        ]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1].label, "Application 11");
        assert_eq!(out[2].label.chars().count(), MAX_LABEL);
        let many: Vec<AppSource> = (1..400).map(|i| s(i, i as u32, "a")).collect();
        assert_eq!(cap_sources(many).len(), MAX_SOURCES);
    }

    /// Process loopback came with Windows 10 2004 (build 19041); Windows 11 (still major 10, build 22000+) has it.
    #[test]
    fn windows_has_application_audio_from_build_19041() {
        assert!(!windows_build_supported(6, 9600), "8.1");
        assert!(!windows_build_supported(10, 18363), "10 1909");
        assert!(!windows_build_supported(10, 19040));
        assert!(windows_build_supported(10, 19041), "10 2004");
        assert!(windows_build_supported(10, 22631), "11 23H2");
        assert!(windows_build_supported(11, 0));
    }

    /// Linux always has it (PipeWire); the check reads nothing that could ask or start, and answers the same twice.
    #[test]
    fn the_support_check_is_stable() {
        assert_eq!(supported(), supported());
        #[cfg(target_os = "linux")]
        assert!(supported());
    }

    /// beta.5 `excluded`: Dilla's whole process tree is left out, and only it.
    #[test]
    fn dillas_process_tree_is_excluded() {
        // 1 <- 100 (dilla) <- 200 (its audio child) <- 300; 400 is another app under 1.
        let parent = |pid| match pid {
            100 => Some(1),
            200 => Some(100),
            300 => Some(200),
            400 => Some(1),
            _ => None,
        };
        assert!(in_tree(100, 100, parent));
        assert!(in_tree(300, 100, parent));
        assert!(!in_tree(400, 100, parent));
        assert!(!in_tree(1, 100, parent));
        let cycle = |pid| Some(if pid == 5 { 6 } else { 5 });
        assert!(!in_tree(5, 100, cycle), "a cycle ends the walk");
        assert_eq!(
            parent_from_stat("4242 (pw (play)) S 4100 4242 4100 0"),
            Some(4100)
        );
        assert_eq!(parent_from_stat("garbage"), None);
        assert_eq!(
            to_i16(&[1.0, -1.0, 0.0, 2.0]),
            vec![32767, -32767, 0, 32767]
        );
    }
}

#[cfg(test)]
mod code_tests {
    use super::AppAudioError;

    #[test]
    fn app_audio_error_code_names_the_variant() {
        assert_eq!(AppAudioError::Unsupported.code(), "unsupported");
        assert_eq!(
            AppAudioError::Server("node Firefox".into()).code(),
            "server"
        );
        assert_eq!(AppAudioError::Gone.code(), "gone");
        assert_eq!(AppAudioError::Invalid("bad").code(), "invalid");
    }
}
