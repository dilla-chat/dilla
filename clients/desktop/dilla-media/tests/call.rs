//! Task 11: the desktop's call media.
//!
//! - Task 2's interop tests 1 to 3, here with keys a real `ClientCore` derives for a real call
//!   group (`call_media_epoch`) instead of fixed ones: alice is this desktop (`ClientCore`, through
//!   the C++ `DillaFrameTransformer` and this crate's router); bob is a raw peer, a member built on
//!   `DillaGroup` whose sender and receiver are `SframeSender` and `KeyRing`.
//! - `noise_modes_available`: off, standard and enhanced each process a noise fixture; enhanced
//!   (DeepFilterNet3) lowers it by at least 10 dB within the per-frame budget.
//! - tests/live.rs runs two desktops through the SFU.

#[allow(dead_code, unused_imports, clippy::all)]
#[path = "../../../../core/dilla-core/tests/client_support/mod.rs"]
mod client_support;

use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use client_support::{CALL, Core, MediaEpochOut, RawPeer, call_raw_bob, decode_media_epoch};
use dilla_core::sframe::{Codec, KeyRing, NK, SframeSender, Slot};
use dilla_media::noise::{ENHANCED_P99_BUDGET_MS, FRAME_SAMPLES, NoiseMode, NoiseProcessor, RATE};
use dilla_media::transform::{CallMedia, Router, kid_hex};
use dilla_media::{EpochFeed, EpochKeys, MediaEpoch};
use webrtc_sys::dilla_transform_testing as testing;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

/// 20 ms of a 440 Hz tone as one Opus-sized payload: the frames' content does not matter to the
/// transform, only that each is distinct.
fn payload(n: u32) -> Vec<u8> {
    let mut v = vec![0xfc, 0xff, 0xfe];
    v.extend(n.to_be_bytes());
    v.extend([0x44; 40]);
    v
}

/// Alice's media epoch, as her `ClientCore` hands it to the call (decoded `call_media_epoch`).
fn alice_epoch(alice: &Core) -> MediaEpoch {
    let m: MediaEpochOut =
        decode_media_epoch(&alice.core.call_media_epoch(&CALL).expect("gate passes"));
    MediaEpoch {
        epoch: m.epoch,
        base_key: zeroize::Zeroizing::new(m.base_key),
        roster: m
            .roster
            .iter()
            .map(|(leaf, device, _)| (u16::try_from(*leaf).unwrap(), *device))
            .collect(),
        own_leaf: u16::try_from(m.own_leaf).unwrap(),
    }
}

/// Bob's (the web client's) view of the same epoch, from his own MLS state.
struct Web {
    epoch: u64,
    base_key: [u8; NK],
    own_leaf: u16,
    roster: Vec<(u16, [u8; 16])>,
}

fn web_epoch(bob: &RawPeer) -> Web {
    let m = bob
        .group
        .as_ref()
        .unwrap()
        .media_epoch(&bob.provider)
        .unwrap();
    Web {
        epoch: m.epoch,
        base_key: *m.base_key,
        own_leaf: u16::try_from(m.own_leaf).unwrap(),
        roster: m
            .roster
            .iter()
            .map(|r| {
                (
                    u16::try_from(r.leaf_index).unwrap(),
                    *r.device_id.as_bytes(),
                )
            })
            .collect(),
    }
}

/// Alice's call: her `ClientCore`'s keys through an [`EpochFeed`] into a [`CallMedia`] the router
/// routes the real C++ transformers to.
struct Desktop {
    router: std::sync::Arc<Router>,
    media: std::sync::Arc<CallMedia>,
    feed: std::sync::Arc<EpochFeed>,
}

impl Desktop {
    fn join(alice: &Core) -> Self {
        let router = Router::get().expect("hook");
        let media = CallMedia::new();
        router.begin(media.clone()).expect("one call");
        let feed = EpochFeed::new();
        let m = media.clone();
        feed.on_epoch(Box::new(move |epoch, key, roster, own| {
            m.install_epoch(epoch, key, &roster, own).expect("install");
        }));
        feed.publish(alice_epoch(alice));
        Desktop {
            router,
            media,
            feed,
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.router.end(&self.media);
    }
}

#[test]
fn rust_to_web_audio() {
    let _s = serial();
    let (_call, alice, bob, _) = call_raw_bob();
    let desk = Desktop::join(&alice);
    let a = alice_epoch(&alice);
    let web = web_epoch(&bob);
    assert_eq!(web.epoch, a.epoch);
    assert_eq!(
        &web.base_key, &*a.base_key,
        "both members derive one exporter key"
    );

    desk.media.expect_local("microphone", Slot::Microphone);
    let tx = testing::attach(true, false, "microphone");
    let mut ring = KeyRing::new();
    ring.install_epoch(web.epoch, &web.base_key, &web.roster, Some(web.own_leaf), 0);
    for n in 0..200u32 {
        testing::frame(tx, "audio/opus", &payload(n), false);
    }
    let sealed = testing::take_emitted(tx);
    assert_eq!(sealed.len(), 200);
    for (n, frame) in sealed.iter().enumerate() {
        assert_ne!(frame, &payload(n as u32), "never in the clear");
        let opened = ring
            .decrypt(Codec::Opus, frame, Some(&alice.device), Slot::Microphone, 0)
            .expect("the web receiver authenticates every frame as alice's");
        assert_eq!(opened.frame, payload(n as u32));
    }
    let stats = desk.media.stats();
    assert_eq!(
        stats.encrypted.get(&kid_hex(a.own_leaf, a.epoch)),
        Some(&200)
    );
    assert_eq!(stats.total_failed(), 0);
    testing::release(tx);
}

#[test]
fn web_to_rust_audio() {
    let _s = serial();
    let (_call, alice, bob, _) = call_raw_bob();
    let desk = Desktop::join(&alice);
    let web = web_epoch(&bob);
    let mut sender = SframeSender::new(&web.base_key, web.own_leaf, web.epoch, web.epoch).unwrap();
    let rx = testing::attach(false, false, "TR_bob_mic");
    desk.media
        .bind_remote(rx, bob.device, Slot::Microphone)
        .unwrap();
    for n in 0..150u32 {
        let sealed = sender
            .encrypt(Codec::Opus, Slot::Microphone, 0, &payload(n))
            .unwrap();
        testing::frame(rx, "audio/opus", &sealed, false);
    }
    let opened = testing::take_emitted(rx);
    assert_eq!(opened.len(), 150, "at least 100 opened, none failed");
    assert!(
        opened
            .iter()
            .enumerate()
            .all(|(n, f)| f == &payload(n as u32))
    );
    let stats = desk.media.stats();
    assert_eq!(stats.total_failed(), 0, "{stats:?}");
    assert_eq!(stats.verified.get(&hex(&bob.device)), Some(&150));
    testing::release(rx);
}

#[test]
fn epoch_change_mid_stream() {
    let _s = serial();
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let desk = Desktop::join(&alice);
    desk.media.expect_local("microphone", Slot::Microphone);
    let tx = testing::attach(true, false, "microphone");
    let rx = testing::attach(false, false, "TR_bob_mic");
    desk.media
        .bind_remote(rx, bob.device, Slot::Microphone)
        .unwrap();
    let e1 = web_epoch(&bob);
    let alice_device = alice.device;
    let mut web_tx = SframeSender::new(&e1.base_key, e1.own_leaf, e1.epoch, e1.epoch).unwrap();
    let mut web_rx = KeyRing::new();
    web_rx.install_epoch(e1.epoch, &e1.base_key, &e1.roster, Some(e1.own_leaf), 0);

    let mut sent = 0u32;
    let mut stream = |web_tx: &mut SframeSender, web_rx: &mut KeyRing, n: u32| -> (usize, usize) {
        let mut desk_opened = 0;
        let mut web_opened = 0;
        for _ in 0..n {
            testing::frame(tx, "audio/opus", &payload(sent), false);
            let sealed = web_tx
                .encrypt(Codec::Opus, Slot::Microphone, 0, &payload(sent))
                .unwrap();
            testing::frame(rx, "audio/opus", &sealed, false);
            sent += 1;
        }
        desk_opened += testing::take_emitted(rx).len();
        for f in testing::take_emitted(tx) {
            if web_rx
                .decrypt(Codec::Opus, &f, Some(&alice_device), Slot::Microphone, 0)
                .is_ok()
            {
                web_opened += 1;
            }
        }
        (desk_opened, web_opened)
    };
    assert_eq!(stream(&mut web_tx, &mut web_rx, 100), (100, 100));

    // Bob commits a new epoch (an UpdatePath). The web side switches first: its sender seals under
    // epoch 2 before the desktop has processed the commit, so the desktop holds those frames.
    bob.self_update(&mut call);
    let e2 = web_epoch(&bob);
    assert_eq!(e2.epoch, e1.epoch + 1);
    web_rx.install_epoch(e2.epoch, &e2.base_key, &e2.roster, Some(e2.own_leaf), 1);
    web_tx.rekey(&e2.base_key, e2.own_leaf, e2.epoch);
    let (held_phase, _) = stream(&mut web_tx, &mut web_rx, 20);
    assert_eq!(
        held_phase, 0,
        "epoch 2 not installed on the desktop yet: held, not dropped"
    );
    assert_eq!(testing::held(rx), 20);

    // Alice's ClientCore processes the commit; its new epoch reaches the call: the hold drains.
    alice.sync(&call);
    let a2 = alice_epoch(&alice);
    assert_eq!(a2.epoch, e2.epoch);
    desk.feed.publish(a2);
    assert_eq!(testing::held(rx), 0);
    assert_eq!(
        testing::take_emitted(rx).len(),
        20,
        "released in order once authenticated"
    );
    assert_eq!(desk.media.sending_epoch(), Some(e2.epoch));
    assert_eq!(stream(&mut web_tx, &mut web_rx, 100), (100, 100));

    let stats = desk.media.stats();
    assert_eq!(
        stats.total_failed(),
        0,
        "no frame dropped across the change: {stats:?}"
    );
    // 0 frames accepted under a wrong key: a receiver holding epoch 2 under another key opens none.
    let mut wrong = KeyRing::new();
    wrong.install_epoch(e2.epoch, &[0x5a; NK], &e2.roster, Some(e2.own_leaf), 0);
    testing::frame(tx, "audio/opus", &payload(9_999), false);
    let last = testing::take_emitted(tx).pop().unwrap();
    assert_eq!(
        wrong
            .decrypt(Codec::Opus, &last, Some(&alice.device), Slot::Microphone, 0)
            .map(|_| ())
            .unwrap_err()
            .code(),
        "E_SFRAME_AUTH"
    );
    testing::release(tx);
    testing::release(rx);
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A deterministic broadband noise fixture: 4 s of white noise at about -26 dBFS RMS.
fn noise_fixture() -> Vec<i16> {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..RATE as usize * 4)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 48) as i16) / 12
        })
        .collect()
}

fn rms_db(samples: &[i16]) -> f64 {
    let ms = samples
        .iter()
        .map(|s| (f64::from(*s) / 32768.0).powi(2))
        .sum::<f64>()
        / samples.len().max(1) as f64;
    10.0 * ms.max(1e-12).log10()
}

