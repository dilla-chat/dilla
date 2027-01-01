//! One desktop call participant (`dilla_media::Call`), driven over stdin/stdout by the live tests
//! (tests/live.rs, tests/capture.rs).
//!
//! ```text
//! call-peer --url WS --token JWT [--tone HZ | --script ring|dtx] [--noise off|standard|enhanced]
//! ```
//!
//! It publishes a PCM microphone playing a sine at `--tone`, or the sounds of a `--script` (none: listen only), and
//! plays nothing. A script prints {"event":"part","part":name,"t":unix ms} as each of its parts starts:
//! - `ring`, over and over: 1 s of silence, the voice in tests/data/speech.wav, 1 s of silence, a 150 ms burst at
//!   -15 dBFS (120 Hz), 1 s of silence, 2 s of white noise at -45 dBFS, 1 s of silence, the voice again turned down to a
//!   -48 dBFS loudest frame (under the call's `AUDIBLE_RMS`, partly over the ring's line), 1 s of silence;
//! - `dtx`, over and over: the voice, then 3 s of silence (exact zeros, what a closed gate sends).
//!
//! stdin, one command per line:
//!   epoch <epoch> <base key hex> <own leaf> <leaf>:<device hex>,...   the call group's keys
//!   mute 0|1
//!   mic <device id>                           switch the device microphone (prints {"event":"mic"})
//!   stats                                     prints {"event":"stats",...,"rtt_ms":ms|null} (the link's ping)
//!   listen                                    forgets the audio edges so far (prints {"event":"listening"})
//!   edges                                     prints {"event":"edges","heard":[{"t","audible"}],"edges":[...]}:
//!                                             the call's audio as a whole turning audible or quiet (any verified
//!                                             stream audible), and each stream's own changes
//!                                             ({"device","stream","t","audible"}), t in Unix ms
//!   share camera|screen|window [frames]      publishes the test pattern in that slot (a window is a screen-slot source,
//!                                             video only); with frames it ends after that many (the source closing)
//!   share display                             (macOS) publishes the main display, captured through ScreenCaptureKit
//!                                             without its picker, in the screen slot (needs Screen Recording)
//!   share counting <fps>                      publishes the counting screen ([`Counting`], 1920x1080) at 1080p and <fps>
//!   pulls                                     prints {"event":"pulls","us":[...]}: when the counting screen was pulled
//!   unshare camera|screen
//!   quality <720p|1080p|1440p|source> <fps>   the running screen share's new stream quality (the same source)
//!   ended                                     prints {"event":"shares_ended","kinds":[...]}: the shares whose source ended
//!   appaudio <pid>                            publishes the sound of the playing application with that process id
//!                                             (prints {"event":"appaudio","label":...,"error":...})
//!   unappaudio                                stops it (prints {"event":"unappaudio"})
//!   sent                                      prints {"event":"sent","video":[[mime,bytes],...]}: the outbound video
//!   received                                  prints {"event":"received","video":{"<device>:<Camera|Screen>":
//!                                             {"plis":n,"decoded":n}}}: the key frames asked for and the frames
//!                                             decoded, for each inbound video
//!   videos                                    prints each verified remote video stream
//!   quit
//! The phone engine builds this same file as its own example (clients/phone-engine/Cargo.toml) with the phones' media:
//! no `app-audio` there, so `appaudio` and `unappaudio` answer {"event":"error"}.
//!
//! stdout: one JSON object per line ({"event": ...}); {"event":"ended","code":...} once the room ends on its own.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use dilla_media::noise::{FRAME_SAMPLES, NoiseMode, RATE};
use dilla_media::{Call, CallOptions, EpochFeed, LiveKitToken, MediaEpoch, Mic, MuteSwitch};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

fn emit(v: serde_json::Value) {
    println!("{v}");
}

