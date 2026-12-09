//! The real sound server, opt-in: run by hand on a Linux desktop with PipeWire or PulseAudio
//! (`cargo test -p dilla-media --test sound_server -- --ignored`). CI has no sound server, so every test
//! here is ignored, and scripts/check-ci-workflow.mjs lists this file as run by hand. The fake-host
//! tests that need no sound card are in audio.rs.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use dilla_media::devices::InputSink;

/// Opt-in, on a Linux desktop with a sound server: the list is the server's, with no monitor source. Prints counts only.
#[test]
#[ignore = "needs a running PipeWire or PulseAudio server: run it by hand on a desktop"]
fn real_server_lists_no_monitors() {
    let inputs = dilla_media::devices::inputs().expect("the sound server lists inputs");
    let outputs = dilla_media::devices::outputs().expect("the sound server lists outputs");
    assert!(
        !inputs.is_empty() && !outputs.is_empty(),
        "no devices: is a sound server running?"
    );
    for d in inputs.iter().chain(&outputs) {
        assert!(
            d.id.starts_with("pulseaudio:"),
            "a device from another host"
        );
    }
    assert!(
        inputs.iter().all(|d| !d.id.ends_with(".monitor")),
        "a monitor source is listed"
    );
    println!("inputs: {}, outputs: {}", inputs.len(), outputs.len());
}

/// Counts the non-empty callbacks of a real stream from its real-time callback without blocking it.
fn counting_sink() -> (InputSink, std::sync::mpsc::Receiver<usize>) {
    let (tx, rx) = std::sync::mpsc::sync_channel(4096);
    (
        Box::new(move |samples: &[i16]| {
            if !samples.is_empty() {
                let _ = tx.try_send(samples.len());
            }
        }),
        rx,
    )
}

/// Waits for `n` callbacks; the deadline only bounds a failure.
fn callbacks(rx: &std::sync::mpsc::Receiver<usize>, n: usize) -> usize {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = 0;
    while got < n {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(_) => got += 1,
            Err(_) => break,
        }
    }
    got
}

/// Opt-in, on a Linux desktop with a sound server: "System default" captures with a voice-grade buffer (the 10 ms one
/// asked for, so the APM's delay estimate stays in budget). Prints the latency only.
#[test]
#[ignore = "needs a running PipeWire or PulseAudio server: run it by hand on a desktop"]
fn real_server_capture_latency_is_voice_grade() {
    let host = dilla_media::devices::system();
    let (sink, rx) = counting_sink();
    let stream = host
        .open_input(None, sink, Box::new(|| {}))
        .expect("the default input opens");
    // 150 callbacks of 10 ms each is 1.5 s; the server's default buffer delivers far fewer, larger ones.
    let started = Instant::now();
    let got = callbacks(&rx, 150);
    let took = started.elapsed();
    assert!(got >= 150, "{got} callbacks in {took:?}");
    // A modest server default (20-60 ms fragments) would also reach 150 within the failure bound: 10 ms ones take 1.5 s.
    assert!(
        took < Duration::from_secs(2),
        "150 callbacks took {took:?}: not 10 ms buffers"
    );
    let latency = stream.latency_ms();
    println!(
        "capture latency: {latency} ms, 150 callbacks in {} ms",
        took.as_millis()
    );
    assert!(latency <= 60, "capture latency {latency} ms");
}

/// Opt-in, on a Linux desktop with a sound server: the first listed input opens by its id and delivers samples.
#[test]
#[ignore = "needs a running PipeWire or PulseAudio server: run it by hand on a desktop"]
fn real_server_opens_the_listed_node() {
    let host = dilla_media::devices::system();
    let first = host
        .list()
        .inputs
        .into_iter()
        .next()
        .expect("the sound server lists an input");
    let (sink, rx) = counting_sink();
    let _stream = host
        .open_input(Some(&first.device_id()), sink, Box::new(|| {}))
        .expect("the listed input opens");
    assert!(callbacks(&rx, 10) >= 10, "no samples from the listed input");
}