#[test]
fn noise_modes_available() {
    let input = noise_fixture();
    // Measured over the last 2 s, like the output.
    let input_db = rms_db(&input[input.len() / 2..]);
    let mut out_db = Vec::new();
    for mode in NoiseMode::ALL {
        let mut p = NoiseProcessor::new(mode).expect("every mode is available");
        let mut out = Vec::with_capacity(input.len());
        let mut times = Vec::new();
        for chunk in input.chunks(FRAME_SAMPLES) {
            let mut frame = chunk.to_vec();
            let start = Instant::now();
            p.process(&mut frame).expect("processes");
            times.push(start.elapsed().as_secs_f64() * 1_000.0);
            out.extend(frame);
        }
        // The last 2 s: past the enhanced model's 30 ms delay and every adaptation.
        let db = rms_db(&out[out.len() / 2..]);
        times.sort_by(f64::total_cmp);
        let p99 = times[(times.len() - 1) * 99 / 100];
        println!(
            "NOISE {mode:?} ({}): in {input_db:.1} dBFS, out {db:.1} dBFS, p99 {p99:.2} ms/frame",
            mode.processor()
        );
        if mode == NoiseMode::Enhanced && !cfg!(debug_assertions) {
            assert!(
                p99 < ENHANCED_P99_BUDGET_MS,
                "p99 {p99:.2} ms over the 8 ms budget"
            );
        }
        if mode == NoiseMode::Off {
            assert_eq!(out, input, "off passes the samples unchanged");
        }
        out_db.push(db);
    }
    assert!(out_db[1] < input_db, "standard suppresses some noise");
    assert!(
        input_db - out_db[2] >= 10.0,
        "enhanced lowers the noise by {:.1} dB, not 10",
        input_db - out_db[2]
    );
    // A frame of the wrong size is refused and silenced, never passed through.
    let mut p = NoiseProcessor::new(NoiseMode::Enhanced).unwrap();
    let mut short = vec![1000i16; FRAME_SAMPLES - 1];
    assert!(p.process(&mut short).is_err());
    assert!(short.iter().all(|s| *s == 0));
}

// ---- Task 28 wave 2 (lane C): the Bot's music in a real call (e2e/voice/bot-music.spec.ts, G3) ----
//
// dilla's real Bot plays the music fixtures (`testing::host::music`: a 30 s 440 Hz and a 5 s 660 Hz Ogg Opus file,
// through the same single ffmpeg as a real track) into a call of two accounts, on a host with dilla-testhost's in-process
// LiveKit SFU. Every timing runs from the sender's Enter (the composer's send: `Bot::run`, then `run_command` with the
// music command's room) to the receiver's first audible decoded frame of the Bot (`dilla_media::Call`'s receive-side
// audio edges, in a `call-peer` of its own), both on this machine's wall clock. The thresholds and run counts are the
// web spec's; the percentiles are its `percentile`.

use dilla_client::testing::host::music::{
    self, LONG, SHORT, Seat, World, percentile, record, run, timed_play,
};

/// One music test at a time: each runs its own host, Bot and SFU, and a timing measured beside another test's call
/// measures the machine.
static MUSIC: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const COLD_RUNS: usize = 10;
// 20, not bot-music.spec.ts's 10: a nearest-rank p95 of 10 samples is their maximum, so one stall of a shared runner
// (CI: nine starts 257-342 ms and one 585 ms, measured alone) failed the budget; of 20 it is the 19th.
const REPEAT_RUNS: usize = 20;
const GAP_RUNS: usize = 3;
/// The fixtures' lengths (`SHORT` is 5 s, `LONG` 30 s), in ms.
const SHORT_MS: f64 = 5_000.0;
const LONG_MS: f64 = 30_000.0;
/// How long the gap test keeps recording after the 30 s track took over.
const TAKEOVER_TAIL_MS: f64 = 2_000.0;
/// When the gap test stops waiting for the takeover: both 5 s tracks, then half the 30 s one. The takeover belongs at
/// about 10 s; past this the 30 s track would be half over and the run has failed for a reason other than timing.
const TAKEOVER_DEADLINE_MS: f64 = 2.0 * SHORT_MS + LONG_MS / 2.0;

/// bot-music.spec.ts `seatBoth`: Ada and Bea (each a started device) in `room`, muted, listening only.
async fn seat_both(w: &mut World, room: dilla_client::state::ChannelId) -> (Seat, Seat) {
    let ada = w.ada_client.take().expect("Ada's first device");
    let bea = w.device(&w.bea).await;
    let (mut a, mut b) = (Seat::new(ada), Seat::new(bea));
    a.join(room).await;
    b.join(room).await;
    (a, b)
}

/// e2e/voice/bot-music.spec.ts "play from Enter to first audio frame meets G3": ten cold `/play`s, each in a voice room
/// whose call the Bot was never in (both people move there, the last room's music stopped first); p50 within 1 s and
/// p95 within 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn bot_play_from_enter_to_first_audio_frame_meets_g3() {
    let _one = MUSIC.lock().await;
    let rooms: Vec<String> = (0..COLD_RUNS).map(|i| format!("cold-{i}")).collect();
    let names: Vec<&str> = rooms.iter().map(String::as_str).collect();
    let mut w = World::new("g3-cold", &names).await;
    let (mut ada, mut bea) = {
        let room = w.rooms[0];
        seat_both(&mut w, room).await
    };
    bea.quiet().await;
    let mut runs = Vec::new();
    for i in 0..COLD_RUNS {
        if i > 0 {
            run(
                &ada.client,
                w.community,
                w.general,
                "/stop",
                "Music stopped.",
            )
            .await;
            ada.join(w.rooms[i]).await;
            bea.join(w.rooms[i]).await;
            bea.quiet().await;
        }
        runs.push(timed_play(&ada.client, w.community, w.general, &bea, LONG).await);
    }
    record("cold-play", &runs);
    let (p50, p95) = (percentile(&runs, 50.0), percentile(&runs, 95.0));
    assert!(
        p50 <= 1000.0,
        "cold /play p50 {p50:.0} ms over 1000 ms: {runs:?}"
    );
    assert!(
        p95 <= 2000.0,
        "cold /play p95 {p95:.0} ms over 2000 ms: {runs:?}"
    );
}