/// The voice of tests/data/speech.wav (48 kHz mono 16-bit, a plain 44-byte header) as 10 ms frames.
fn speech_frames() -> Vec<Vec<i16>> {
    let wav = include_bytes!("../tests/data/speech.wav");
    let samples: Vec<i16> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    samples
        .as_chunks::<FRAME_SAMPLES>()
        .0
        .iter()
        .map(|f| f.to_vec())
        .collect()
}

/// The loudest 10 ms frame of [`faint_speech`], in dBFS: under the call's `AUDIBLE_RMS` (about -46 dBFS).
const FAINT_PEAK_DBFS: f64 = -48.0;

/// The voice of [`speech_frames`] turned down until its loudest 10 ms frame is at [`FAINT_PEAK_DBFS`]: a quiet talker,
/// with about a third of its frames over the ring's line (-60 dBFS). A voice and not steady noise: the microphone's
/// Opus DTX takes steady noise this far under the script's loud parts for silence and, depending on how the 20 ms
/// packets fall on the script, sends none of it.
fn faint_speech() -> Vec<Vec<i16>> {
    let frames = speech_frames();
    let rms = |f: &[i16]| {
        (f.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / f.len() as f64).sqrt() / 32768.0
    };
    let loudest = frames.iter().map(|f| rms(f)).fold(0.0, f64::max);
    let gain = 10f64.powf(FAINT_PEAK_DBFS / 20.0) / loudest;
    frames
        .iter()
        .map(|f| {
            f.iter()
                .map(|&s| (f64::from(s) * gain).round() as i16)
                .collect()
        })
        .collect()
}

/// One part of a `--script`: its name and its 10 ms frames.
type Part = (&'static str, Vec<Vec<i16>>);

/// The parts of the script `name`, played over and over.
fn script(name: &str) -> Vec<Part> {
    let quiet = |frames: usize| ("quiet", vec![vec![0i16; FRAME_SAMPLES]; frames]);
    let tone = |frames: usize, hz: f64, dbfs: f64| -> Vec<Vec<i16>> {
        let amp = 10f64.powf(dbfs / 20.0) * 2f64.sqrt() * 32767.0;
        (0..frames)
            .map(|f| {
                (0..FRAME_SAMPLES)
                    .map(|i| {
                        let t = (f * FRAME_SAMPLES + i) as f64 / f64::from(RATE);
                        ((TAU * hz * t).sin() * amp) as i16
                    })
                    .collect()
            })
            .collect()
    };
    let noise = |frames: usize, dbfs: f64| -> Vec<Vec<i16>> {
        // Uniform white noise: its RMS is its peak over the square root of 3.
        let peak = 10f64.powf(dbfs / 20.0) * 3f64.sqrt() * 32767.0;
        let mut seed = 0x9e37_79b9u32;
        (0..frames)
            .map(|_| {
                (0..FRAME_SAMPLES)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        ((f64::from(seed) / f64::from(u32::MAX) * 2.0 - 1.0) * peak) as i16
                    })
                    .collect()
            })
            .collect()
    };
    match name {
        "ring" => vec![
            quiet(100),
            ("speech", speech_frames()),
            quiet(100),
            ("burst", tone(15, 120.0, -15.0)),
            quiet(100),
            ("noise", noise(200, -45.0)),
            quiet(100),
            ("faint", faint_speech()),
            quiet(100),
        ],
        "dtx" => vec![
            ("speech", speech_frames()),
            ("silence", vec![vec![0i16; FRAME_SAMPLES]; 300]),
        ],
        _ => panic!("--script ring|dtx"),
    }
}

