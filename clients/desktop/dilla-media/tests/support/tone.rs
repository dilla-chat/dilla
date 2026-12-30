//! Real applications that play a tone, for the application-audio tests (dilla-media `tests/app_audio.rs`, dilla-desktop
//! `tests/share.rs`): a sine WAV, a PipeWire null sink they play into (so nothing is heard in the room) and a `pw-play`
//! process outside the test's process tree.
//!
//! Where no PipeWire session runs, a test says so and does not measure; with `DILLA_REQUIRE_PIPEWIRE=1` (the Linux CI
//! jobs, which start one) it fails instead ([`pipewire_missing`]), so it never passes without testing anything.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A 16-bit stereo WAV of a `hz` sine, `secs` long, at 48 kHz.
pub fn sine_wav(path: &Path, hz: f64, secs: u32) {
    tone_wav(path, hz, 12_000.0, secs);
}

/// A 16-bit stereo WAV of digital silence, `secs` long, at 48 kHz.
pub fn silent_wav(path: &Path, secs: u32) {
    tone_wav(path, 440.0, 0.0, secs);
}

fn tone_wav(path: &Path, hz: f64, amplitude: f64, secs: u32) {
    let rate = 48_000u32;
    let frames = rate * secs;
    let mut data = Vec::with_capacity(frames as usize * 4);
    for n in 0..frames {
        let v =
            ((n as f64 / f64::from(rate) * hz * std::f64::consts::TAU).sin() * amplitude) as i16;
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(path, wav).unwrap();
}

/// A null sink the players play into, unloaded when dropped.
pub struct NullSink {
    module: String,
    pub name: String,
}

impl NullSink {
    pub fn load() -> Option<NullSink> {
        let name = format!("dilla_test_null_{}", std::process::id());
        let out = Command::new("pactl")
            .args([
                "load-module",
                "module-null-sink",
                &format!("sink_name={name}"),
            ])
            .output()
            .ok()?;
        out.status.success().then(|| NullSink {
            module: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
            name,
        })
    }
}

impl Drop for NullSink {
    fn drop(&mut self) {
        let _ = Command::new("pactl")
            .args(["unload-module", &self.module])
            .status();
    }
}

/// A `pw-play` process outside this process's tree (a shell starts it in the background and exits, so it is
/// reparented): this test process stands in for Dilla, whose whole tree the list leaves out. Dropping it kills it, and
/// in a test that failed says first whether it still played, with what it wrote.
pub struct Player {
    pid: u32,
    log: PathBuf,
}

impl Player {
    pub fn start(sink: &str, file: &Path) -> Player {
        let log = file.with_extension("log");
        let out = Command::new("sh")
            .arg("-c")
            .arg("pw-play --target \"$1\" \"$2\" >\"$3\" 2>&1 & echo $!")
            .args(["sh", sink])
            .args([file, &log])
            .stderr(Stdio::null())
            .output()
            .expect("sh");
        let pid = String::from_utf8_lossy(&out.stdout).trim().parse();
        Player {
            pid: pid.expect("a pid"),
            log,
        }
    }

    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Whether it still runs, and what it wrote.
    fn state(&self) -> (bool, String) {
        let runs = Path::new(&format!("/proc/{}", self.pid)).exists();
        let wrote = std::fs::read(&self.log).unwrap_or_default();
        (runs, String::from_utf8_lossy(&wrote).trim().to_owned())
    }

    /// Fails when it has ended by itself: a capture of it could only fail.
    pub fn must_play(&self) {
        let (runs, wrote) = self.state();
        assert!(runs, "the player died before the capture: {wrote:?}");
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let (runs, wrote) = self.state();
            eprintln!("the player still ran: {runs}; it wrote {wrote:?}");
        }
        let _ = Command::new("kill").arg(self.pid.to_string()).status();
    }
}

/// `name` in the calling test's own scratch directory, which the test removes when it is done. The directory is the
/// test's alone (libtest runs each test on a thread named after it): one shared by the process's tests was removed by
/// the first test to finish while another was writing its WAV into it (`NotFound`, PR #264's media job).
pub fn scratch(name: &str) -> PathBuf {
    let test: String = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let dir = std::env::temp_dir().join(format!("dilla-app-audio-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// No PipeWire session (or no `pactl` null sink) here: says so and lets the test return without measuring; under
/// `DILLA_REQUIRE_PIPEWIRE=1` fails instead.
pub fn pipewire_missing(why: &str) {
    if std::env::var("DILLA_REQUIRE_PIPEWIRE").is_ok_and(|v| v == "1") {
        panic!("{why}, and DILLA_REQUIRE_PIPEWIRE=1 requires one");
    }
    eprintln!("{why}: application audio is not measured");
}