/// e2e/voice/bot-music.spec.ts "next queued track gap is under 150 ms": the 5 s track, then a second 5 s one and the 30 s
/// one queued behind it; once both short ones must have ended (with a second to spare), the gap is the receiver's longest
/// quiet span since the first track started. A receiver that is quiet at the end never heard the next track start.
/// #214: the queued tracks play through the Bot's one stream (one publication, one sender), so the receiver hears both
/// switches on the stream it first heard: no new stream, decoder or replay window per track, and neither 5 s track is cut
/// short (the 30 s one leads the receiver's audio no earlier than 9.9 s in). A run over the limit names
/// its legs: the receiver's quiet and audible edges around the gap with each stream's edges near it, and the window's
/// evidence for the receiver (`call-peer`), the host with its SFU, and the Bot.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn bot_next_queued_track_gap_is_under_150_ms() {
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-gap", &["gap-room"]).await;
    let (ada, bea) = {
        let room = w.rooms[0];
        seat_both(&mut w, room).await
    };
    let mut gaps = Vec::new();
    let mut evidence = Vec::new();
    let mut legs = Vec::new();
    for i in 0..GAP_RUNS {
        run(
            &ada.client,
            w.community,
            w.general,
            "/stop",
            "Music stopped.",
        )
        .await;
        bea.quiet().await;
        timed_play(&ada.client, w.community, w.general, &bea, SHORT).await;
        let started = bea
            .edges()
            .await
            .iter()
            .rfind(|e| e.audible)
            .map_or(0.0, |e| e.t);
        let window = support::stall::Window::begin(&support::stall::media_path_pids());
        for track in [SHORT, LONG] {
            let queued = run(
                &ada.client,
                w.community,
                w.general,
                &music::play(track),
                "Track added to the music queue.",
            )
            .await;
            assert!(queued.contains("Track added"), "{queued}");
        }
        // The 30 s track (440 Hz) is the loudest of the receiver's last second only once both 5 s tracks (660 Hz)
        // played out: its first reading here bounds when it started.
        // Only after a 660 Hz reading: right after a /stop the receiver's last second can still hold the run before's 30 s
        // track.
        // The window runs until TAKEOVER_TAIL_MS after the 440 Hz takeover, so the switch's edges are all recorded
        // whenever it lands. It ends without one only at TAKEOVER_DEADLINE_MS, which the queue's own lengths set: a
        // loaded machine that hears the takeover late is measured, not failed as "not heard yet" (final fix wave B1).
        let (mut short_heard, mut long_from) = (false, None);
        loop {
            let elapsed = music::wall_ms() - started;
            match long_from {
                Some(from) if elapsed >= from + TAKEOVER_TAIL_MS => break,
                None if elapsed > TAKEOVER_DEADLINE_MS => break,
                Some(_) => {}
                None => {
                    let hz = bea.peak_hz().await;
                    if (hz - 660.0).abs() <= 20.0 {
                        short_heard = true;
                    } else if short_heard && (hz - 440.0).abs() <= 20.0 {
                        long_from = Some(music::wall_ms() - started);
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        evidence.push(window.finish());
        let after: Vec<_> = bea
            .edges()
            .await
            .into_iter()
            .filter(|e| e.t > started)
            .collect();
        let shown: Vec<(i64, bool)> = after
            .iter()
            .map(|e| ((e.t - started) as i64, e.audible))
            .collect();
        let gap = longest_quiet(&after).map_or(0.0, |(quiet, audible)| audible - quiet);
        if after.last().is_some_and(|e| !e.audible) {
            let (_, streams) = bea.edges_raw().await;
            panic!("the next track never started: edges {shown:?}; each stream's: {streams:?}");
        }
        // What plays now is the queued track (the 30 s one at 440 Hz), not the first one held on.
        let hz = bea.peak_hz().await;
        assert!(
            (hz - 440.0).abs() <= 20.0,
            "the next track is not what plays: {hz} Hz, edges {shown:?}"
        );
        // Both switches play through the stream the first track started on.
        let (_, streams) = bea.edges_raw().await;
        let heard = streams_audible_after(&streams, started);
        eprintln!(
            "G3 gap run {i}: {gap:.0} ms ({hz} Hz now, 440 Hz from {long_from:?} ms), streams {heard:?}, edges {shown:?}"
        );
        // Neither 5 s track was cut short: the 30 s one leads the receiver's audio only after two whole 5 s tracks
        // (10 s from the first one's audible start, less what the cold first track lost to the subscription, plus about
        // half the 1 s window the peak is taken over). A queued track whose last queued second was dropped leads at
        // about 9.5 s.
        let long_from = long_from.expect("440 Hz was heard by the end of the window");
        assert!(
            long_from >= 9_900.0,
            "the 30 s track led the receiver's audio {long_from:.0} ms after the first track started: a 5 s track was \
             cut short; edges {shown:?}"
        );
        assert!(
            heard.len() == 1,
            "the queued tracks did not play through one stream: {heard:?}; each stream's: {streams:?}"
        );
        legs.push(receiver_leg(&after, &streams, started));
        gaps.push(gap.max(0.0));
    }
    record("next-track-gap", &gaps);
    for (run, gap) in gaps.iter().enumerate() {
        assert!(
            *gap < 150.0,
            "{}; {}",
            support::stall::gap_failure_message(run, *gap, &gaps, &evidence[run]),
            legs[run]
        );
    }
}

/// The longest quiet span of `edges`: its quiet edge and the audible edge that ends it (wall ms).
fn longest_quiet(edges: &[music::Edge]) -> Option<(f64, f64)> {
    edges
        .windows(2)
        .filter(|p| !p[0].audible)
        .map(|p| (p[0].t, p[1].t))
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
}

/// The streams that turned audible at or after `started` (the call audio's audible edge, give or take half a ms).
fn streams_audible_after(streams: &[serde_json::Value], started: f64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in streams {
        let at = e["t"].as_f64().unwrap_or(0.0);
        if e["audible"].as_bool() == Some(true) && at >= started - 0.5 {
            let s = e["stream"].as_str().unwrap_or_default().to_owned();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// The receiver's leg of the longest quiet span after `started`, on the wall clock: its quiet edge and the audible edge
/// that ends it, and each stream's edges within 500 ms of it.
fn receiver_leg(after: &[music::Edge], streams: &[serde_json::Value], started: f64) -> String {
    let Some((quiet, audible)) = longest_quiet(after) else {
        return "receiver leg: no quiet span".to_owned();
    };
    let near: Vec<String> = streams
        .iter()
        .filter_map(|e| {
            let t = e["t"].as_f64()?;
            (t >= quiet - 500.0 && t <= audible + 500.0).then(|| {
                let state = if e["audible"].as_bool() == Some(true) {
                    "audible"
                } else {
                    "quiet"
                };
                format!("{} {state} at {t:.0}", e["stream"].as_str().unwrap_or("?"))
            })
        })
        .collect();
    format!(
        "receiver leg: quiet at {quiet:.0} (+{:.0} ms), audible again at {audible:.0} (+{:.0} ms); each stream's near it: [{}]",
        quiet - started,
        audible - started,
        near.join(", ")
    )
}

/// Review Focus 3 (#214): a listener who joins right after a queued-track switch hears the next track, on the Bot's
/// one stream, without a gap. The 5 s track plays with the 30 s one queued. The Bot's advance saves the queue as soon
/// as the 5 s track's input ends, while its last queued second still plays: the newcomer starts joining at that moment
/// (the first `/queue` that names the 30 s track as playing), so its join's commit (a new epoch, which the Bot re-keys
/// its one sender to in place) lands after the next track attached to the stream, not during the switch itself. The
/// newcomer hears the 30 s track (440 Hz) and, from its first audible frame on, no quiet span of 150 ms; the first
/// listener keeps hearing the one stream.
///
/// The keying of a join that lands during the switch (before or after the next track attaches) is covered
/// deterministically by the Bot's Go test `TestAListenerJoiningMidSwitchHearsTheNextTrack`
/// (internal/bot/music/livekit/stream_test.go); this test is the end-to-end leg through the SFU.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn a_listener_joining_after_a_switch_hears_the_next_track() {
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-switch-join", &["switch-room"]).await;
    let room = w.rooms[0];
    let (c, here) = (w.community, w.general);
    // Bea's device signs in first, outside the call, so it joins during the switch.
    let mut late = Seat::new(w.device(&w.bea).await);
    let mut first = Seat::new(w.ada_client.take().unwrap());
    first.join(room).await;
    first.quiet().await;
    timed_play(&first.client, c, here, &first, SHORT).await;
    let started = first
        .edges()
        .await
        .iter()
        .rfind(|e| e.audible)
        .map_or(0.0, |e| e.t);
    run(
        &first.client,
        c,
        here,
        &music::play(LONG),
        "Track added to the music queue.",
    )
    .await;
    // The advance: once the 5 s track's input ended, the queue names the 30 s one as playing (each `/queue` waits for
    // its answer; no fixed pause).
    let deadline = std::time::Instant::now() + music::WAIT;
    loop {
        let queue = run(&first.client, c, here, "/queue", "Now playing: ").await;
        if queue
            .lines()
            .any(|l| l.starts_with("Now playing: ") && l.contains(LONG))
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the Bot never advanced to the queued track: {queue}"
        );
    }
    let joined_at = music::wall_ms();
    late.join(room).await;
    let heard = late.first_audio(joined_at).await;
    eprintln!(
        "G3 after-switch joiner heard the Bot {:.0} ms after starting to join, {:.0} ms into the first track",
        heard - joined_at,
        joined_at - started
    );
    // The newcomer hears the next track: the 30 s one at 440 Hz.
    let deadline = std::time::Instant::now() + music::WAIT;
    loop {
        let hz = late.peak_hz().await;
        if (hz - 440.0).abs() <= 20.0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the newcomer never heard the next track: {hz} Hz"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // Two seconds of the next track: from its first audible frame on, the newcomer heard no quiet span over the limit.
    while music::wall_ms() - heard <= 2_000.0 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let after: Vec<_> = late
        .edges()
        .await
        .into_iter()
        .filter(|e| e.t >= heard)
        .collect();
    let gap = longest_quiet(&after).map_or(0.0, |(quiet, audible)| audible - quiet);
    let (_, streams) = late.edges_raw().await;
    assert!(
        after.last().is_some_and(|e| e.audible) && gap < 150.0,
        "the newcomer's audio has a {gap:.0} ms gap or ended: edges {after:?}; {}",
        receiver_leg(&after, &streams, heard)
    );
    // The first listener still hears the one stream the first track started on.
    first.audible().await;
    let (_, streams) = first.edges_raw().await;
    let heard_streams = streams_audible_after(&streams, started);
    assert!(
        heard_streams.len() == 1,
        "the first listener heard more than the one stream: {heard_streams:?}; each stream's: {streams:?}"
    );
}

/// e2e/voice/bot-music.spec.ts "a repeated track starts within 500 ms at p95": the session's first `/play` joins the
/// room and fills the lookup cache; ten more, each after a `/stop`, repeat the track.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn bot_repeated_track_starts_within_500_ms_at_p95() {
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-repeat", &["repeat-room"]).await;
    let (ada, bea) = {
        let room = w.rooms[0];
        seat_both(&mut w, room).await
    };
    run(
        &ada.client,
        w.community,
        w.general,
        "/stop",
        "Music stopped.",
    )
    .await;
    bea.quiet().await;
    timed_play(&ada.client, w.community, w.general, &bea, LONG).await;
    let mut runs = Vec::new();
    for _ in 0..REPEAT_RUNS {
        run(
            &ada.client,
            w.community,
            w.general,
            "/stop",
            "Music stopped.",
        )
        .await;
        bea.quiet().await;
        runs.push(timed_play(&ada.client, w.community, w.general, &bea, LONG).await);
    }
    record("repeat-play", &runs);
    let p95 = percentile(&runs, 95.0);
    assert!(
        p95 <= 500.0,
        "repeated track p95 {p95:.0} ms over 500 ms: {runs:?}"
    );
    // Task 3: no drift across the session. A start that waits on a read bucket the earlier cycles drained grows run
    // by run (CI: 296 ms mean in runs 1-10, 419 ms in runs 11-20); the later half's median stays within 1.25 times the
    // earlier half's, plus 50 ms.
    let (early, late) = runs.split_at(REPEAT_RUNS / 2);
    let (early, late) = (percentile(early, 50.0), percentile(late, 50.0));
    assert!(
        late <= 1.25 * early + 50.0,
        "repeated track starts drift: median {late:.0} ms in runs 11-20 over 1.25 x {early:.0} ms + 50 ms: {runs:?}"
    );
}

/// e2e/voice/bot-music.spec.ts "a device that joins while the Bot plays hears it" (fix round 1, C1/I4): the join's
/// commit moves the call to a new epoch; the Bot applies it and re-keys its sender, so the newcomer (who never held the
/// old epoch's key) decrypts the Bot's frames, and the first listener still hears it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn a_device_joining_while_the_bot_plays_hears_it() {
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-late", &["late-room"]).await;
    let room = w.rooms[0];
    // Bea's device signs in first, outside the call, so it joins while the Bot is still playing.
    let mut late = Seat::new(w.device(&w.bea).await);
    let mut first = Seat::new(w.ada_client.take().unwrap());
    first.join(room).await;
    first.quiet().await;
    timed_play(&first.client, w.community, w.general, &first, LONG).await;
    // A second track queued behind it keeps the Bot playing through the join.
    run(
        &first.client,
        w.community,
        w.general,
        &music::play(LONG),
        "Track added to the music queue.",
    )
    .await;
    let joined_at = music::wall_ms();
    late.join(room).await;
    let heard = late.first_audio(joined_at).await;
    eprintln!(
        "G3 late joiner heard the Bot {:.0} ms after starting to join",
        heard - joined_at
    );
    late.audible().await;
    // The first listener still hears it too (the Bot re-keyed in place, without stopping).
    first.audible().await;
}

/// e2e/voice/bot-music.spec.ts "a Bot restart mid-queue resumes": a track playing and one queued behind it; the host
/// stops and starts the supervised Bot; the queue is intact (the playing track restored paused, the queued one after
/// it), and `/resume` is heard again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn the_player_resumes_after_a_bot_restart_mid_queue() {
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-restart", &["restart-room"]).await;
    let room = w.rooms[0];
    let (ada, bea) = seat_both(&mut w, room).await;
    let (c, here) = (w.community, w.general);
    run(&ada.client, c, here, "/stop", "Music stopped.").await;
    bea.quiet().await;
    timed_play(&ada.client, c, here, &bea, LONG).await;
    run(
        &ada.client,
        c,
        here,
        &music::play(SHORT),
        "Track added to the music queue.",
    )
    .await;
    let before = run(&ada.client, c, here, "/queue", "Now playing: ").await;
    assert!(before.contains(LONG), "{before}");
    assert!(before.contains(&format!("1. {SHORT}")), "{before}");
    // The host's control endpoint stops and starts the supervised Bot (/debug/bot/stop, /debug/bot/start).
    tokio::task::block_in_place(|| w.host.restart_bot());
    bea.quiet().await;
    // The queue is intact: the playing track (restored paused, as every restart restores it) and the one after it.
    let after = run(&ada.client, c, here, "/queue", "fixture").await;
    assert!(after.contains(LONG), "{after}");
    assert!(after.contains(&format!("1. {SHORT}")), "{after}");
    bea.listen().await;
    let (enter, row) = music::command(&ada.client, c, here, "/resume");
    let heard = bea.first_audio(enter).await;
    let answer = music::answer(&ada.client, here, row, "Music resumed.").await;
    eprintln!(
        "G3 resume after a Bot restart: {:.0} ms ({answer}); refusals {:?}",
        heard - enter,
        w.host.bot_refusals()
    );
    let resumed = run(&ada.client, c, here, "/queue", "Now playing: ").await;
    assert!(resumed.contains(LONG), "{resumed}");
    assert!(resumed.contains(&format!("1. {SHORT}")), "{resumed}");
    bea.audible().await;
}

/// e2e/voice/bot-music.spec.ts "a new device uses /play within its first session": a fresh device of Bea (a DJ), signed
/// in here, joins the room and plays with no registration step between. Voice takeover (internal/api/voicetakeover.go):
/// its join removes Bea's first device from the room. Ada, listening, hears the Bot within the cold budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot and SFU: target/dilla-testhost, target/dillabot, dilla-bot-core, the wasi core and ffmpeg"]
async fn a_new_device_uses_play_within_its_first_session() {
    use dilla_client::calls::CallPhase;
    let _one = MUSIC.lock().await;
    let mut w = World::new("g3-device", &["device-room"]).await;
    let room = w.rooms[0];
    let (listener, first) = seat_both(&mut w, room).await;
    listener.quiet().await;
    let client = dilla_client::testing::host::second_device(&w.host, &mut w.bea, "g3-device").await;
    w.ready(&client).await;
    let mut device = Seat::new(client);
    device.join(room).await;
    // The first device leaves the call: the instance removes it from the room, and its own call ends.
    let (gone, mine) = (first.device, device.device);
    dilla_client::testing::host::wait_for(
        &listener.client,
        music::WAIT,
        "Bea's first device leaves the room",
        |s| {
            s.voice
                .participants(room)
                .iter()
                .all(|p| p.device_id != gone)
                && s.voice
                    .participants(room)
                    .iter()
                    .any(|p| p.device_id == mine)
        },
    )
    .await;
    dilla_client::testing::host::wait_for(
        &first.client,
        music::WAIT,
        "the first device's call ends",
        |s| s.voice.call.phase == CallPhase::Idle,
    )
    .await;
    let elapsed = timed_play(&device.client, w.community, w.general, &listener, LONG).await;
    eprintln!("G3 new-device first /play: {elapsed:.0} ms");
    assert!(
        elapsed <= 2000.0,
        "a new device is heard within the cold budget: {elapsed:.0} ms"
    );
    drop(device);
}

/// A screen sender bound under fixed keys (alice at leaf 0, a viewer at leaf 1), as `Call::publish_video` binds one.
struct ScreenSender {
    _serial: MutexGuard<'static, ()>,
    router: std::sync::Arc<Router>,
    media: std::sync::Arc<CallMedia>,
    tx: u64,
}

const SCREEN_BASE: [u8; NK] = [0x31; NK];
const SCREEN_ROSTER: [(u16, [u8; 16]); 2] = [(0, [0xaa; 16]), (1, [0xbb; 16])];

impl ScreenSender {
    fn bound(track: &str) -> Self {
        let serial = serial();
        let router = Router::get().expect("hook");
        let media = CallMedia::new();
        router.begin(media.clone()).expect("no other call");
        media
            .install_epoch(5, &SCREEN_BASE, &SCREEN_ROSTER, 0)
            .expect("keys");
        media.expect_local(track, Slot::ScreenVideo);
        let tx = testing::attach(true, true, track);
        ScreenSender {
            _serial: serial,
            router,
            media,
            tx,
        }
    }
}

impl Drop for ScreenSender {
    fn drop(&mut self) {
        testing::release(self.tx);
        self.router.end(&self.media);
    }
}

const VP8_KEY_FRAME: &[u8] = &[
    0x50, 0x02, 0x00, 0x9d, 0x01, 0x2a, 0x80, 0x02, 0xe0, 0x01, 0xaa, 0xbb, 0xcc,
];
/// An AV1 temporal unit (an OBU header and some payload): AV1 has no dilla-sframe/1 prefix rule.
const AV1_FRAME: &[u8] = &[
    0x12, 0x00, 0x0a, 0x0b, 0x00, 0x00, 0x00, 0x24, 0xc4, 0xff, 0xdf,
];

/// fail-closed.spec.ts "a sender labelled with a server-forced codec (AV1) still attaches and encrypts what it sends":
/// the screen sender's transformer is attached and bound before any frame, whatever codec the server named; the VP8
/// it is given is sealed under the screen slot, and a viewer opens it.
#[test]
fn a_forced_codec_sender_attaches_and_encrypts() {
    let s = ScreenSender::bound("screen-forced-av1");
    testing::frame(s.tx, "video/VP8", VP8_KEY_FRAME, true);
    let sealed = testing::take_emitted(s.tx);
    assert_eq!(sealed.len(), 1, "the frame went out, sealed");
    assert_ne!(sealed[0], VP8_KEY_FRAME, "never the plaintext");
    let mut viewer = KeyRing::new();
    viewer.install_epoch(5, &SCREEN_BASE, &SCREEN_ROSTER, Some(1), 0);
    let opened = viewer
        .decrypt(
            Codec::Vp8,
            &sealed[0],
            Some(&[0xaa; 16]),
            Slot::ScreenVideo,
            0,
        )
        .expect("the viewer opens it");
    assert_eq!(opened.frame, VP8_KEY_FRAME);
    assert_eq!(s.media.stats().total_failed(), 0);
}

/// A sender whose frames have no prefix rule (AV1) sends 0 media bytes: every AV1 frame of a bound
/// screen sender is dropped (`unsupportedCodec`); nothing leaves, not even a header.
#[test]
fn av1_without_prefix_rule_sends_nothing() {
    let s = ScreenSender::bound("screen-av1");
    for key in [true, false, false] {
        testing::frame(s.tx, "video/AV1", AV1_FRAME, key);
    }
    assert_eq!(testing::emitted_count(s.tx), 0, "0 media bytes");
    assert!(testing::take_emitted(s.tx).is_empty());
    assert_eq!(s.media.stats().failed.get("unsupportedCodec"), Some(&3));
    assert!(s.media.stats().encrypted.is_empty());
}

/// An audio host with no device at all (a server, a VM, a machine whose sound is off).
struct NoAudio;

impl dilla_media::devices::AudioHost for NoAudio {
    fn list(&self) -> dilla_media::devices::DeviceList {
        dilla_media::devices::DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::InputSink,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::OutputSource,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no speaker".into()))
    }
}

/// Package 8a (beta.5 joined with no output device and played nowhere): a join that plays the call, on a machine with
/// no output device, is not failed by the speaker. It goes on to the room (here one that is not there, so the join ends
/// with the room's error, not an audio one: the desktop would otherwise report the media as failed and leave).
#[test]
fn a_join_without_an_output_device_gets_past_the_speaker() {
    let _s = serial();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let feed = EpochFeed::new();
    feed.publish(MediaEpoch {
        epoch: 1,
        base_key: zeroize::Zeroizing::new([7; 16]),
        roster: vec![(0, [1; 16])],
        own_leaf: 0,
    });
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let joined = rt.block_on(dilla_media::Call::join_on(
        dilla_media::LiveKitToken {
            url: format!("ws://127.0.0.1:{port}"),
            token: zeroize::Zeroizing::new("t".into()),
            ice_servers: Vec::new(),
        },
        feed as std::sync::Arc<dyn EpochKeys>,
        dilla_media::CallOptions {
            mic: dilla_media::Mic::None,
            playout: true,
            key_timeout: std::time::Duration::from_secs(5),
            ..dilla_media::CallOptions::default()
        },
        std::sync::Arc::new(NoAudio),
    ));
    match joined {
        Err(dilla_media::MediaError::Room(_)) => {}
        Err(e) => panic!("the join failed before the room: {e}"),
        Ok(_) => panic!("there is no room at that port"),
    }
}

/// An audio host that records the output device of every speaker asked for and plays on nothing: each open succeeds but
/// one on the device it refuses.
struct Outputs(std::sync::Mutex<Vec<Option<String>>>, Option<&'static str>);

struct Silent;

impl dilla_media::devices::Running for Silent {}

impl dilla_media::devices::AudioHost for Outputs {
    fn list(&self) -> dilla_media::devices::DeviceList {
        dilla_media::devices::DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::InputSink,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        device: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::OutputSource,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        self.0
            .lock()
            .unwrap()
            .push(device.map(|d| d.as_str().to_owned()));
        if device.is_some_and(|d| Some(d.as_str()) == self.1) {
            return Err(dilla_media::MediaError::Audio("speaker not found".into()));
        }
        Ok(Box::new(Silent))
    }
}

/// Task 6: a call plays on the saved Output device (`CallOptions::speaker`), not on System default. Before, the call's
/// speaker always opened `None`. A saved output that cannot be opened gives way to System default and the join goes
/// on (review Minor 3). The room is not there, so each join ends with the room's error after the speaker.
#[test]
fn a_call_opens_its_speaker_on_the_saved_output() {
    let _s = serial();
    assert_eq!(join_playing_on(None), vec![Some("headset".to_owned())]);
    assert_eq!(
        join_playing_on(Some("headset")),
        vec![Some("headset".to_owned()), None],
        "refused: System default, and the join reached the room"
    );
}

/// Joins a call that plays on "headset" through a host refusing `refuse`; answers every output asked for.
fn join_playing_on(refuse: Option<&'static str>) -> Vec<Option<String>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let feed = EpochFeed::new();
    feed.publish(MediaEpoch {
        epoch: 1,
        base_key: zeroize::Zeroizing::new([7; 16]),
        roster: vec![(0, [1; 16])],
        own_leaf: 0,
    });
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let host = std::sync::Arc::new(Outputs(std::sync::Mutex::new(Vec::new()), refuse));
    let joined = rt.block_on(dilla_media::Call::join_on(
        dilla_media::LiveKitToken {
            url: format!("ws://127.0.0.1:{port}"),
            token: zeroize::Zeroizing::new("t".into()),
            ice_servers: Vec::new(),
        },
        feed as std::sync::Arc<dyn EpochKeys>,
        dilla_media::CallOptions {
            mic: dilla_media::Mic::None,
            playout: true,
            speaker: Some("headset".into()),
            key_timeout: std::time::Duration::from_secs(5),
            ..dilla_media::CallOptions::default()
        },
        host.clone(),
    ));
    assert!(
        matches!(joined, Err(dilla_media::MediaError::Room(_))),
        "the join got past the speaker"
    );
    host.0.lock().unwrap().clone()
}

// ---- A call that ends releases its PeerConnections ----
//
// Every sender and receiver of a PeerConnection holds one frame transformer, so the process's live transformer count
// (`dilla_media::ffi::live_transformers`) is how many of them are still alive. Alice is a desktop `Call` in this
// process (the hook is process-wide: one call per process); Bob is a `call-peer` process sending a tone, so Alice holds
// a sender (her microphone) and a receiver (his) through dilla-testhost's in-process SFU.

mod support {
    pub mod live;
    pub mod stall;
}

use std::time::Duration;

use dilla_media::ffi::live_transformers;

/// Seats Alice (this process, a PCM microphone of silence) and Bob (a `call-peer`) in one call, and waits until Alice
/// hears Bob's verified device: her PeerConnections then hold her sender's and Bob's receiver's transformers.
fn seat_alice_with_bob(
    rt: &tokio::runtime::Runtime,
) -> (dilla_media::Call, support::live::Peer, support::live::Host) {
    seat_alice_with_bob_closing(rt, dilla_media::RoomCloses::default())
}

/// [`seat_alice_with_bob`] whose call registers its room's close, should it be dropped, with `room_closes`.
fn seat_alice_with_bob_closing(
    rt: &tokio::runtime::Runtime,
    room_closes: dilla_media::RoomCloses,
) -> (dilla_media::Call, support::live::Peer, support::live::Host) {
    seat_alice_with_bob_sending(rt, room_closes, None)
}

/// [`seat_alice_with_bob_closing`] whose Alice sends a sine at `alice_tone` Hz (`None`: silence).
fn seat_alice_with_bob_sending(
    rt: &tokio::runtime::Runtime,
    room_closes: dilla_media::RoomCloses,
    alice_tone: Option<f64>,
) -> (dilla_media::Call, support::live::Peer, support::live::Host) {
    seat_alice_with_bob_from(
        rt,
        room_closes,
        dilla_media::gate::InputConfig::OPEN,
        NoiseMode::Off,
        move |n| match alice_tone {
            Some(hz) => sine(hz, n),
            None => vec![0; FRAME_SAMPLES],
        },
    )
}

/// [`seat_alice_with_bob_closing`] whose Alice's microphone sends frame `n` of `source` at the `n`th 10 ms tick, through
/// the input stage `input`.
fn seat_alice_with_bob_from(
    rt: &tokio::runtime::Runtime,
    room_closes: dilla_media::RoomCloses,
    input: dilla_media::gate::InputConfig,
    noise: NoiseMode,
    source: impl FnMut(usize) -> Vec<i16> + Send + 'static,
) -> (dilla_media::Call, support::live::Peer, support::live::Host) {
    let host = support::live::start_host();
    let (_group, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = support::live::token(&host.control, &room, &a_dev);
    let (_, b_token) = support::live::token(&host.control, &room, &b_dev);
    let mut bob_peer = support::live::Peer::start(&url, &b_token, 440);
    bob_peer.epoch(&support::live::bob_epoch(&bob));

    let feed = EpochFeed::new();
    feed.publish(alice_epoch(&alice));
    let options = dilla_media::CallOptions {
        room_closes,
        input,
        ..dilla_media::CallOptions::default()
    };
    let call = alice_joins(rt, (url, a_token), feed, options, noise, source).expect("Alice joins");
    bob_peer.next("connected", Duration::from_secs(30));
    let mut levels = call.remote_audio_levels();
    rt.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(30),
            levels.wait_for(|l| l.contains_key(&b_dev)),
        )
        .await
        .expect("Alice hears Bob within 30 s")
        .expect("the call is live");
    });
    (call, bob_peer, host)
}

/// Alice's join: no speaker, and a microphone that sends frame `n` of `source` at the `n`th 10 ms tick.
fn alice_joins(
    rt: &tokio::runtime::Runtime,
    (url, token): (String, String),
    feed: std::sync::Arc<EpochFeed>,
    options: dilla_media::CallOptions,
    noise: NoiseMode,
    mut source: impl FnMut(usize) -> Vec<i16> + Send + 'static,
) -> Result<dilla_media::Call, dilla_media::MediaError> {
    rt.block_on(async {
        let (tx, frames) = tokio::sync::mpsc::channel::<Vec<i16>>(50);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            // A late tick is not made up in a burst: the microphone never runs ahead of real time into the channel, so
            // the frame count is what the encoder is given, give or take a frame.
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut n = 0usize;
            loop {
                tick.tick().await;
                let frame = source(n);
                n += 1;
                if tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        dilla_media::Call::join_with(
            dilla_media::LiveKitToken {
                url,
                token: zeroize::Zeroizing::new(token),
                ice_servers: Vec::new(),
            },
            feed as std::sync::Arc<dyn EpochKeys>,
            dilla_media::CallOptions {
                mic: dilla_media::Mic::Pcm { frames, noise },
                playout: false,
                key_timeout: Duration::from_secs(30),
                ..options
            },
        )
        .await
    })
}

/// Frame `n` of a sine at `hz`.
fn sine(hz: f64, n: usize) -> Vec<i16> {
    (0..FRAME_SAMPLES)
        .map(|i| {
            let t = (n * FRAME_SAMPLES + i) as f64 / f64::from(RATE);
            ((t * hz * std::f64::consts::TAU).sin() * 8000.0) as i16
        })
        .collect()
}

/// The person was muted by a moderator while they joined: the SFU refuses the microphone and the join fails. The app joins
/// again with the same switch, whose mute the failed join must not leave shut: once they may speak, they are heard.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_join_whose_microphone_was_refused_leaves_the_switch_to_the_next() {
    let _serial = serial();
    let rt = call_runtime();
    let host = support::live::start_host();
    let (_group, alice, bob, _) = call_raw_bob();
    let (a_dev, room) = (hex(&alice.device), hex(&CALL));
    let (url, b_token) = support::live::token(&host.control, &room, &hex(&bob.device));
    let mut bob_peer = support::live::Peer::start(&url, &b_token, 660);
    bob_peer.epoch(&support::live::bob_epoch(&bob));
    let feed = EpochFeed::new();
    feed.publish(alice_epoch(&alice));
    let switch = dilla_media::MuteSwitch::new(false, false);
    let join = |token| {
        let options = dilla_media::CallOptions {
            switch: switch.clone(),
            ..dilla_media::CallOptions::default()
        };
        let tone = |n| sine(440.0, n);
        alice_joins(&rt, token, feed.clone(), options, NoiseMode::Off, tone)
    };

    let refused = join(support::live::token_without_publish(
        &host.control,
        &room,
        &a_dev,
    ));
    assert!(matches!(refused, Err(dilla_media::MediaError::Room(_))));

    let call = join(support::live::token(&host.control, &room, &a_dev)).expect("Alice joins");
    assert!(!call.is_muted() && !switch.is_muted());
    support::live::hears(&mut bob_peer, &a_dev, 440.0, Duration::from_secs(20));
    rt.block_on(call.leave());
}

/// Polls every 50 ms, for at most 5 s, until no frame transformer is alive in this process; the count left otherwise.
fn every_transformer_released() -> Result<(), usize> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let live = live_transformers();
        if live == 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(live);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The transformer count is the process's, so a counting test runs alone: beside every `serial()` test and every music
/// test, whose seats hold calls (and their transformers) of their own. `MUSIC` first, the order no other test reverses.
fn alone() -> (
    tokio::sync::MutexGuard<'static, ()>,
    MutexGuard<'static, ()>,
) {
    let music = MUSIC.blocking_lock();
    (music, serial())
}

fn call_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn leaving_a_call_releases_every_frame_transformer() {
    let _alone = alone();
    let rt = call_runtime();
    let (call, _bob, _host) = seat_alice_with_bob(&rt);
    assert!(live_transformers() > 0, "the call holds its transformers");
    rt.block_on(call.leave());
    if let Err(live) = every_transformer_released() {
        panic!("{live} frame transformers still alive 5 s after the leave");
    }
}

/// Task 12, Review Focus 3: a moderator's server mute removes the microphone's publish grant, and the SFU unpublishes the
/// track; a regrant alone brings nothing back (TestAGrantChangeTakesEffectWithoutAReconnect: it needs a new publish). The
/// call publishes the microphone again, and the remote hears 440 Hz again within 5 s. Only the call's audio edges are
/// read (a stream going quiet, a stream turning audible), never the audio.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_revoked_and_restored_microphone_is_published_again() {
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, host) =
        seat_alice_with_bob_sending(&rt, dilla_media::RoomCloses::default(), Some(440.0));
    let room = hex(&CALL);
    // Alice's device: the one Bob hears.
    let heard_by = Instant::now() + Duration::from_secs(20);
    let a_dev = loop {
        if let Some(dev) = bob.stats()["peaks"]
            .as_object()
            .and_then(|o| o.keys().next().cloned())
        {
            break dev;
        }
        assert!(Instant::now() < heard_by, "Bob never heard a device");
        std::thread::sleep(Duration::from_millis(100));
    };
    support::live::hears(&mut bob, &a_dev, 440.0, Duration::from_secs(20));
    let permission =
        |speak: bool| support::live::set_permission(&host.control, &room, &a_dev, speak);

    // The revoke: the SFU unpublishes the microphone, and Bob's stream from Alice ends quiet.
    permission(false);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        bob.send("edges");
        let edges = bob.next("edges", Duration::from_secs(5));
        if edges["heard"]
            .as_array()
            .and_then(|h| h.last())
            .is_some_and(|e| e["audible"] == false)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the revoked microphone never went quiet at Bob"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // The regrant and the new publish: Bob hears a new audible stream from Alice's device.
    bob.send("listen");
    bob.next("listening", Duration::from_secs(5));
    permission(true);
    rt.block_on(call.republish_microphone())
        .expect("the microphone is published again");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        bob.send("edges");
        let edges = bob.next("edges", Duration::from_secs(5));
        if edges["edges"].as_array().is_some_and(|all| {
            all.iter()
                .any(|e| e["device"] == a_dev.as_str() && e["audible"] == true)
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Bob never heard Alice's microphone again within 5 s"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    rt.block_on(call.leave());
}

/// A mute made while the call publishes its microphone again (a lifted server mute, refused until the grant is back) takes
/// effect at once and is on the new track: Bob hears nothing of Alice until she unmutes, and then he does. Only the
/// call's audio edges are read, never the audio.
///
/// The publish this mute lands in is mostly the one the SFU never answers (it was sent before the grant), and a second
/// republish publishes a track muted from the start. On a loaded machine the first one's request reaches the SFU after
/// the grant and is answered: that track was published unmuted, the mute reaches it as it is attached, and the unmute
/// follows a few milliseconds later. Those two used to reach the SFU in either order, and in the wrong one the SFU kept
/// the track muted, so Bob never heard Alice again (PR #341's CI; 1 in 7 such runs under load). The SDK now tells the
/// SFU in order (core/vendor/README.md, "livekit 0.11.0", the third change), and
/// `quick_presses_leave_the_sfu_where_the_switch_ends` pins that.
///
/// What it cannot show: a sound before Bob's record starts over that has ended by then, and a track left open behind the
/// feeder's silence. The unit tests in src/room/switch_tests.rs cover a mute inside the publish and the open track.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_mute_during_a_pending_republish_is_on_the_new_track() {
    use std::future::{Future, poll_fn};
    use std::task::Poll;
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, host) =
        seat_alice_with_bob_sending(&rt, dilla_media::RoomCloses::default(), Some(440.0));
    let a_dev = call.identity();
    support::live::hears(&mut bob, &a_dev, 440.0, Duration::from_secs(20));
    let permission =
        |speak: bool| support::live::set_permission(&host.control, &hex(&CALL), &a_dev, speak);
    permission(false);
    edges_until(&mut bob, "the revoked microphone goes quiet", |edges| {
        edges["heard"]
            .as_array()
            .and_then(|h| h.last())
            .is_some_and(|e| e["audible"] == false)
    });

    rt.block_on(async {
        let mut republish = std::pin::pin!(call.republish_microphone());
        let mut pending =
            async || poll_fn(|cx| Poll::Ready(republish.as_mut().poll(cx).is_pending())).await;
        assert!(pending().await, "no grant: the republish waits");
        call.set_muted(true);
        assert!(call.is_muted());
        assert!(pending().await, "muted while the republish still waits");
        permission(true);
        // The SFU does not answer a publish without the grant, so this republish may give up; one made with the grant
        // is answered.
        if republish.await.is_err() {
            call.republish_microphone()
                .await
                .expect("the microphone is published again");
        }
    });
    assert!(call.is_muted());

    // Bob's record starts over: a stream audible now would start it with an edge at this moment, before the unmute.
    bob.send("listen");
    bob.next("listening", Duration::from_secs(5));
    let unmuted = wall_ms();
    {
        let _in = rt.enter();
        call.set_muted(false);
    }
    let from_alice = |edges: &serde_json::Value| -> Vec<f64> {
        edges["edges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["device"] == a_dev.as_str() && e["audible"] == true)
            .map(|e| e["t"].as_f64().expect("a time"))
            .collect()
    };
    let edges = edges_until(&mut bob, "Bob hears Alice again", |e| {
        !from_alice(e).is_empty()
    });
    let early = from_alice(&edges).iter().filter(|t| **t < unmuted).count();
    assert_eq!(early, 0, "heard before the unmute");
    rt.block_on(call.leave());
}

