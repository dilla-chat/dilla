//! Parity plan Package 3: application audio (beta.5 `application-audio.spec.ts`).
//!
//! - Through a real SFU and a real PipeWire: two applications play (two `pw-play` processes into a throwaway null sink,
//!   so nothing is heard in the room); the sharer publishes the first one's sound, and the listener hears exactly that
//!   application, sealed and opened as the sharer's verified device.
//! - Synthetic frames: an application-audio sender that is not bound to the screen-audio slot sends nothing, and a bound
//!   one is opened only as screen audio.
//!
//! The live test needs dilla-testhost, the WASI core and a PipeWire session with `pw-play` and `pactl`
//! (`cargo test -p dilla-media --test app_audio -- --ignored`); without PipeWire it says so and passes, unless
//! `DILLA_REQUIRE_PIPEWIRE=1` is set (the Linux CI job starts a PipeWire session and sets it): then it fails.
//!
//! - Linux only (pipewire-pulse): `pulse_playback_of_dillas_own_tree_is_never_listed_or_captured` and
//!   `dillas_in_process_cpal_pulse_stream_is_never_listed_or_captured`, ignored, need `paplay` and pipewire-pulse;
//!   without them they say so and pass (unless `DILLA_REQUIRE_PIPEWIRE=1`).
//! - Windows only (WASAPI process loopback): `captures_a_tone_from_a_child_process`, ignored, for a manual run on a
//!   Windows machine with an audio endpoint.
//! - macOS only (CoreAudio process taps, 14.2+): `captures_a_tone_from_afplay` and
//!   `ended_fires_once_when_the_app_exits` capture a real `afplay`; they run only with `DILLA_MAC_CAPTURE=1`
//!   (`DILLA_MAC_CAPTURE=1 cargo test -p dilla-media --test app_audio`), since the first process tap asks for the
//!   "system audio recording" permission (TCC AudioCapture), granted once by hand; without it they say so and pass.

#[allow(dead_code, unused_imports, clippy::all)]
#[path = "../../../../core/dilla-core/tests/client_support/mod.rs"]
mod client_support;

mod support {
    pub mod live;
    pub mod tone;
}

#[cfg(target_os = "macos")]
use std::path::Path;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::process::Command;
#[cfg(target_os = "macos")]
use std::process::Stdio;
use std::time::{Duration, Instant};

use client_support::{CALL, call_raw_bob};
use dilla_core::sframe::{Codec, KeyRing, NK, Slot};
use dilla_media::transform::{CallMedia, Router};
use serde_json::Value;
use support::live::*;
use support::tone::*;
use webrtc_sys::dilla_transform_testing as testing;