/// Plays the script `name` into `tx`, one frame per 10 ms, saying each part as it starts.
async fn play_script(name: String, tx: mpsc::Sender<Vec<i16>>) {
    let parts = script(&name);
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut index = 0;
    loop {
        let (part, frames) = &parts[index];
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        emit(json!({"event": "part", "part": part, "t": wall}));
        for frame in frames {
            tick.tick().await;
            if tx.send(frame.clone()).await.is_err() {
                return;
            }
        }
        index = (index + 1) % parts.len();
    }
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn parse_epoch(parts: &[&str]) -> Option<MediaEpoch> {
    let [epoch, key, own, roster] = parts else {
        return None;
    };
    let roster = roster
        .split(',')
        .map(|e| {
            let (l, d) = e.split_once(':')?;
            Some((l.parse().ok()?, unhex::<16>(d)?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(MediaEpoch {
        epoch: epoch.parse().ok()?,
        base_key: Zeroizing::new(unhex::<16>(key)?),
        roster,
        own_leaf: own.parse().ok()?,
    })
}

/// The power of `hz` in `samples` (Goertzel), normalised by the sample count.
fn power_at(samples: &[f32], hz: f64) -> f64 {
    let w = TAU * hz / f64::from(RATE);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in samples {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2) / (samples.len().max(1) as f64).powi(2)
}

/// The frequency with the most power between 100 Hz and 4 kHz, in 10 Hz steps.
fn peak_hz(samples: &[i16]) -> f64 {
    let x: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32768.0).collect();
    let mut best = (0.0, f64::MIN);
    let mut hz = 100.0;
    while hz <= 4_000.0 {
        let p = power_at(&x, hz);
        if p > best.1 {
            best = (hz, p);
        }
        hz += 10.0;
    }
    best.0
}

/// The `share counting` screen (dilla-desktop tests/share.rs `a_60_fps_share_reaches_the_viewer_at_60_fps` reads it):
/// 1920x1080 BGRA, its frame's number in 16 blocks of 64 px along the top edge (white a 1, black a 0, lowest bit left),
/// and a white bar from y 128 down that moves 16 px a frame, so every frame differs. It makes its frame when pulled (no
/// arrival signal), so the share's pacing pulls it at the share's rate; each pull's time (Unix µs) is kept.
struct Counting {
    fps: u32,
    n: u64,
    base: Vec<u8>,
    pulls: Arc<std::sync::Mutex<Vec<u64>>>,
}

const COUNT_W: u32 = 1920;
const COUNT_H: u32 = 1080;
const COUNT_BLOCK: u32 = 64;

impl Counting {
    fn new(fps: u32, pulls: Arc<std::sync::Mutex<Vec<u64>>>) -> Self {
        Self {
            fps,
            n: 0,
            base: [64u8, 64, 64, 255].repeat((COUNT_W * COUNT_H) as usize),
            pulls,
        }
    }
}

/// Paints the `w` x `h` box at `x0`, `y0` of a [`COUNT_W`]-wide BGRA frame with `px`.
fn fill(data: &mut [u8], (x0, y0): (u32, u32), (w, h): (u32, u32), px: [u8; 4]) {
    let row = px.repeat(w as usize);
    for y in y0..y0 + h {
        let at = ((y * COUNT_W + x0) * 4) as usize;
        data[at..at + row.len()].copy_from_slice(&row);
    }
}

impl dilla_media::CaptureSource for Counting {
    fn kind(&self) -> dilla_media::ShareKind {
        dilla_media::ShareKind::Screen
    }
    fn size(&self) -> (u32, u32) {
        (COUNT_W, COUNT_H)
    }
    fn fps(&self) -> u32 {
        self.fps
    }
    fn pull(&mut self) -> dilla_media::Pull {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_micros() as u64);
        self.n += 1;
        let mut data = self.base.clone();
        const WHITE: [u8; 4] = [235, 235, 235, 255];
        const BLACK: [u8; 4] = [16, 16, 16, 255];
        for bit in 0..16 {
            let on = (self.n >> bit) & 1 == 1;
            fill(
                &mut data,
                (bit * COUNT_BLOCK, 0),
                (COUNT_BLOCK, COUNT_BLOCK),
                if on { WHITE } else { BLACK },
            );
        }
        let x = (self.n * 16 % u64::from(COUNT_W - COUNT_BLOCK)) as u32;
        fill(
            &mut data,
            (x, 2 * COUNT_BLOCK),
            (COUNT_BLOCK, COUNT_H - 2 * COUNT_BLOCK),
            WHITE,
        );
        self.pulls.lock().unwrap().push(at);
        dilla_media::Pull::Frame(dilla_media::Frame {
            width: COUNT_W,
            height: COUNT_H,
            format: dilla_media::PixelFormat::Bgra,
            stride: COUNT_W * 4,
            data,
        })
    }
}

#[tokio::main]
async fn main() {
    let mut url = String::new();
    let mut token = String::new();
    let mut tone: Option<f64> = None;
    let mut scripted: Option<String> = None;
    let mut noise = NoiseMode::Off;
    let mut muted = false;
    let mut args = std::env::args().skip(1);
    while let Some(k) = args.next() {
        let v = args.next().unwrap_or_else(|| panic!("{k} needs a value"));
        match k.as_str() {
            "--url" => url = v,
            "--token" => token = v,
            "--tone" => tone = Some(v.parse().expect("--tone")),
            "--script" => scripted = Some(v),
            "--muted" => muted = v == "1",
            "--noise" => {
                noise = match v.as_str() {
                    "off" => NoiseMode::Off,
                    "standard" => NoiseMode::Standard,
                    "enhanced" => NoiseMode::Enhanced,
                    _ => panic!("--noise off|standard|enhanced"),
                }
            }
            _ => panic!("unknown argument {k}"),
        }
    }

    let feed = EpochFeed::new();
    let (lines_tx, mut lines) = mpsc::unbounded_channel::<String>();
    // Keys can arrive before the join returns: the join waits for the first one.
    {
        let feed = feed.clone();
        tokio::spawn(async move {
            let mut stdin = BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = stdin.next_line().await {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.first() == Some(&"epoch") {
                    match parse_epoch(&parts[1..]) {
                        Some(e) => {
                            let n = e.epoch;
                            feed.publish(e);
                            emit(json!({"event": "epoch", "epoch": n}));
                        }
                        None => emit(json!({"event": "error", "line": line})),
                    }
                } else if lines_tx.send(line).is_err() {
                    break;
                }
            }
        });
    }

    let mic = match (tone, scripted) {
        (_, Some(name)) => {
            let (tx, rx) = mpsc::channel::<Vec<i16>>(50);
            tokio::spawn(play_script(name, tx));
            Mic::Pcm { frames: rx, noise }
        }
        (Some(hz), None) => {
            let (tx, rx) = mpsc::channel::<Vec<i16>>(50);
            tokio::spawn(async move {
                let mut n: u64 = 0;
                let mut tick = tokio::time::interval(Duration::from_millis(10));
                loop {
                    tick.tick().await;
                    let frame: Vec<i16> = (0..FRAME_SAMPLES)
                        .map(|_| {
                            let t = n as f64 / f64::from(RATE);
                            n += 1;
                            ((TAU * hz * t).sin() * 0.5 * f64::from(i16::MAX)) as i16
                        })
                        .collect();
                    if tx.send(frame).await.is_err() {
                        break;
                    }
                }
            });
            Mic::Pcm { frames: rx, noise }
        }
        (None, None) => Mic::None,
    };
    let call = match Call::join_with(
        LiveKitToken {
            url,
            token: Zeroizing::new(token),
            ice_servers: Vec::new(),
        },
        feed.clone() as Arc<dyn dilla_media::EpochKeys>,
        CallOptions {
            mic,
            playout: false,
            key_timeout: Duration::from_secs(30),
            switch: MuteSwitch::new(muted, false),
            ..CallOptions::default()
        },
    )
    .await
    {
        Ok(call) => call,
        Err(e) => {
            emit(json!({"event": "failed", "error": e.to_string()}));
            std::process::exit(2);
        }
    };
    // This peer is a measurement tool: it records the audio edges from the moment it connects, so `edges` before any
    // `listen` answers the changes since the join (a late joiner's first audio). The app's calls record none until a
    // measurement clears them (`Call::clear_audio_edges`, w2-bot-review M-C4).
    call.clear_audio_edges();
    emit(json!({"event": "connected", "identity": call.identity()}));

    // The room's end on its own (a voice takeover's removal, the room closed) is passed on once, as
    // {"event":"ended","code":"E_REMOVED"|"E_CALL_ENDED"|"E_DISCONNECTED"}: the driver ends its call ("lost").
    {
        let mut ended = call.ended();
        tokio::spawn(async move {
            if let Ok(end) = ended.wait_for(Option::is_some).await
                && let Some(end) = *end
            {
                emit(json!({"event": "ended", "code": end.code()}));
            }
        });
    }

    let mut shares_ended = call.shares_ended();
    let pulls = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
    while let Some(line) = lines.recv().await {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.as_slice() {
            ["mute", on] => {
                call.set_muted(*on == "1");
                emit(json!({"event": "muted", "on": *on == "1"}));
            }
            ["mic", id] => {
                let error = call
                    .set_mic(Some(id), dilla_media::noise::NoiseMode::Standard)
                    .await
                    .err()
                    .map(|e| e.to_string());
                emit(json!({"event": "mic", "error": error}));
            }
            #[cfg(target_os = "macos")]
            ["share", "display"] => {
                let error = match display::open() {
                    Ok(source) => call
                        .publish_video(Box::new(source))
                        .await
                        .err()
                        .map(|e| e.to_string()),
                    Err(e) => Some(e),
                };
                emit(json!({"event": "share", "error": error}));
            }
            ["share", "counting", fps] => {
                let fps: u32 = fps.parse().unwrap_or(60);
                let error = call
                    .publish_video_with(
                        Box::new(Counting::new(fps, pulls.clone())),
                        dilla_media::ShareOptions {
                            resolution: dilla_media::ShareResolution::P1080,
                            fps,
                        },
                    )
                    .await
                    .err()
                    .map(|e| e.to_string());
                emit(json!({"event": "share", "error": error}));
            }
            ["pulls"] => {
                let us = pulls.lock().unwrap().clone();
                emit(json!({"event": "pulls", "us": us}));
            }
            ["share", kind, rest @ ..] => {
                let kind = if *kind == "camera" {
                    dilla_media::ShareKind::Camera
                } else {
                    dilla_media::ShareKind::Screen
                };
                let mut source = dilla_media::TestPattern::new(kind, 320, 180, 15);
                if let Some(frames) = rest.first().and_then(|f| f.parse().ok()) {
                    source = source.ending_after(frames);
                }
                let error = call
                    .publish_video(Box::new(source))
                    .await
                    .err()
                    .map(|e| e.to_string());
                emit(json!({"event": "share", "error": error}));
            }
            ["quality", resolution, fps] => {
                let options = dilla_media::ShareOptions {
                    resolution: dilla_media::ShareResolution::from_name(resolution)
                        .unwrap_or_default(),
                    fps: fps.parse().unwrap_or(30),
                };
                let error = call
                    .configure_video(dilla_media::ShareKind::Screen, options)
                    .await
                    .err()
                    .map(|e| e.to_string());
                emit(json!({"event": "quality", "error": error}));
            }
            ["ended"] => {
                let mut kinds = Vec::new();
                if let Some(rx) = shares_ended.as_mut() {
                    while let Ok(kind) = rx.try_recv() {
                        kinds.push(format!("{kind:?}"));
                    }
                }
                emit(json!({"event": "shares_ended", "kinds": kinds}));
            }
            // Application sound is the desktop's (`app-audio`): the phone engine builds this same participant for its E3
            // walk without it, and answers these two as errors there.
            #[cfg(feature = "app-audio")]
            ["appaudio", pid] => {
                let pid: u32 = pid.parse().unwrap_or(0);
                let found = dilla_media::app_audio::sources()
                    .map_err(|e| e.to_string())
                    .and_then(|list| {
                        list.into_iter()
                            .find(|s| s.pid == pid)
                            .ok_or_else(|| "no such application".to_owned())
                    });
                let answer = match found {
                    Ok(source) => call
                        .publish_app_audio(&source, dilla_media::stop::StopTicket::never())
                        .await
                        .map_err(|e| e.to_string()),
                    Err(e) => Err(e),
                };
                match answer {
                    Ok(label) => emit(json!({"event": "appaudio", "label": label, "error": null})),
                    Err(e) => emit(json!({"event": "appaudio", "error": e})),
                }
            }
            #[cfg(feature = "app-audio")]
            ["unappaudio"] => {
                call.unpublish_app_audio().await;
                emit(json!({"event": "unappaudio"}));
            }
            ["sent"] => {
                emit(json!({"event": "sent", "video": call.sent_video().await}));
            }
            ["received"] => {
                let video: serde_json::Map<String, serde_json::Value> = call
                    .received_video()
                    .await
                    .into_iter()
                    .map(|(k, v)| {
                        let counts = json!({"plis": v.plis, "decoded": v.decoded});
                        (format!("{}:{:?}", k.device, k.kind), counts)
                    })
                    .collect();
                emit(json!({"event": "received", "video": video}));
            }
            ["unshare", kind] => {
                let kind = if *kind == "camera" {
                    dilla_media::ShareKind::Camera
                } else {
                    dilla_media::ShareKind::Screen
                };
                call.unpublish_video(kind).await;
                emit(json!({"event": "unshare"}));
            }
            ["videos"] => {
                // Each verified remote stream: its frames so far, and whether its newest frame is the test pattern
                // (the top row's eight bars, within the codec's error).
                let videos: serde_json::Map<String, serde_json::Value> = call
                    .remote_videos()
                    .borrow()
                    .iter()
                    .map(|(k, f)| {
                        let bars = (0..8u32).all(|i| {
                            let x = (i * f.width / 8) + f.width / 16;
                            let y = 2.min(f.height.saturating_sub(1));
                            let at = ((y * f.width + x) * 4) as usize;
                            // BGRA rows: red is byte 2.
                            let px = [f.bgra[at + 2], f.bgra[at + 1], f.bgra[at]];
                            let (bar, d) = dilla_media::capture_source::nearest_bar(px);
                            bar == i as usize && d < 150
                        });
                        (
                            format!("{}:{:?}", k.device, k.kind),
                            json!({"frames": f.frames, "width": f.width, "height": f.height, "bars": bars}),
                        )
                    })
                    .collect();
                emit(json!({"event": "videos", "videos": videos}));
            }
            ["stats"] => {
                let stats = call.stats();
                let levels = call.remote_audio_levels().borrow().clone();
                let peaks: serde_json::Map<String, serde_json::Value> = levels
                    .keys()
                    .filter_map(|d| {
                        let tail = call.remote_audio_tail(d)?;
                        Some((d.clone(), json!(peak_hz(&tail))))
                    })
                    .collect();
                let rtt_ms = call.rtt_ms().await;
                emit(
                    json!({"event": "stats", "media": stats, "levels": levels, "peaks": peaks, "rtt_ms": rtt_ms}),
                );
            }
            // The receive-side first-audio measurement (Task 28 wave 2, the Bot music timing tests): `listen` starts
            // over, `edges` answers each verified device's quiet/audible changes since, stamped with the wall clock.
            ["listen"] => {
                call.clear_audio_edges();
                emit(json!({"event": "listening"}));
            }
            ["edges"] => {
                let raw = call.remote_audio_edges();
                let heard: Vec<serde_json::Value> = dilla_media::heard(&raw)
                    .into_iter()
                    .map(|(t, audible)| json!({"t": t, "audible": audible}))
                    .collect();
                let edges: Vec<serde_json::Value> = raw
                    .into_iter()
                    .map(|e| {
                        json!({"device": e.device, "stream": e.stream, "t": e.at_ms, "audible": e.audible})
                    })
                    .collect();
                emit(json!({"event": "edges", "heard": heard, "edges": edges}));
            }
            ["quit"] => break,
            _ => emit(json!({"event": "error", "line": line})),
        }
    }
    call.leave().await;
    emit(json!({"event": "closed"}));
    // The call is closed: exit now. Returning from main would drop the runtime, which waits for the stdin reader's
    // blocking read (tokio::io::stdin cannot cancel it) until the driver closes stdin or kills this process: a driver
    // that waits for the exit (MediaPeer::quit) would wait out its whole bound.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    std::process::exit(0);
}

/// macOS: the main display through ScreenCaptureKit with its system picker off (the picker is the app's way; a test has
/// no one to choose): libwebrtc's capturer then takes the first display. The macOS CI's real-screen share.
#[cfg(target_os = "macos")]
mod display {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use dilla_media::{CaptureSource, Frame, PixelFormat, Pull, ShareKind};
    use livekit::webrtc::desktop_capturer::{
        CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
        DesktopFrame,
    };

    const FPS: u32 = 15;

    #[derive(Default)]
    struct Shared {
        frame: Option<Frame>,
        ended: bool,
    }

    pub struct Display {
        shared: Arc<Mutex<Shared>>,
        stop: Arc<AtomicBool>,
        size: (u32, u32),
    }

    impl Drop for Display {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
        }
    }

    /// Starts the capture and waits for its first frame (15 s at most).
    pub fn open() -> Result<Display, String> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (shared.clone(), stop.clone());
        std::thread::Builder::new()
            .name("dilla-display".into())
            .spawn(move || {
                let mut o = DesktopCapturerOptions::new(DesktopCaptureSourceType::Screen);
                o.set_sck_system_picker(false);
                let Some(mut capturer) = DesktopCapturer::new(o) else {
                    s.lock().unwrap().ended = true;
                    return;
                };
                let sink = s.clone();
                capturer.start_capture(None, move |r| match r {
                    Ok(f) => {
                        if let Some(f) = copy(&f) {
                            sink.lock().unwrap().frame = Some(f);
                        }
                    }
                    Err(CaptureError::Permanent) => sink.lock().unwrap().ended = true,
                    Err(CaptureError::Temporary) => {}
                });
                while !st.load(Ordering::Acquire) && !s.lock().unwrap().ended {
                    capturer.capture_frame();
                    std::thread::sleep(Duration::from_millis(1000 / u64::from(FPS)));
                }
            })
            .map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            {
                let g = shared.lock().unwrap();
                if let Some(f) = &g.frame {
                    let size = (f.width, f.height);
                    drop(g);
                    return Ok(Display { shared, stop, size });
                }
                if g.ended {
                    return Err("the main display's capture ended before its first frame".into());
                }
            }
            if Instant::now() >= deadline {
                stop.store(true, Ordering::Release);
                return Err("no frame from the main display within 15 s".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The capturer's BGRA frame, rows packed.
    fn copy(frame: &DesktopFrame) -> Option<Frame> {
        let (w, h) = (
            u32::try_from(frame.width()).ok()?,
            u32::try_from(frame.height()).ok()?,
        );
        let stride = frame.stride() as usize;
        let row = w as usize * 4;
        if w == 0 || h == 0 || stride < row {
            return None;
        }
        let src = frame.data();
        let mut data = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            data.extend_from_slice(src.get(y * stride..y * stride + row)?);
        }
        Some(Frame {
            width: w,
            height: h,
            format: PixelFormat::Bgra,
            stride: w * 4,
            data,
        })
    }

    impl CaptureSource for Display {
        fn kind(&self) -> ShareKind {
            ShareKind::Screen
        }
        fn size(&self) -> (u32, u32) {
            self.size
        }
        fn fps(&self) -> u32 {
            FPS
        }
        fn pull(&mut self) -> Pull {
            let mut g = self.shared.lock().unwrap();
            match g.frame.take() {
                Some(f) => Pull::Frame(f),
                None if g.ended => Pull::Ended,
                None => Pull::Idle,
            }
        }
    }
}