/// Quick presses reach the SFU in the order they were made: after a burst of mutes and unmutes that ends unmuted, Bob
/// hears Alice, and after one that ends muted he hears nothing. Only the call's audio edges are read, never the audio.
///
/// Each press tells the SFU in a task the SDK spawns. livekit 0.11 sent each task's own value, so two presses a moment
/// apart could arrive in the other order and leave the SFU muted behind an unmuted track: it then forwards nothing, and
/// Bob hears nothing until the next press. On the SDK as published a round ending unmuted failed about 1 in 7 times here
/// (3 of 4 runs of 10 such rounds failed), so 20 of them fail it almost always. The patch (core/vendor/README.md,
/// "livekit 0.11.0") sends in turn, each the mute as it is then.
///
/// The rounds ending muted hold the client's side: a muted track is disabled and its feeder sends nothing, so Bob hears
/// nothing whatever the SFU was told. The SFU's own mute (what the others are shown) is read by no test here.
///
/// The waits are for an absence: a late mute at the SFU sends nothing to wait on. One 500 ms for whatever was told to
/// land and Alice's stream to go quiet at Bob if it did (an unmute was heard 50 to 130 ms after the press in these runs,
/// under load too), and one 300 ms after the record starts over, in which a stream the SFU stopped would turn quiet.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn quick_presses_leave_the_sfu_where_the_switch_ends() {
    // Even rounds end unmuted, odd rounds muted.
    const ROUNDS: usize = 40;
    const PRESSES: usize = 20;
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host) =
        seat_alice_with_bob_sending(&rt, dilla_media::RoomCloses::default(), Some(440.0));
    let a_dev = call.identity();
    support::live::hears(&mut bob, &a_dev, 440.0, Duration::from_secs(20));
    let alice_audible = |edges: &serde_json::Value| -> Option<bool> {
        edges["edges"]
            .as_array()?
            .iter()
            .rev()
            .find(|e| e["device"] == a_dev.as_str())
            .map(|e| e["audible"] == true)
    };
    for round in 0..ROUNDS {
        {
            let _in = rt.enter();
            let ends_muted = round % 2 == 1;
            for _ in 0..PRESSES {
                call.set_muted(!ends_muted);
                call.set_muted(ends_muted);
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        // The record starts with an audible edge for each stream audible now.
        bob.send("listen");
        bob.next("listening", Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(300));
        bob.send("edges");
        let edges = bob.next("edges", Duration::from_secs(5));
        if round % 2 == 1 {
            assert_ne!(
                alice_audible(&edges),
                Some(true),
                "round {round}: Bob hears Alice after presses that ended muted"
            );
        } else {
            assert_eq!(
                alice_audible(&edges),
                Some(true),
                "round {round}: Bob does not hear Alice after presses that ended unmuted"
            );
        }
    }
    rt.block_on(call.leave());
}

/// Bob's audio edges (`edges`) once `done` says so, asked for every 100 ms for at most 5 s.
fn edges_until(
    bob: &mut support::live::Peer,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        bob.send("edges");
        let edges = bob.next("edges", Duration::from_secs(5));
        if done(&edges) {
            return edges;
        }
        assert!(Instant::now() < deadline, "not within 5 s: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A call left while its publisher renegotiates (a camera published just now: its offer goes out, and the room closes
/// before the answer is in) releases every frame transformer as a settled call's leave does. dillad's SFU asks for fast
/// publish, and livekit 0.11's fast-publish negotiation waited up to 10 s for an answer a closed room never gets, holding
/// the closed session and both its PeerConnections (core/vendor/README.md, "livekit 0.11.0"). The desktop's dock leave
/// met it on CI: its leave landed on the microphone's renegotiation.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn leaving_while_the_publisher_renegotiates_releases_every_frame_transformer() {
    let _alone = alone();
    let rt = call_runtime();
    let (call, _bob, _host) = seat_alice_with_bob(&rt);
    rt.block_on(async {
        call.publish_video(Box::new(dilla_media::TestPattern::new(
            dilla_media::ShareKind::Camera,
            320,
            240,
            15,
        )))
        .await
        .expect("the camera is published");
        call.leave().await;
    });
    if let Err(live) = every_transformer_released() {
        panic!(
            "{live} frame transformers still alive 5 s after a leave during the publisher's renegotiation"
        );
    }
}

/// The voice in tests/data/speech.wav (a person saying "Front Center", 48 kHz mono 16-bit; its licence beside it), as
/// 10 ms frames.
fn speech_frames() -> Vec<Vec<i16>> {
    let wav = include_bytes!("data/speech.wav");
    assert_eq!(&wav[36..40], b"data", "a plain 44-byte WAV header");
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

/// gpui13 Task 7 (Jonas, live on 2026-12-05: "we hear noise from the keyboards without the other person lighting up as
/// sending. We shouldnt send all the time"), and before it Task 7 of the live bugs ("Why send at all?"): with Settings ->
/// Voice's defaults (voice activity, the automatic line, 100 %, Lightweight: `call_options(VoiceValues::default())`)
/// typing in a quiet room is not sent, though each key click is far over the level line and they come faster than its
/// hold. Only a voice opens the microphone, as RNNoise's voice probability did in the web client. The silence leaves
/// as the Opus encoder's DTX: zero-byte frames, which carry no packet, and its sealed comfort-noise frames (Chromium's
/// DTX measured 4.7 a second, docs/spikes/2026-10-opus-sdp.md), which Bob decodes to nothing audible. Then a real voice
/// is sent and Bob hears it, with no frame refused. Counters and levels only, never audio.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_closed_gate_sends_no_audio_and_speech_resumes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let _serial = serial();
    let rt = call_runtime();
    let speaking = Arc::new(AtomicBool::new(false));
    let (count_tx, mut count) = tokio::sync::watch::channel(0usize);
    let speech = speech_frames();
    let source = {
        let speaking = speaking.clone();
        let mut seed = 0x9e37_79b9u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let mut spoken = 0usize;
        move |n: usize| {
            count_tx.send_replace(n);
            if speaking.load(Ordering::SeqCst) {
                let frame = speech[spoken % speech.len()].clone();
                spoken += 1;
                return frame;
            }
            // The room: white noise at -60 dBFS RMS.
            let room = 10f32.powf(-60.0 / 20.0) * 3f32.sqrt() * 32767.0;
            let mut frame: Vec<f32> = (0..FRAME_SAMPLES).map(|_| next() * room).collect();
            // Every 120 ms a key click: 2.5 ms peaking near -10 dBFS, dying away.
            if n % 12 == 5 {
                let peak = 10f32.powf(-10.0 / 20.0) * 32767.0;
                for (i, s) in frame.iter_mut().skip(144).take(120).enumerate() {
                    let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    *s += sign * (0.5 + 0.5 * next().abs()) * peak * (-(i as f32) / 40.0).exp();
                }
            }
            frame
                .into_iter()
                .map(|x| x.clamp(-32768.0, 32767.0) as i16)
                .collect()
        }
    };
    // `call_options(VoiceValues::default())`: voice activity on the automatic line at 100 %, Lightweight noise.
    let defaults = dilla_media::gate::InputConfig {
        gain: 1.0,
        gate: dilla_media::gate::SensitivityConfig::default(),
    };
    let (call, mut bob, _host) = seat_alice_with_bob_from(
        &rt,
        dilla_media::RoomCloses::default(),
        defaults,
        NoiseMode::Standard,
        source,
    );
    let a_dev = call.identity();
    // Waits until Alice's microphone has given `frames` more frames (10 ms each, at its own pace).
    let mut wait = |frames: usize| {
        let at = *count.borrow() + frames;
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), count.wait_for(|n| *n >= at))
                .await
                .expect("the microphone gives frames")
                .expect("the microphone runs");
        });
    };
    let sealed = |call: &dilla_media::Call| call.stats().encrypted.values().sum::<u64>();
    let received = |bob: &mut support::live::Peer| {
        let s = bob.stats();
        s["media"]["opened"].as_object().map_or(0, |o| {
            o.values()
                .filter_map(serde_json::Value::as_u64)
                .sum::<u64>()
        })
    };
    let audible = |bob: &mut support::live::Peer| {
        bob.send("edges");
        let e = bob.next("edges", Duration::from_secs(5));
        e["edges"].as_array().map_or(0, |a| {
            a.iter()
                .filter(|e| e["device"] == a_dev.as_str() && e["audible"] == true)
                .count()
        })
    };

    // The room measured and the encoder settled; then 3 s of typing.
    wait(100);
    bob.send("listen");
    bob.next("listening", Duration::from_secs(5));
    let (before, empty_before) = (sealed(&call), call.stats().empty_send);
    let opened_before = received(&mut bob);
    wait(300);
    let typed = sealed(&call) - before;
    let empty = call.stats().empty_send - empty_before;
    let opened = received(&mut bob) - opened_before;
    let heard_typing = audible(&mut bob);
    eprintln!(
        "typing, 3 s: Alice sealed {typed} and sent {empty} zero-byte frames; Bob opened {opened}, {heard_typing} audible"
    );
    // Every frame is DTX: a zero-byte frame (no packet: Bob never sees it) or a comfort-noise frame, which Bob decodes
    // to nothing audible. At most 10 comfort-noise frames a second, so at least 80 % of the 150 Opus frames carry no
    // packet at all.
    assert!(
        typed <= 30,
        "{typed} audio frames sealed in 3 s of typing: more than DTX's comfort noise"
    );
    assert!(empty >= 120, "{empty} zero-byte frames in 3 s of typing");
    assert!(
        opened <= 30,
        "Bob received {opened} frames in 3 s of typing"
    );
    assert_eq!(heard_typing, 0, "Bob decoded typing with content");

    // A voice: sent, and Bob hears it with no frame refused.
    speaking.store(true, Ordering::SeqCst);
    let before = sealed(&call);
    wait(300);
    let spoken = sealed(&call) - before;
    eprintln!("speech, 3 s: Alice sealed {spoken}");
    assert!(spoken >= 45, "{spoken} audio frames sent in 3 s of speech");
    assert!(audible(&mut bob) > 0, "Bob heard no voice");
    let stats = bob.stats();
    assert_eq!(
        support::live::failed(&stats),
        0,
        "Bob refused a frame: {stats}"
    );
    rt.block_on(call.leave());
}