/// application-audio.spec.ts "selected application reaches an encrypted listener while other applications and Dilla call
/// audio stay excluded": alice (listen only, no microphone) shares the sound of the 440 Hz player while a 1000 Hz player
/// runs too. Bob hears alice's device at 440 Hz, never 1000 Hz; every frame was opened under alice's key, none refused.
/// The list alice chose from never named her own process.
#[test]
#[ignore = "needs dilla-testhost (Go), the WASI core and a PipeWire session (pw-play, pactl)"]
fn only_the_chosen_app_reaches_the_listener_encrypted() {
    if dilla_media::app_audio::sources().is_err() {
        pipewire_missing("no PipeWire session here");
        return;
    }
    let Some(sink) = NullSink::load() else {
        pipewire_missing("no pactl / null sink here");
        return;
    };
    // The call stands before the players start: their sound lasts 60 s, and neither a rebuild of the call-peer example
    // nor a slow join spends it.
    let host = start_host();
    let (_call, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    let mut a = Peer::listening(&url, &a_token);
    let mut b = Peer::listening(&url, &b_token);
    let e = alice_epoch(&alice);
    a.epoch(&e);
    b.epoch(&bob_epoch(&bob));
    a.next("connected", Duration::from_secs(30));
    b.next("connected", Duration::from_secs(30));
    let (low, high) = (scratch("440.wav"), scratch("1000.wav"));
    sine_wav(&low, 440.0, 60);
    sine_wav(&high, 1000.0, 60);
    let chosen = Player::start(&sink.name, &low);
    let other = Player::start(&sink.name, &high);
    // Both players appear in the list.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = dilla_media::app_audio::sources().unwrap();
        let pids: Vec<u32> = list.iter().map(|s| s.pid).collect();
        if pids.contains(&chosen.id()) && pids.contains(&other.id()) {
            assert!(!pids.contains(&std::process::id()), "never Dilla itself");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the players never appeared: {list:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    chosen.must_play();
    a.send(&format!("appaudio {}", chosen.id()));
    let shared = a.next("appaudio", Duration::from_secs(15));
    assert_eq!(shared["error"], Value::Null, "{shared}");

    hears(&mut b, &a_dev, 440.0, Duration::from_secs(20));
    let a_kid = format!("{:x}", (e.own_leaf << 8) | (e.epoch & 0xff));
    // Two more seconds (50 Opus frames a second): still only the chosen application, every frame opened.
    std::thread::sleep(Duration::from_secs(2));
    let s = b.stats();
    assert!(opened(&s, &a_kid) > 50, "{s}");
    assert_eq!(failed(&s), 0, "{s}");
    let peak = s["peaks"][a_dev.as_str()].as_f64().unwrap_or(0.0);
    assert!(
        (peak - 440.0).abs() <= 20.0,
        "only the chosen application: {s}"
    );
    let sa = a.stats();
    assert!(
        sa["media"]["encrypted"][&a_kid].as_u64().unwrap_or(0) > 50,
        "{sa}"
    );
    // Stopping it stops the sound.
    a.send("unappaudio");
    a.next("unappaudio", Duration::from_secs(5));
    drop(other);
    drop(chosen);
    let _ = std::fs::remove_dir_all(low.parent().unwrap());
}

/// Task 7 fix round 1: the microphone sends its silence with DTX, an application's sound never does (a pause in a film
/// or a game is part of it, and a stream that drops in and out reads as broken). An application that plays digital
/// silence is still sent at Opus's 50 frames a second, every one sealed: DTX would leave about 5 (tests/call.rs
/// `a_closed_gate_sends_no_audio_and_speech_resumes`). This catches an SFU or a livekit bump that reads the publish's
/// DTX choice another way (livekit 0.11 sends it as the deprecated `AddTrackRequest.disable_dtx`).
#[test]
#[ignore = "needs dilla-testhost (Go), the WASI core and a PipeWire session (pw-play, pactl)"]
fn an_app_s_silence_is_sent_whole_without_dtx() {
    if dilla_media::app_audio::sources().is_err() {
        pipewire_missing("no PipeWire session here");
        return;
    }
    let Some(sink) = NullSink::load() else {
        pipewire_missing("no pactl / null sink here");
        return;
    };
    // Before the player's 60 s start, as above.
    let host = start_host();
    let (_call, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    // Alice publishes no microphone: every frame she seals is the application's.
    let mut a = Peer::listening(&url, &a_token);
    let mut b = Peer::listening(&url, &b_token);
    let e = alice_epoch(&alice);
    a.epoch(&e);
    b.epoch(&bob_epoch(&bob));
    a.next("connected", Duration::from_secs(30));
    b.next("connected", Duration::from_secs(30));
    let quiet = scratch("silence.wav");
    silent_wav(&quiet, 60);
    let player = Player::start(&sink.name, &quiet);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dilla_media::app_audio::sources()
        .unwrap()
        .iter()
        .any(|s| s.pid == player.id())
    {
        assert!(Instant::now() < deadline, "the player never appeared");
        std::thread::sleep(Duration::from_millis(200));
    }
    player.must_play();
    a.send(&format!("appaudio {}", player.id()));
    let shared = a.next("appaudio", Duration::from_secs(15));
    assert_eq!(shared["error"], Value::Null, "{shared}");
    let a_kid = format!("{:x}", (e.own_leaf << 8) | (e.epoch & 0xff));
    let sealed = |a: &mut Peer| {
        a.stats()["media"]["encrypted"][&a_kid]
            .as_u64()
            .unwrap_or(0)
    };
    // The sound flows; then 2 s of it, read from Alice's own count.
    let deadline = Instant::now() + Duration::from_secs(15);
    while sealed(&mut a) == 0 {
        assert!(
            Instant::now() < deadline,
            "the application's sound never flowed"
        );
    }
    let (from, at) = (sealed(&mut a), Instant::now());
    let mut sent = from;
    while at.elapsed() < Duration::from_secs(2) {
        sent = sealed(&mut a);
    }
    let rate = (sent - from) as f64 / at.elapsed().as_secs_f64();
    eprintln!("an application's silence: {rate:.1} sealed frames a second");
    assert!(
        rate >= 40.0,
        "{rate:.1} frames a second: the application's silence went out with DTX"
    );
    let s = b.stats();
    assert_eq!(failed(&s), 0, "{s}");
    a.send("unappaudio");
    a.next("unappaudio", Duration::from_secs(5));
    drop(player);
    let _ = std::fs::remove_dir_all(quiet.parent().unwrap());
}

/// application-audio.spec.ts "native application audio without an authenticated source slot cannot fall back to
/// plaintext": an application-audio sender whose track this call never announced for the screen-audio slot drops every
/// frame; one that was is sealed under the screen-audio slot, and a listener opens it only as screen audio, never as a
/// microphone.
#[test]
fn no_source_slot_sends_nothing() {
    const BASE: [u8; NK] = [0x52; NK];
    const ROSTER: [(u16, [u8; 16]); 2] = [(0, [0xaa; 16]), (1, [0xbb; 16])];
    let opus: &[u8] = &[0xfc, 0xff, 0xfe, 0x10, 0x20, 0x30, 0x40];
    let router = Router::get().expect("hook");
    let media = CallMedia::new();
    router.begin(media.clone()).expect("no other call");
    media.install_epoch(6, &BASE, &ROSTER, 0).expect("keys");
    media.expect_local("app-audio", Slot::ScreenAudio);
    let unbound = testing::attach(true, false, "app-audio-unannounced");
    let bound = testing::attach(true, false, "app-audio");
    for _ in 0..20 {
        testing::frame(unbound, "audio/opus", opus, false);
    }
    testing::frame(bound, "audio/opus", opus, false);
    assert_eq!(testing::emitted_count(unbound), 0, "no plaintext fallback");
    assert_eq!(media.stats().failed.get("unbound"), Some(&20));
    let sealed = testing::take_emitted(bound);
    assert_eq!(sealed.len(), 1);
    let mut listener = KeyRing::new();
    listener.install_epoch(6, &BASE, &ROSTER, Some(1), 0);
    assert!(
        listener
            .decrypt(
                Codec::Opus,
                &sealed[0],
                Some(&[0xaa; 16]),
                Slot::Microphone,
                0
            )
            .is_err(),
        "the slot is authenticated: not a microphone"
    );
    let opened = listener
        .decrypt(
            Codec::Opus,
            &sealed[0],
            Some(&[0xaa; 16]),
            Slot::ScreenAudio,
            0,
        )
        .expect("opened as screen audio");
    assert_eq!(opened.frame, opus);
    testing::release(unbound);
    testing::release(bound);
    router.end(&media);
}

/// The pulse tests' setup: a PipeWire session with pipewire-pulse, `paplay`, and a null sink to play into (so nothing is
/// heard in the room). `None` (after saying why) where any is missing.
#[cfg(target_os = "linux")]
fn pulse_session() -> Option<NullSink> {
    use std::process::Command;
    if dilla_media::app_audio::sources().is_err() {
        pipewire_missing("no PipeWire session here");
        return None;
    }
    let pulse = Command::new("pactl")
        .arg("info")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("on PipeWire"));
    if !pulse || Command::new("paplay").arg("--version").output().is_err() {
        pipewire_missing("no pipewire-pulse (or no paplay) here");
        return None;
    }
    let sink = NullSink::load();
    if sink.is_none() {
        pipewire_missing("no pactl / null sink here");
    }
    sink
}

/// The pipewire-pulse daemon's pids: the `pipewire.sec.pid` every pulse client's registry global names.
#[cfg(target_os = "linux")]
fn pulse_daemon_pids() -> Vec<u32> {
    std::process::Command::new("pgrep")
        .args(["-x", "pipewire-pulse"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// A `paplay` outside this process's tree (a shell starts it in the background and exits, so it is reparented), killed
/// when dropped.
#[cfg(target_os = "linux")]
struct OutsidePaplay(u32);

#[cfg(target_os = "linux")]
impl OutsidePaplay {
    fn start(sink: &str, file: &std::path::Path) -> OutsidePaplay {
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg("paplay --device=\"$1\" \"$2\" >/dev/null 2>&1 & echo $!")
            .args(["sh", sink])
            .arg(file)
            .stderr(std::process::Stdio::null())
            .output()
            .expect("sh");
        OutsidePaplay(
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse()
                .expect("a pid"),
        )
    }
}

#[cfg(target_os = "linux")]
impl Drop for OutsidePaplay {
    fn drop(&mut self) {
        let _ = std::process::Command::new("kill")
            .arg(self.0.to_string())
            .status();
    }
}

/// Waits for `other` to be listed under its own pid; every list on the way names neither a pid of `forbidden` (Dilla's
/// tree) nor the pipewire-pulse daemon.
#[cfg(target_os = "linux")]
fn listed_by_own_pid(other: u32, forbidden: &[u32]) -> dilla_media::app_audio::AppSource {
    let daemon = pulse_daemon_pids();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = dilla_media::app_audio::sources().unwrap();
        assert!(
            list.iter().all(|s| !forbidden.contains(&s.pid)),
            "never Dilla's own tree: {list:?}"
        );
        assert!(
            list.iter().all(|s| !daemon.contains(&s.pid)),
            "never the pipewire-pulse daemon (every pulse client's socket pid): {list:?}"
        );
        if let Some(s) = list.iter().find(|s| s.pid == other) {
            return s.clone();
        }
        assert!(
            Instant::now() < deadline,
            "the outside pulse player never appeared by its own pid: {list:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Captures `source` for three seconds and asserts it hears its 440 Hz and not our own 1000 Hz (the power at 1000 Hz
/// under a thousandth of the power at 440 Hz) in the last two.
#[cfg(target_os = "linux")]
fn hears_only_440(source: &dilla_media::app_audio::AppSource) {
    use std::sync::{Arc, Mutex};
    let mono = Arc::new(Mutex::new(Vec::<f32>::new()));
    let sink_frames = mono.clone();
    let capture = dilla_media::app_audio::start(
        source,
        Box::new(move |frame: Vec<f32>| {
            sink_frames
                .lock()
                .unwrap()
                .extend(frame.as_chunks::<2>().0.iter().map(|[l, r]| (l + r) / 2.0));
        }),
        Box::new(|| {}),
    )
    .expect("capture");
    let deadline = Instant::now() + Duration::from_secs(15);
    while mono.lock().unwrap().len() < 144_000 {
        assert!(
            Instant::now() < deadline,
            "three seconds of sound never came"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(capture);
    let samples = mono.lock().unwrap();
    let window = &samples[48_000..144_000];
    let peak = peak_hz(window);
    let (at_440, at_1000) = (power_at(window, 440.0), power_at(window, 1000.0));
    eprintln!("captured the outside pulse player: peak {peak} Hz");
    assert!((peak - 440.0).abs() <= 20.0, "peak at {peak} Hz");
    assert!(
        at_1000 < at_440 / 1000.0,
        "our own 1000 Hz playback leaked into the capture ({at_1000} vs {at_440})"
    );
}

/// The reported bug (desktop alpha.36): pipewire-pulse clients carry no `application.process.id` in their registry
/// globals and all share the pipewire-pulse daemon's `pipewire.sec.pid`, so a shared game and Dilla's own call playback
/// became one app. Two `paplay` pulse clients play into a null sink: one is this test process's child (Dilla's tree),
/// playing 1000 Hz; the other runs outside the tree, playing 440 Hz. The list names the outside player by its own pid
/// and nothing of this tree, never the daemon; capturing it hears 440 Hz and never the 1000 Hz of our own.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a PipeWire session with pipewire-pulse (paplay, pactl)"]
fn pulse_playback_of_dillas_own_tree_is_never_listed_or_captured() {
    use std::process::{Command, Stdio};

    let Some(sink) = pulse_session() else { return };
    let (low, high) = (scratch("pulse-440.wav"), scratch("pulse-1000.wav"));
    sine_wav(&low, 440.0, 60);
    sine_wav(&high, 1000.0, 60);
    // Our own: a direct child, so in this process's tree.
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let own = Child(
        Command::new("paplay")
            .arg(format!("--device={}", sink.name))
            .arg(&high)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("paplay"),
    );
    let other = OutsidePaplay::start(&sink.name, &low);
    let source = listed_by_own_pid(other.0, &[std::process::id(), own.0.id()]);
    hears_only_440(&source);
    drop(own);
    drop(other);
    let _ = std::fs::remove_dir_all(low.parent().unwrap());
}

/// The reported case itself (fix round 1, I1): Dilla's own call playback is a cpal stream on the pulseaudio host (the
/// desktop's `cpal::default_host()` on Linux, devices.rs) inside Dilla's process, the root of its tree, named
/// `cpal-pulseaudio-<pid>`. This test process opens exactly that, playing 1000 Hz into a null sink, while a `paplay`
/// outside its tree plays 440 Hz (a direct child would be Dilla's tree and left out, so it is reparented). The list
/// names the player by its own pid, never this process and never the pipewire-pulse daemon; capturing the player
/// hears only its 440 Hz: the in-process stream is never linked.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a PipeWire session with pipewire-pulse (paplay, pactl)"]
fn dillas_in_process_cpal_pulse_stream_is_never_listed_or_captured() {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let Some(sink) = pulse_session() else { return };
    let host = match cpal::host_from_id(cpal::HostId::PulseAudio) {
        Ok(host) => host,
        Err(e) => {
            pipewire_missing(&format!("no cpal pulseaudio host here ({e})"));
            return;
        }
    };
    let wanted = format!("pulseaudio:{}", sink.name);
    let device = host
        .output_devices()
        .expect("pulse output devices")
        .find(|d| d.id().is_ok_and(|id| id.to_string() == wanted))
        .expect("the null sink as a cpal pulse device");
    let mut phase = 0.0f64;
    let stream = device
        .build_output_stream::<f32, _, _>(
            cpal::StreamConfig {
                channels: 2,
                sample_rate: 48_000,
                buffer_size: cpal::BufferSize::Default,
            },
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(2) {
                    let v = (phase * std::f64::consts::TAU).sin() as f32 * 0.4;
                    phase = (phase + 1000.0 / 48_000.0).fract();
                    frame.fill(v);
                }
            },
            |e| eprintln!("the in-process pulse stream: {e}"),
            Some(Duration::from_secs(5)),
        )
        .expect("an in-process cpal pulse stream");
    stream.play().expect("play");

    let low = scratch("cpal-440.wav");
    sine_wav(&low, 440.0, 60);
    let other = OutsidePaplay::start(&sink.name, &low);
    let source = listed_by_own_pid(other.0, &[std::process::id()]);
    hears_only_440(&source);
    drop(stream);
    drop(other);
    let _ = std::fs::remove_dir_all(low.parent().unwrap());
}

/// The power of `mono` (48 kHz) at `hz` (Goertzel).
fn power_at(mono: &[f32], hz: f64) -> f64 {
    let k = 2.0 * (std::f64::consts::TAU * hz / 48_000.0).cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in mono {
        let s0 = f64::from(x) + k * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - k * s1 * s2
}

/// The strongest frequency of `mono` (48 kHz) between 100 and 2000 Hz, in 5 Hz steps (Goertzel).
fn peak_hz(mono: &[f32]) -> f64 {
    let power = |hz: f64| power_at(mono, hz);
    (20..=400)
        .map(|step| f64::from(step) * 5.0)
        .map(|hz| (hz, power(hz)))
        .fold(
            (0.0, f64::MIN),
            |best, (hz, p)| if p > best.1 { (hz, p) } else { best },
        )
        .0
}

/// GPUI gaps Task 4 (WASAPI process loopback): a PowerShell outside this process's tree (another one starts it and
/// exits, as `sh … &` does on Linux) plays a 440 Hz tone; it is listed, this test process (Dilla's stand-in) is not, and
/// capturing it yields 48 kHz stereo frames whose peak is within 20 Hz of 440. Unverified until run on a Windows machine
/// (build 19041+) with an audio endpoint:
/// `cargo test -p dilla-media --test app_audio captures_a_tone_from_a_child_process -- --ignored`.
#[cfg(target_os = "windows")]
#[test]
#[ignore = "needs Windows (build 19041+) with an audio endpoint; PowerShell plays the tone"]
fn captures_a_tone_from_a_child_process() {
    use std::sync::{Arc, Mutex};

    struct Kill(u32);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = Command::new("taskkill")
                .args(["/PID", &self.0.to_string(), "/F"])
                .status();
        }
    }

    let wav = scratch("440.wav");
    sine_wav(&wav, 440.0, 30);
    let path = wav.display().to_string();
    assert!(
        !path.contains('\''),
        "the temp path is quoted for PowerShell: {path}"
    );
    let script = format!(
        "(Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile','-Command',\
         '(New-Object Media.SoundPlayer ''{path}'').PlaySync()').Id"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .expect("powershell");
    let pid: u32 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("the player's pid");
    let _player = Kill(pid);

    let deadline = Instant::now() + Duration::from_secs(10);
    let source = loop {
        let list = dilla_media::app_audio::sources().expect("process loopback on this build");
        assert!(
            list.iter().all(|s| s.pid != std::process::id()),
            "never Dilla itself"
        );
        if let Some(s) = list.into_iter().find(|s| s.pid == pid) {
            break s;
        }
        assert!(Instant::now() < deadline, "the player never appeared");
        std::thread::sleep(Duration::from_millis(200));
    };

    // Collected on the capture thread, asserted here (a panic there would only end that thread).
    let mono = Arc::new(Mutex::new(Vec::<f32>::new()));
    let lengths = Arc::new(Mutex::new(Vec::<usize>::new()));
    let (sink, sizes) = (mono.clone(), lengths.clone());
    let capture = dilla_media::app_audio::start(
        &source,
        Box::new(move |frame: Vec<f32>| {
            sizes.lock().unwrap().push(frame.len());
            sink.lock()
                .unwrap()
                .extend(frame.as_chunks::<2>().0.iter().map(|[l, r]| (l + r) / 2.0));
        }),
        Box::new(|| {}),
    )
    .expect("capture");
    let deadline = Instant::now() + Duration::from_secs(10);
    while mono.lock().unwrap().len() < 96_000 {
        assert!(Instant::now() < deadline, "two seconds of sound never came");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(capture);
    assert!(
        lengths
            .lock()
            .unwrap()
            .iter()
            .all(|&n| n == dilla_media::app_audio::FRAME_SAMPLES),
        "every frame is 960 samples"
    );
    let samples = mono.lock().unwrap();
    // The second second: playback has surely started.
    let peak = peak_hz(&samples[48_000..96_000]);
    assert!((peak - 440.0).abs() <= 20.0, "peak at {peak} Hz");
    drop(samples);
    let _ = std::fs::remove_dir_all(wav.parent().unwrap());
}

/// Runs `f` on a thread of its own and waits at most `secs` for its answer.
#[cfg(target_os = "windows")]
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(secs))
        .expect("answered in time")
}

/// GPUI gaps Task 4, in CI (no audio device needed): listing the sessions answers, a list or a clean error, never a
/// crash or a hang, and never names this process.
#[cfg(target_os = "windows")]
#[test]
fn sources_lists_without_crashing() {
    match within(10, dilla_media::app_audio::sources) {
        Ok(list) => assert!(
            list.iter().all(|s| s.pid != std::process::id()),
            "never Dilla itself: {list:?}"
        ),
        Err(e) => eprintln!("no application audio here: {e}"),
    }
}

/// GPUI gaps Task 4, in CI: starting a capture of a live (silent) process runs the whole process-loopback activation
/// (the PROPVARIANT's VT_BLOB parameters, the completion handler, the client's initialisation) and answers within 10 s,
/// a capture or a clean error; dropping the capture is clean too. The sleeper is started by a PowerShell that exits, so
/// it is outside this process's tree (a child would be refused as Dilla's own, `Gone`, before any activation).
#[cfg(target_os = "windows")]
#[test]
fn start_on_a_live_process_returns_cleanly() {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile','-Command','Start-Sleep 30').Id",
        ])
        .output()
        .expect("powershell");
    let pid: u32 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("the sleeper's pid");
    struct Kill(u32);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = Command::new("taskkill")
                .args(["/PID", &self.0.to_string(), "/F"])
                .status();
        }
    }
    let _kill = Kill(pid);
    let source = dilla_media::app_audio::AppSource {
        serial: 1,
        pid,
        label: "sleeper".to_owned(),
    };
    let answer = within(10, move || {
        dilla_media::app_audio::start(&source, Box::new(|_| {}), Box::new(|| {})).map(|capture| {
            std::thread::sleep(Duration::from_millis(300));
            drop(capture);
        })
    });
    if let Err(e) = answer {
        eprintln!("no capture here (a clean error): {e}");
    }
}

/// Whether the macOS hardware tests run here (`DILLA_MAC_CAPTURE=1`): the first process tap needs the "system audio
/// recording" permission, which is granted by hand once.
#[cfg(target_os = "macos")]
fn mac_capture() -> bool {
    let on = std::env::var("DILLA_MAC_CAPTURE").as_deref() == Ok("1");
    if !on {
        eprintln!("DILLA_MAC_CAPTURE is not 1: macOS application audio is not measured");
    }
    on
}

/// An `afplay` outside this process's tree (a shell starts it in the background and exits, so launchd adopts and
/// reaps it): this test process stands in for Dilla, whose whole tree is never captured. Quiet (`-v 0.1`): it still
/// plays on the Mac's output.
#[cfg(target_os = "macos")]
struct Afplay(u32);

#[cfg(target_os = "macos")]
impl Afplay {
    fn start(file: &Path) -> Afplay {
        let out = Command::new("sh")
            .arg("-c")
            .arg("afplay -v 0.1 \"$1\" >/dev/null 2>&1 & echo $!")
            .arg("sh")
            .arg(file)
            .stderr(Stdio::null())
            .output()
            .expect("sh");
        Afplay(
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse()
                .expect("a pid"),
        )
    }

    /// The player as a source, once CoreAudio lists it as playing (and never this process).
    fn source(&self) -> dilla_media::app_audio::AppSource {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let list = dilla_media::app_audio::sources().expect("process taps on this macOS");
            assert!(
                list.iter().all(|s| s.pid != std::process::id()),
                "never Dilla itself: {list:?}"
            );
            if let Some(s) = list.into_iter().find(|s| s.pid == self.0) {
                return s;
            }
            assert!(Instant::now() < deadline, "afplay never appeared");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Afplay {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .arg(self.0.to_string())
            .stderr(Stdio::null())
            .status();
    }
}

/// GPUI gaps Task 5 (CoreAudio process taps): `afplay` plays a 440 Hz tone outside this process's tree; it is listed
/// by pid, this test process (Dilla's stand-in) is not, and capturing it yields 960-sample frames (48 kHz stereo) whose
/// peak is within 20 Hz of 440. Dropping the capture never calls `ended`.
#[cfg(target_os = "macos")]
#[test]
fn captures_a_tone_from_afplay() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    if !mac_capture() {
        return;
    }
    let wav = scratch("mac-440.wav");
    sine_wav(&wav, 440.0, 30);
    let player = Afplay::start(&wav);
    let source = player.source();

    // Collected on the capture thread, asserted here (a panic there would only end that thread).
    let mono = Arc::new(Mutex::new(Vec::<f32>::new()));
    let lengths = Arc::new(Mutex::new(Vec::<usize>::new()));
    let ended = Arc::new(AtomicUsize::new(0));
    let (sink, sizes, ends) = (mono.clone(), lengths.clone(), ended.clone());
    // The capture thread drops `frames` last, after CoreAudio's teardown: this guard, owned by the closure, records
    // when the thread is done.
    struct Finished(Arc<Mutex<Option<Instant>>>);
    impl Drop for Finished {
        fn drop(&mut self) {
            *self.0.lock().unwrap() = Some(Instant::now());
        }
    }
    let finished = Arc::new(Mutex::new(None::<Instant>));
    let guard = Finished(finished.clone());
    let capture = dilla_media::app_audio::start(
        &source,
        Box::new(move |frame: Vec<f32>| {
            let _ = &guard;
            sizes.lock().unwrap().push(frame.len());
            sink.lock()
                .unwrap()
                .extend(frame.as_chunks::<2>().0.iter().map(|[l, r]| (l + r) / 2.0));
        }),
        Box::new(move || {
            ends.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .expect("capture");
    assert_eq!(capture.label(), source.label);
    // Three seconds: the last two are measured.
    let deadline = Instant::now() + Duration::from_secs(15);
    while mono.lock().unwrap().len() < 144_000 {
        assert!(
            Instant::now() < deadline,
            "three seconds of sound never came ({} samples)",
            mono.lock().unwrap().len()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let dropped = Instant::now();
    drop(capture);
    let teardown = loop {
        if let Some(at) = *finished.lock().unwrap() {
            break at.duration_since(dropped);
        }
        assert!(
            dropped.elapsed() < Duration::from_secs(5),
            "the capture thread never ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    eprintln!(
        "capture thread ended {teardown:?} after the drop (loop exit and CoreAudio teardown)"
    );
    if teardown > Duration::from_millis(100) {
        eprintln!("WARNING: the capture thread took {teardown:?} (> 100 ms) to end after the drop");
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ended.load(Ordering::SeqCst), 0, "a drop never calls ended");
    assert!(
        lengths
            .lock()
            .unwrap()
            .iter()
            .all(|&n| n == dilla_media::app_audio::FRAME_SAMPLES),
        "every frame is 960 samples"
    );
    let samples = mono.lock().unwrap();
    let window = &samples[48_000..144_000];
    let rms = (window.iter().map(|x| x * x).sum::<f32>() / window.len() as f32).sqrt();
    assert!(
        rms > 1e-4,
        "the capture is silent (rms {rms}): is the system audio recording permission granted?"
    );
    let peak = peak_hz(window);
    eprintln!("captured afplay: peak {peak} Hz, rms {rms}");
    assert!(
        (peak - 440.0).abs() <= 20.0,
        "peak at {peak} Hz (rms {rms})"
    );
    drop(samples);
    drop(player);
    let _ = std::fs::remove_file(&wav);
}

/// GPUI gaps Task 5, Review Focus 3: an application that exits mid-share ends the capture once, and the capture's
/// drop afterwards neither calls `ended` again nor hangs.
#[cfg(target_os = "macos")]
#[test]
fn ended_fires_once_when_the_app_exits() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    if !mac_capture() {
        return;
    }
    let wav = scratch("mac-440-short.wav");
    sine_wav(&wav, 440.0, 3);
    let player = Afplay::start(&wav);
    let source = player.source();
    let ended = Arc::new(AtomicUsize::new(0));
    let ends = ended.clone();
    let capture = dilla_media::app_audio::start(
        &source,
        Box::new(|_| {}),
        Box::new(move || {
            ends.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .expect("capture");
    let deadline = Instant::now() + Duration::from_secs(15);
    while ended.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "ended never came after afplay exited"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    let dropped = Instant::now();
    drop(capture);
    assert!(
        dropped.elapsed() < Duration::from_secs(1),
        "the drop does not block"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ended.load(Ordering::SeqCst), 1, "ended exactly once");
    drop(player);
    let _ = std::fs::remove_file(&wav);
}