/// The own tile's self-view (session.ts `localCamera` / `localScreen`): while a share is published, `local_videos` holds
/// its newest frame at the size it is sent; once it is unpublished, nothing. Sizes and counters only, never pixels.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn the_local_tap_yields_the_sent_frames_while_publishing_and_none_after() {
    let _serial = serial();
    let rt = call_runtime();
    let (call, _bob, _host) = seat_alice_with_bob(&rt);
    let mut local = call.local_videos();
    rt.block_on(async {
        call.publish_video(Box::new(dilla_media::TestPattern::new(
            dilla_media::ShareKind::Camera,
            320,
            240,
            15,
        )))
        .await
        .expect("the camera is published");
        let shown = tokio::time::timeout(
            Duration::from_secs(10),
            local.wait_for(|v| v.contains_key(&dilla_media::ShareKind::Camera)),
        )
        .await
        .expect("a self-view frame within 10 s")
        .expect("the call is live")
        .get(&dilla_media::ShareKind::Camera)
        .map(|f| (f.width, f.height, f.bgra.len(), f.frames));
        let (w, h, len, frames) = shown.expect("the camera's frame");
        assert_eq!((w, h, len), (320, 240, 320 * 240 * 4), "the sent size");
        assert!(frames >= 1);
        assert!(
            !local.borrow().contains_key(&dilla_media::ShareKind::Screen),
            "no screen is sent"
        );
        call.unpublish_video(dilla_media::ShareKind::Camera).await;
        assert!(
            local.borrow().is_empty(),
            "nothing after the camera is unpublished"
        );
        // A feeder that was mid-frame leaves nothing behind either.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(local.borrow().is_empty());
        call.leave().await;
    });
}

/// A camera ends at the press of its stop, with nobody unpublishing it: the viewer's picture of it goes, also when the
/// press lands in its publish. The call's owner is told of no end, and the camera started after the stop is untouched.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_stopped_camera_ends_itself_and_the_next_one_stays() {
    use dilla_media::stop::{Stoppable, Stops, Stream};
    const CAMERA: dilla_media::ShareKind = dilla_media::ShareKind::Camera;
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host) = seat_alice_with_bob(&rt);
    let mut ended = call.shares_ended().expect("taken once");
    let stops = Stops::default();
    let camera = || {
        let pattern = dilla_media::TestPattern::new(CAMERA, 320, 240, 15);
        let ticket = stops.ticket(Stream::Camera);
        Box::new(Stoppable::new(Box::new(pattern), ticket, rt.handle()))
    };
    let mut bob_sees = |on: bool| sees_camera(&mut bob, on);

    rt.block_on(call.publish_video(camera())).expect("it is up");
    bob_sees(true);
    stops.press(Stream::Camera);
    bob_sees(false);
    assert_eq!(call.share_frames(CAMERA), None);

    let during = rt.block_on(async {
        // The publish has asked the SFU for its track when the press comes.
        tokio::join!(call.publish_video(camera()), async {
            stops.press(Stream::Camera);
        })
        .0
    });
    assert!(matches!(during, Err(dilla_media::MediaError::Closed)));
    assert_eq!(call.share_frames(CAMERA), None);
    assert!(ended.try_recv().is_err(), "a stop is no end of its own");

    rt.block_on(call.publish_video(camera())).expect("it is up");
    bob_sees(true);
    assert!(call.share_frames(CAMERA).is_some());
    rt.block_on(call.leave());
}

/// Until Bob sees a camera (`on`), or none, for at most 20 s.
fn sees_camera(bob: &mut support::live::Peer, on: bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        bob.send("videos");
        let v = bob.next("videos", Duration::from_secs(5));
        let frames = v["videos"].as_object().is_some_and(|m| {
            m.iter()
                .any(|(k, f)| k.ends_with(":Camera") && f["frames"].as_u64() > Some(3))
        });
        if frames == on {
            return;
        }
        assert!(Instant::now() < deadline, "the camera at Bob: not {on}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// After a full reconnect the SDK has published the camera again under a new id. However it is stopped then, it goes at
/// Bob: by its press, by its owner, as the call is just publishing it again, and for a new quality, which leaves one.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_camera_stopped_after_a_full_reconnect_goes_at_the_others() {
    use dilla_media::stop::{Stoppable, Stops, Stream};
    const CAMERA: dilla_media::ShareKind = dilla_media::ShareKind::Camera;
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host) = seat_alice_with_bob(&rt);
    let stops = Stops::default();
    let start = || {
        let pattern = dilla_media::TestPattern::new(CAMERA, 320, 240, 15);
        let ticket = stops.ticket(Stream::Camera);
        let camera = Stoppable::new(Box::new(pattern), ticket, rt.handle());
        rt.block_on(call.publish_video(Box::new(camera)))
            .expect("it is up");
    };
    let reconnect = |unpublish: bool| {
        let meanwhile = async {
            if unpublish {
                call.unpublish_video(CAMERA).await;
            }
        };
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), call.reconnect_fully(meanwhile))
                .await
                .expect("connected again within 30 s")
                .expect("the call goes on");
        });
    };

    start();
    sees_camera(&mut bob, true);
    reconnect(false);
    sees_camera(&mut bob, true);
    stops.press(Stream::Camera);
    sees_camera(&mut bob, false);

    start();
    sees_camera(&mut bob, true);
    reconnect(false);
    rt.block_on(call.configure_video(CAMERA, dilla_media::ShareOptions::default()))
        .expect("the new quality");
    sees_camera(&mut bob, true);
    rt.block_on(call.unpublish_video(CAMERA));
    sees_camera(&mut bob, false);

    start();
    sees_camera(&mut bob, true);
    reconnect(true);
    sees_camera(&mut bob, false);
    // Bob lists no stream before its first picture, and this one has none: what the room lists tells.
    let deadline = Instant::now() + Duration::from_secs(20);
    while call.published_videos() > 0 {
        assert!(Instant::now() < deadline, "published again, and it stays");
        std::thread::sleep(Duration::from_millis(50));
    }
    rt.block_on(call.leave());
}

/// Jonas 2026-11-29 (macOS, Retina/5K at the `source` quality): a screen over 4K was sent at its own size, and every
/// viewer dropped it (`read_video`'s 4K cap). It is sent within 4K, keeping its aspect, so bob receives a 3456x2234
/// screen at 3342x2160. Sizes and counters only, never pixels.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_share_over_4k_reaches_a_viewer_within_4k() {
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host) = seat_alice_with_bob(&rt);
    rt.block_on(async {
        call.publish_video_with(
            Box::new(dilla_media::TestPattern::new(
                dilla_media::ShareKind::Screen,
                3456,
                2234,
                15,
            )),
            dilla_media::ShareOptions {
                resolution: dilla_media::ShareResolution::Source,
                fps: 15,
            },
        )
        .await
        .expect("the screen is published");
    });
    // A screen share is simulcast (a lower layer of at most 720p beside the top one), and the SFU may start a viewer on
    // the lower layer while its bandwidth estimate ramps up (seen on loaded CI runners: 1113x720 first). So wait for the
    // top layer, and check that no frame on the way is ever over 4K.
    let deadline = Instant::now() + Duration::from_secs(30);
    let size = loop {
        bob.send("videos");
        let v = bob.next("videos", Duration::from_secs(5));
        let screen = v["videos"].as_object().and_then(|m| {
            m.iter()
                .find(|(k, _)| k.ends_with(":Screen"))
                .map(|(_, f)| f.clone())
        });
        if let Some(f) = screen.filter(|f| f["frames"].as_u64().is_some_and(|n| n >= 1)) {
            let seen = (f["width"].as_u64(), f["height"].as_u64());
            let h = seen.1.unwrap_or(0);
            assert!(h <= 2160, "no frame over 4K tall: {seen:?}");
            if h == 2160 {
                break seen;
            }
        }
        assert!(
            Instant::now() < deadline,
            "bob never received alice's screen at 4K: {v}"
        );
        std::thread::sleep(Duration::from_millis(250));
    };
    // Sent at 3342x2160 (`fit`); libwebrtc's VP8 path may align the width to 4, so bob decodes 3340 or 3342 wide: a
    // 4K-tall picture with the source's aspect either way (a frame over 4K would never arrive).
    let (w, h) = (size.0.unwrap_or(0), size.1.unwrap_or(0));
    assert_eq!(h, 2160, "bob receives it 4K tall: {w}x{h}");
    assert!(
        (3340..=3342).contains(&w),
        "the source's aspect kept: {w}x{h}"
    );
    rt.block_on(call.leave());
}

#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_dropped_call_releases_every_frame_transformer() {
    let _alone = alone();
    let rt = call_runtime();
    let (call, _bob, _host) = seat_alice_with_bob(&rt);
    assert!(live_transformers() > 0, "the call holds its transformers");
    {
        // Dropped inside the runtime, as the desktop drops a call it never left.
        let _on = rt.enter();
        drop(call);
    }
    if let Err(live) = every_transformer_released() {
        panic!("{live} frame transformers still alive 5 s after the drop");
    }
}

/// A call dropped on a runtime that then shuts down, as a dropped desktop session's runtime does (its join cancelled
/// after the room connected): the drop hands the room's close to the runtime, and the shutdown would cancel it. A
/// runtime that awaits its `dilla_media::RoomCloses` before it shuts down leaves no PeerConnection behind.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn a_call_dropped_before_its_runtime_shuts_down_still_closes_its_room() {
    let _alone = alone();
    // A current-thread runtime runs nothing between its `block_on`s: the drop's close cannot have started before the
    // shutdown unless something awaits it (on a multi-thread runtime a worker usually starts it at once, which hid
    // the leak).
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let closes = dilla_media::RoomCloses::default();
    let (call, _bob, _host) = seat_alice_with_bob_closing(&rt, closes.clone());
    assert!(live_transformers() > 0, "the call holds its transformers");
    {
        let _on = rt.enter();
        drop(call);
    }
    let closed =
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), closes.closed()).await });
    assert!(
        closed.is_ok(),
        "the dropped call's room did not close within 5 s"
    );
    // At once: nothing that runs on the runtime is waited for.
    rt.shutdown_timeout(Duration::ZERO);
    if let Err(live) = every_transformer_released() {
        panic!("{live} frame transformers still alive 5 s after the runtime shut down");
    }
}

/// Two runtimes (two desktop windows' media sessions), each with a dropped call whose room close it was handed. Each
/// awaits only its own closes: B's wait does not take A's close (A's room would then never close: A's wait would find
/// nothing and its shutdown would cancel the close), and does not wait on A's runtime either. B first, then A; both
/// shut down; no PeerConnection is left.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn two_runtimes_each_await_only_their_own_dropped_calls_rooms() {
    let _alone = alone();
    let current = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    };
    let (rt_a, rt_b) = (current(), current());
    let (closes_a, closes_b) = (
        dilla_media::RoomCloses::default(),
        dilla_media::RoomCloses::default(),
    );
    // One call per process at a time (the frame hook's router): A's is dropped before B's joins.
    let (call_a, _bob_a, _host_a) = seat_alice_with_bob_closing(&rt_a, closes_a.clone());
    {
        let _on = rt_a.enter();
        drop(call_a);
    }
    let (call_b, _bob_b, _host_b) = seat_alice_with_bob_closing(&rt_b, closes_b.clone());
    {
        let _on = rt_b.enter();
        drop(call_b);
    }
    let within = Duration::from_secs(10);
    assert!(
        rt_b.block_on(async { tokio::time::timeout(within, closes_b.closed()).await })
            .is_ok(),
        "B's dropped call's room did not close within {within:?}"
    );
    assert!(
        rt_a.block_on(async { tokio::time::timeout(within, closes_a.closed()).await })
            .is_ok(),
        "A's dropped call's room did not close within {within:?}"
    );
    rt_b.shutdown_timeout(Duration::ZERO);
    rt_a.shutdown_timeout(Duration::ZERO);
    if let Err(live) = every_transformer_released() {
        panic!("{live} frame transformers still alive 5 s after both runtimes shut down");
    }
}

// ---- The speaking ring follows the audio played (after-reset batch, Task 2) ----
//
// Jonas, 2026-12-20: "people are sending audio without being lit up with a green ring, this cannot happen." Alice is
// the listener here, a `Call` in this process that plays through a clocked speaker (one 10 ms pull every 10 ms, as a
// device does); Bob is a `call-peer` playing a script through an open gate. Counters, levels and times only, never
// audio or who speaks.

/// An audio host whose speaker pulls 10 ms every 10 ms on a thread of its own, on an absolute schedule (so it neither
/// drifts behind the decoder nor runs ahead of it), and plays the samples nowhere. No microphone.
struct Clocked;

/// A clocked speaker's stream: its thread stops when it is dropped.
struct Pulling(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl dilla_media::devices::Running for Pulling {}

impl Drop for Pulling {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl dilla_media::devices::AudioHost for Clocked {
    fn list(&self) -> dilla_media::devices::DeviceList {
        dilla_media::devices::DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::InputSink,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        mut source: dilla_media::devices::OutputSource,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut out = [0i16; FRAME_SAMPLES];
            let mut n = 0u32;
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
                source(&mut out);
                n += 1;
                let next = start + Duration::from_millis(10) * n;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        Ok(Box::new(Pulling(stop)))
    }
}

/// Seats Alice, listening through a [`Clocked`] speaker, with Bob playing `--script <script>`; waits until Bob's device
/// is verified (it has a level).
fn seat_listener_with_scripted_bob(
    rt: &tokio::runtime::Runtime,
    script: &str,
) -> (
    dilla_media::Call,
    support::live::Peer,
    support::live::Host,
    String,
) {
    let host = support::live::start_host();
    let (_group, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = support::live::token(&host.control, &room, &a_dev);
    let (_, b_token) = support::live::token(&host.control, &room, &b_dev);
    let mut bob_peer = support::live::Peer::start_with(&url, &b_token, &["--script", script]);
    bob_peer.epoch(&support::live::bob_epoch(&bob));
    let feed = EpochFeed::new();
    feed.publish(alice_epoch(&alice));
    let call = rt
        .block_on(dilla_media::Call::join_on(
            dilla_media::LiveKitToken {
                url,
                token: zeroize::Zeroizing::new(a_token),
                ice_servers: Vec::new(),
            },
            feed as std::sync::Arc<dyn EpochKeys>,
            dilla_media::CallOptions {
                mic: dilla_media::Mic::None,
                playout: true,
                key_timeout: Duration::from_secs(30),
                ..dilla_media::CallOptions::default()
            },
            std::sync::Arc::new(Clocked),
        ))
        .expect("Alice joins");
    bob_peer.next("connected", Duration::from_secs(30));
    let mut levels = call.remote_audio_levels();
    rt.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(30),
            levels.wait_for(|l| l.contains_key(&b_dev)),
        )
        .await
        .expect("Alice hears Bob within 30 s")
        .expect("the call is live");
    });
    (call, bob_peer, host, b_dev)
}

/// The wall clock in Unix milliseconds, as `AudioEdge::at_ms` stamps a decoded frame.
fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Records each change of `device`'s ring in `call.remote_speaking()` as (Unix ms, lit), from now on.
fn record_ring(
    rt: &tokio::runtime::Runtime,
    call: &dilla_media::Call,
    device: &str,
) -> std::sync::Arc<Mutex<Vec<(f64, bool)>>> {
    let changes = std::sync::Arc::new(Mutex::new(Vec::new()));
    let mut rings = call.remote_speaking();
    let (device, out) = (device.to_owned(), changes.clone());
    rt.spawn(async move {
        let mut lit = rings.borrow_and_update().contains(&device);
        out.lock().unwrap().push((wall_ms(), lit));
        while rings.changed().await.is_ok() {
            let now = rings.borrow_and_update().contains(&device);
            if now != lit {
                lit = now;
                out.lock().unwrap().push((wall_ms(), lit));
            }
        }
    });
    changes
}

/// Bob's next script part named `part` that started after `after` (Unix ms; the parts he played before are passed
/// over); answers when it started.
fn next_part(bob: &mut support::live::Peer, part: &str, after: f64) -> f64 {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let e = bob.next("part", deadline.saturating_duration_since(Instant::now()));
        let t = e["t"].as_f64().expect("a time");
        if e["part"] == part && t > after {
            return t;
        }
    }
}

/// How late a ring may light after its frame left the decoder: the frame waits in the speaker's queue for the next
/// 10 ms pull, and the ring reads what was played every 5 ms; 20 ms covers both.
const RING_LAG_MS: f64 = 20.0;

/// Test 9 (the maintainer's rule): every frame Alice decodes from Bob's microphone at or over `RING_RMS` (the
/// ring-line edges, `Call::remote_ring_edges`) lights Bob's ring within `RING_LAG_MS`, and the ring stays lit at least
/// `RING_HOLD_MS` after it: a voice, a 150 ms burst, steady -45 dBFS noise and the voice turned down to a -48 dBFS
/// loudest frame (under `AUDIBLE_RMS`, partly over the ring's line) sent through an open gate, one whole script round.
/// The faint part is a voice, not steady noise: the microphone's Opus DTX took -55 dBFS white noise for silence and, on
/// about half the runs (as the 20 ms packets fell on the script), sent none of it, so no frame of it reached the line.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn every_audible_edge_lights_the_ring() {
    use dilla_media::speaking::RING_HOLD_MS;
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host, b_dev) = seat_listener_with_scripted_bob(&rt, "ring");
    // One whole round, from a speech part to the next.
    let start = next_part(&mut bob, "speech", wall_ms());
    call.clear_audio_edges();
    let ring = record_ring(&rt, &call, &b_dev);
    let parts: Vec<f64> = ["burst", "noise", "faint", "speech"]
        .iter()
        .map(|p| next_part(&mut bob, p, start))
        .collect();
    // The last hold ends before the edges are read.
    std::thread::sleep(Duration::from_millis(RING_HOLD_MS as u64 + 200));
    let edges: Vec<f64> = call
        .remote_ring_edges()
        .into_iter()
        .filter(|e| e.device == b_dev && e.audible)
        .map(|e| e.at_ms)
        .collect();
    let ring = ring.lock().unwrap().clone();
    // The ring's lit intervals, the last one open-ended while it is still lit.
    let mut lit: Vec<(f64, f64)> = Vec::new();
    for (at, on) in &ring {
        if *on {
            lit.push((*at, f64::INFINITY));
        } else if let Some(last) = lit.last_mut() {
            last.1 = *at;
        }
    }
    eprintln!(
        "{} edges over the ring's line, {} ring intervals over one round",
        edges.len(),
        lit.len()
    );
    for (name, window) in [
        ("the burst", &parts[0..2]),
        ("the -45 dBFS noise", &parts[1..3]),
        ("the faint voice", &parts[2..4]),
    ] {
        assert!(
            edges.iter().any(|t| *t >= window[0] && *t < window[1]),
            "{name} never reached the ring's line"
        );
    }
    let mut worst = 0.0f64;
    for t in &edges {
        let Some((on, off)) = lit
            .iter()
            .find(|(on, off)| *on <= t + RING_LAG_MS && *off > *t)
        else {
            panic!(
                "a frame over the ring's line at {t} ms lit no ring within {RING_LAG_MS} ms: {lit:?}"
            );
        };
        worst = worst.max(on - t);
        assert!(
            *off >= t + RING_HOLD_MS,
            "the ring lit by the frame at {t} ms went dark after {} ms",
            off - t
        );
    }
    eprintln!("the latest ring lit {worst:.1} ms after its frame left the decoder");
    rt.block_on(call.leave());
}

/// Test 10 (review focus 2: no ring stuck on): a closed gate sends exact zeros, which DTX turns into no packets and
/// sealed comfort-noise frames. Everything Alice decodes over 2 s of Bob's silence, after his voice, stays under
/// `RING_RMS` (comfort noise and concealment included), and his ring goes dark within its hold and stays dark.
#[test]
#[ignore = "needs dillad with its SFU: target/dilla-testhost and the wasi core"]
fn dtx_silence_decodes_under_ring_rms() {
    use dilla_media::speaking::{RING_HOLD_MS, RING_RMS};
    let _serial = serial();
    let rt = call_runtime();
    let (call, mut bob, _host, b_dev) = seat_listener_with_scripted_bob(&rt, "dtx");
    let spoken = next_part(&mut bob, "speech", wall_ms());
    let mut rings = call.remote_speaking();
    rt.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(5),
            rings.wait_for(|s| s.contains(&b_dev)),
        )
        .await
        .expect("Bob's voice lights his ring")
        .expect("the call is live");
    });
    let silence = next_part(&mut bob, "silence", spoken);
    rt.block_on(async {
        tokio::time::timeout(
            Duration::from_millis(RING_HOLD_MS as u64 + 700),
            rings.wait_for(|s| !s.contains(&b_dev)),
        )
        .await
        .expect("Bob's ring goes dark once his voice stops")
        .expect("the call is live");
    });
    let ring = record_ring(&rt, &call, &b_dev);
    let mut loudest = 0.0f32;
    // Two 1 s tails of what Alice decoded: 0.3 s to 1.3 s and 1.3 s to 2.3 s into the silence.
    for at in [1300.0, 2300.0] {
        std::thread::sleep(Duration::from_secs_f64(
            ((silence + at - wall_ms()) / 1000.0).max(0.0),
        ));
        let tail = call.remote_audio_tail(&b_dev).expect("Bob is verified");
        for frame in tail.as_chunks::<FRAME_SAMPLES>().0 {
            loudest = loudest.max(dilla_media::room::frame_rms(frame));
        }
    }
    eprintln!(
        "the loudest 10 ms decoded in 2 s of silence: {:.1} dBFS",
        20.0 * f64::from(loudest.max(1e-9)).log10()
    );
    assert!(
        loudest < RING_RMS,
        "comfort noise or concealment at {loudest} reaches the ring's line"
    );
    let ring = ring.lock().unwrap().clone();
    assert!(
        ring.iter().all(|(_, on)| !on),
        "Bob's ring lit in his silence: {ring:?}"
    );
    rt.block_on(call.leave());
}
