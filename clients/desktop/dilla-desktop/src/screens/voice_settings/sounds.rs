//! The call sounds, played through dilla-media's `Speaker` (Task 19). The join, leave, share-start and camera-start
//! cues come in sets (seasonal sounds spec S1, S2, S4): `assets/sounds/sets/<set>/<cue>.wav`, the `default` set and one
//! per holiday theme, resolved at each play from the active date ([`play`] asks
//! `voice_settings::seasonal::current_set`). Share-off and camera-off keep their own files (`share-off.wav`,
//! `camera-off.wav`) whatever the set. The ring is synthesised (packages/web/src/call/sounds.ts `Sounds`). The
//! instance's state observer (`ring::effects::watch_instance`) plays the cues (`screens::voice::cues` decides them) and
//! the ring. Whether a sound may play at all (the settings, deafened, one's own join or leave, busy or quiet rings, Do
//! Not Disturb) is the caller's decision, as on the web (screens/voice/useSounds.tsx): this module only plays.
//!
//! Provenance: the set files are the sound handover's WAVs, converted to mono at import (S1: their two channels were
//! identical, so the left one is kept losslessly) as 16-bit PCM at 48 kHz, as the speaker takes them. Every file is
//! embedded, so a missing one fails the build, and a test decodes all of them. Each is decoded once per (set, cue), at
//! its first play, and played at [`SET_GAIN`] (0.8 of the file, Jonas 2026-12-19); share-off and camera-off play as
//! authored. A seasonal file that does not decode plays the same cue from the default
//! set ([`fallback`], S5); a default file that does not decode plays nothing. The ring is a few triangle tones under
//! 300 ms, shaped by a 5 ms attack and release so none clicks: [`RING`] and [`PEAK`] are the table of sounds.ts and
//! [`synth_ping`] makes the samples. [`Mixer`] schedules them, over one loop slot (the About theme, spec A2: a sample-
//! accurate loop, a [`LOOP_FADE_MS`] fade on stop, one copy at most), and the [`Player`] thread feeds the speaker, which
//! it opens on the first sound and closes after a few quiet seconds. The loop is a [`SharedLoop`]: while a call runs,
//! the call's feeder takes it over into the call's own speaker mix (A4, 2026-12-20), so the call's echo canceller
//! removes it from the microphone, and gives it back at the same sample when the call ends.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dilla_media::devices::{AudioHost, DeviceId};
use dilla_media::noise::FRAME_SAMPLES;
use dilla_media::playout::{PlayoutSink, Speaker};
use gpui::App;

use crate::seasonal::calendar::Theme;

/// sounds.ts `SoundKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundKind {
    Join,
    Leave,
    /// Someone starts sharing their screen.
    ShareOn,
    /// Someone stops sharing their screen.
    ShareOff,
    /// Someone turns their camera on.
    CameraOn,
    /// Someone turns their camera off.
    CameraOff,
}

/// The sample rate the speaker takes.
pub const RATE: u32 = 48_000;

/// The cues of a share and a camera stopping, as authored. They belong to no set.
const SHARE_OFF_WAV: &[u8] = include_bytes!("../../../../assets/sounds/share-off.wav");
const CAMERA_OFF_WAV: &[u8] = include_bytes!("../../../../assets/sounds/camera-off.wav");

/// A cue every set has: its index in a set's row of [`SETS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetCue {
    VoiceJoin,
    VoiceLeave,
    ScreenshareStart,
    WebcamStart,
}

impl SoundKind {
    /// The set cue this sound plays, or `None` for share-off and camera-off, which ignore the set.
    pub fn set_cue(self) -> Option<SetCue> {
        match self {
            SoundKind::Join => Some(SetCue::VoiceJoin),
            SoundKind::Leave => Some(SetCue::VoiceLeave),
            SoundKind::ShareOn => Some(SetCue::ScreenshareStart),
            SoundKind::CameraOn => Some(SetCue::WebcamStart),
            SoundKind::ShareOff | SoundKind::CameraOff => None,
        }
    }
}

/// One set's four files, in [`SetCue`] order.
macro_rules! set {
    ($dir:literal) => {
        [
            include_bytes!(concat!(
                "../../../../assets/sounds/sets/",
                $dir,
                "/voice-join.wav"
            ))
            .as_slice(),
            include_bytes!(concat!(
                "../../../../assets/sounds/sets/",
                $dir,
                "/voice-leave.wav"
            ))
            .as_slice(),
            include_bytes!(concat!(
                "../../../../assets/sounds/sets/",
                $dir,
                "/screenshare-start.wav"
            ))
            .as_slice(),
            include_bytes!(concat!(
                "../../../../assets/sounds/sets/",
                $dir,
                "/webcam-start.wav"
            ))
            .as_slice(),
        ]
    };
}

/// Every set's files: the default first, then each theme with sounds ([`slot`] maps a set to its row).
const SETS: &[[&[u8]; 4]] = &[
    set!("default"),
    set!("new-year"),
    set!("valentines"),
    set!("april-fools"),
    set!("easter"),
    set!("valborg"),
    set!("midsommar"),
    set!("halloween"),
    set!("lucia"),
    set!("christmas"),
    set!("birthday"),
];

/// The row of [`SETS`] a set plays from. A theme without sounds plays the default.
fn slot(set: Option<Theme>) -> usize {
    match set {
        None => 0,
        Some(theme) if !theme.has_sounds() => 0,
        Some(Theme::NewYear) => 1,
        Some(Theme::Valentines) => 2,
        Some(Theme::AprilFools) => 3,
        Some(Theme::Easter) => 4,
        Some(Theme::WalpurgisNight) => 5,
        Some(Theme::Midsummer) => 6,
        Some(Theme::Halloween) => 7,
        Some(Theme::Lucia) => 8,
        Some(Theme::Christmas) => 9,
        Some(Theme::Birthday) => 10,
        Some(Theme::Winter) => 0,
    }
}

/// The decoded samples, one cell per file of [`SETS`], each filled at its first play.
static DECODED: [[OnceLock<Vec<i16>>; 4]; SETS.len()] =
    [const { [const { OnceLock::new() }; 4] }; SETS.len()];

/// The samples of a 16-bit PCM, mono, 48 kHz WAV: its `fmt ` chunk is checked and its `data` chunk read, any other
/// chunk (`LIST`) skipped. The shipped files are checked by a test, so a refusal here never reaches a run.
pub fn decode_wav(bytes: &[u8]) -> Result<Vec<i16>, &'static str> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a RIFF WAVE file");
    }
    let mut format_ok = false;
    let mut at = 12;
    while let Some(head) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = bytes
            .get(at + 8..at + 8 + size)
            .ok_or("a chunk runs past the end of the file")?;
        match &head[..4] {
            b"fmt " => {
                let field = |o: usize| body.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
                let rate = body
                    .get(4..8)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                if field(0) != Some(1) {
                    return Err("not PCM");
                }
                if field(2) != Some(1) {
                    return Err("not mono");
                }
                if rate != Some(RATE) {
                    return Err("not 48 kHz");
                }
                if field(14) != Some(16) {
                    return Err("not 16 bits");
                }
                format_ok = true;
            }
            b"data" => {
                if !format_ok {
                    return Err("data before fmt");
                }
                return Ok(body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b))
                    .collect());
            }
            _ => {}
        }
        // Chunks are padded to an even size.
        at += 8 + size + (size & 1);
    }
    Err("no data chunk")
}

/// The samples of a cue in the default set, decoded once at the first play. Own and others' joins and leaves share
/// them.
pub fn cue_samples(kind: SoundKind) -> &'static [i16] {
    cue_samples_in(kind, None)
}

/// The samples of a cue in `set` (`None`: the default set), decoded once per (set, cue) at its first play. Share-off and
/// camera-off ignore the set. A seasonal file that does not decode plays the default's, logged once (S5).
pub fn cue_samples_in(kind: SoundKind, set: Option<Theme>) -> &'static [i16] {
    let Some(cue) = kind.set_cue() else {
        static SHARE_OFF: OnceLock<Vec<i16>> = OnceLock::new();
        static CAMERA_OFF: OnceLock<Vec<i16>> = OnceLock::new();
        let (cell, wav) = match kind {
            SoundKind::CameraOff => (&CAMERA_OFF, CAMERA_OFF_WAV),
            _ => (&SHARE_OFF, SHARE_OFF_WAV),
        };
        return cell.get_or_init(|| default_or_silence(wav));
    };
    let row = slot(set);
    let wav = SETS[row][cue as usize];
    DECODED[row][cue as usize].get_or_init(|| {
        if row == 0 {
            return with_set_gain(default_or_silence(wav));
        }
        // Scaled here, before the fallback: the default's samples it falls back to are scaled already.
        let decoded = decode_wav(wav).map(with_set_gain);
        if let Err(reason) = &decoded {
            // `reason` is a compiled-in `&'static str`.
            log::warn!("dilla: a seasonal sound cannot be read ({reason}); the default plays");
        }
        fallback(decoded, cue_samples(kind))
    })
}

/// The gain of every set cue (the default's and each theme's), applied once as a file is decoded into [`DECODED`]:
/// Jonas 2026-12-19, "can we lower all new sounds by 20%? not the about sound". Share-off, camera-off, the ring and the
/// About theme keep their level.
pub const SET_GAIN: f32 = 0.8;

/// A set file's samples at [`SET_GAIN`], rounded (below 1, so nothing clips).
fn with_set_gain(samples: Vec<i16>) -> Vec<i16> {
    samples
        .into_iter()
        .map(|s| (f32::from(s) * SET_GAIN).round() as i16)
        .collect()
}

/// A default file's samples, or none (logged) if it does not decode; the asset test makes that unreachable.
fn default_or_silence(wav: &[u8]) -> Vec<i16> {
    decode_wav(wav).unwrap_or_else(|reason| {
        // `reason` is a compiled-in `&'static str`.
        log::warn!("dilla: a cue sound cannot be read ({reason}); it plays nothing");
        Vec::new()
    })
}

/// The samples a seasonal cue plays: its own when they decoded, else the default set's (S5). Pure: the caller logs.
pub fn fallback(decoded: Result<Vec<i16>, &'static str>, default: &[i16]) -> Vec<i16> {
    decoded.unwrap_or_else(|_| default.to_vec())
}

/// The ring: 2 pings of 120 ms at 1000 Hz, 40 ms apart, every 2 s, at most 15 times (30 s, R5) (sounds.ts `RING`).
pub struct Ring {
    pub hz: f32,
    pub tone_s: f64,
    pub gap_s: f64,
    pub every_ms: u64,
    pub cycles: u32,
}

pub const RING: Ring = Ring {
    hz: 1000.0,
    tone_s: 0.12,
    gap_s: 0.04,
    every_ms: 2_000,
    cycles: 15,
};

/// The gain every tone peaks at.
pub const PEAK: f32 = 0.2;
/// The attack and release ramps, so a tone starts and ends without a click.
pub const EDGE_S: f64 = 0.005;

/// The WebAudio `triangle` oscillator at phase `p` (in cycles): 0 at the start, rising to 1 at a quarter.
fn triangle(p: f64) -> f64 {
    let f = p - p.floor();
    if f < 0.25 {
        4.0 * f
    } else if f < 0.75 {
        2.0 - 4.0 * f
    } else {
        4.0 * f - 4.0
    }
}

/// One tone mixed into `out` from `start_s`: a triangle at `hz`, ramped up to [`PEAK`] over [`EDGE_S`], held, and ramped
/// down to 0 over the last [`EDGE_S`] of `length_s` (sounds.ts `tone`).
fn tone(out: &mut [f32], hz: f32, start_s: f64, length_s: f64) {
    let first = (start_s * f64::from(RATE)).round() as usize;
    let count = (length_s * f64::from(RATE)).round() as usize;
    for i in 0..count {
        let Some(slot) = out.get_mut(first + i) else {
            break;
        };
        let t = i as f64 / f64::from(RATE);
        let envelope = if t < EDGE_S {
            t / EDGE_S
        } else if t > length_s - EDGE_S {
            ((length_s - t) / EDGE_S).max(0.0)
        } else {
            1.0
        };
        *slot += (triangle(f64::from(hz) * t) * envelope) as f32 * PEAK;
    }
}

fn to_i16(x: &[f32]) -> Vec<i16> {
    x.iter()
        .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16)
        .collect()
}

/// One ring ping, two tones: 280 ms.
pub fn synth_ping() -> Vec<i16> {
    let total = 2.0 * RING.tone_s + RING.gap_s;
    let mut out = vec![0.0f32; (total * f64::from(RATE)).round() as usize];
    tone(&mut out, RING.hz, 0.0, RING.tone_s);
    tone(&mut out, RING.hz, RING.tone_s + RING.gap_s, RING.tone_s);
    to_i16(&out)
}

/// Frames (10 ms) between two pings of the ring.
const RING_FRAMES: u64 = RING.every_ms / 10;

/// How long a stopped loop takes to fade to silence (linear; seasonal sounds spec A2).
pub const LOOP_FADE_MS: u32 = 200;
/// [`LOOP_FADE_MS`] in samples.
const LOOP_FADE: u32 = LOOP_FADE_MS * RATE / 1000;
/// How long a live gain change of the loop ([`Mixer::set_loop_gain`]) ramps, in the About theme's use (300 ms).
pub const LOOP_RAMP_MS: u32 = 300;

/// The app sounds volume (`voice.appSoundsVolume`): the linear gain, f32 bits, that scales every sample the app's own
/// sounds output (cues, the ring, the loop, also the loop a call plays). 1.0 until a value is applied.
static APP_GAIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// The linear gain of a percent (0..100; more counts as 100).
fn gain_of(percent: u8) -> f32 {
    f32::from(percent.min(100)) / 100.0
}

/// Sets the app sounds volume, live: what the next frame and the call's next take already use.
pub fn set_app_volume(percent: u8) {
    APP_GAIN.store(
        gain_of(percent).to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// The app sounds gain now (linear).
pub fn app_gain() -> f32 {
    f32::from_bits(APP_GAIN.load(std::sync::atomic::Ordering::Relaxed))
}

/// `sample` at `gain`; the sample itself at 1.0.
fn scaled(sample: i16, gain: f32) -> i16 {
    if gain >= 1.0 {
        sample
    } else {
        (f32::from(sample) * gain).round() as i16
    }
}

/// The ids of the loops started, app-wide, so a stop for a replaced loop finds nothing.
static NEXT_LOOP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_loop_id() -> u64 {
    NEXT_LOOP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The scheduler: what is queued to play, cut into the 10 ms frames the speaker is fed, over the one loop slot. It owns
/// no clock; the caller takes a frame every 10 ms.
pub struct Mixer {
    queued: VecDeque<i16>,
    ring: Option<RingRun>,
    looping: Option<SharedLoop>,
}

/// The loop's state: `samples[at % len]` next, at `gain` (moving to `target` by `step` a sample), fading while `fade`
/// counts down, and who plays it ([`SharedLoop`]).
struct LoopRun {
    id: u64,
    samples: Arc<[i16]>,
    gain: f32,
    target: f32,
    step: f32,
    at: usize,
    /// Samples of the fade still to play, once stopped.
    fade: Option<u32>,
    /// Samples played (by the player or a call's feeder).
    played: u64,
    /// The call feeder that plays it now ([`SharedLoop::claim`]); `None`: the sounds player does.
    call: Option<u64>,
    /// Its fade ended, or a new start replaced it: nobody plays it any more.
    over: bool,
    /// A new start replaced it (it never plays again, not even the tail of a fade).
    cut: bool,
    /// A call's feeder that wants it but has no slot of the call's mix yet ([`SharedLoop::hold_silent`]): the player
    /// moves it on and plays none of it.
    held: Option<u64>,
    /// The player's output stream: samples it queued and its speaker has not played yet ([`Mixer::player_output`]),
    /// and those of the frame it mixed and has not queued yet. A claim delays the call's start by them.
    player_queued: usize,
    in_flight: usize,
    /// Gain and stop requests so far: a release that goes back to an earlier state keeps the newer ones.
    requests: u64,
}

/// The loop's state at one sample ([`SharedLoop::take`]): where a release goes back to.
#[derive(Clone, Copy, Debug)]
pub struct LoopMark {
    at: usize,
    gain: f32,
    target: f32,
    step: f32,
    fade: Option<u32>,
    played: u64,
    over: bool,
    requests: u64,
}

/// The most of the player's output a claim waits for: its speaker's queue cap (200 ms), past which the speaker drops
/// the oldest.
const PLAYER_PENDING_CAP: usize = RATE as usize / 5;

impl LoopRun {
    /// The next sample, or `None` once it is over.
    fn next(&mut self) -> Option<f32> {
        if self.over {
            return None;
        }
        let level = match self.fade {
            Some(0) => {
                self.over = true;
                return None;
            }
            Some(left) => {
                self.fade = Some(left - 1);
                if left == 1 {
                    // The fade's last sample: the loop is over after it.
                    self.over = true;
                }
                left as f32 / LOOP_FADE as f32
            }
            None => 1.0,
        };
        if self.gain != self.target {
            self.gain += self.step;
            if (self.step >= 0.0 && self.gain >= self.target)
                || (self.step <= 0.0 && self.gain <= self.target)
            {
                self.gain = self.target;
            }
        }
        let s = self.samples[self.at];
        self.at = (self.at + 1) % self.samples.len();
        self.played += 1;
        Some(f32::from(s) * self.gain * level)
    }
}

/// The loop slot's loop (the About theme), shared by the sounds player and a call's speaker mix (A4, 2026-12-20).
/// Outside a call the player plays it; a running call's feeder (`screens::voice::session::SoundFeeder`) claims it, and
/// from then on only that feeder reads it, into the call's own `PlayoutSink`: the call's echo canceller hears it as
/// part of its render reference, so a microphone that picks it up from the speakers does not send it back. Both read
/// the one position under the lock, so a handover in either direction goes on at the next sample: no restart, no
/// second copy. The feeder gives back what it queued and the speaker has not played yet ([`SharedLoop::release`]).
#[derive(Clone)]
pub struct SharedLoop(Arc<Mutex<LoopRun>>);

/// The call feeders' ids ([`SharedLoop::claim`]).
static NEXT_FEEDER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A new id for a feeder that claims loops ([`SharedLoop::claim`]).
pub fn next_feeder_id() -> u64 {
    NEXT_FEEDER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl SharedLoop {
    /// `samples` looping at `gain` from sample 0, played by the sounds player; `None` for no samples.
    fn new(id: u64, samples: Arc<[i16]>, gain: f32) -> Option<Self> {
        (!samples.is_empty()).then(|| {
            Self(Arc::new(Mutex::new(LoopRun {
                id,
                samples,
                gain,
                target: gain,
                step: 0.0,
                at: 0,
                fade: None,
                played: 0,
                call: None,
                over: false,
                cut: false,
                held: None,
                player_queued: 0,
                in_flight: 0,
                requests: 0,
            })))
        })
    }

    fn run(&self) -> std::sync::MutexGuard<'_, LoopRun> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The loop's id ([`Mixer::start_loop`]).
    pub fn id(&self) -> u64 {
        self.run().id
    }

    /// Whether `other` is this loop.
    pub fn same(&self, other: &SharedLoop) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Its fade ended, or a new start replaced it.
    pub fn is_over(&self) -> bool {
        self.run().over
    }

    /// Over, and no call's feeder holds it: the player's slot may let it go.
    fn is_done(&self) -> bool {
        let r = self.run();
        r.over && r.call.is_none()
    }

    /// The loop now, as [`LoopSeen`].
    pub fn seen(&self) -> LoopSeen {
        let r = self.run();
        LoopSeen {
            id: r.id,
            played: r.played,
            gain: r.gain,
            fading: r.fade.is_some(),
            in_call: r.call.is_some(),
            held: r.held.is_some(),
        }
    }

    /// The call feeder `feeder` wants it but the call's mix has no free slot: while a call is up the tune never plays
    /// outside the call's mix, so the player moves it on (its position, fade and ramp) and plays none of it, until the
    /// feeder claims it ([`SharedLoop::claim`]) or lets it go ([`SharedLoop::unhold`]). `false` if it is over or a
    /// feeder plays it.
    pub fn hold_silent(&self, feeder: u64) -> bool {
        let mut r = self.run();
        if r.over || r.call.is_some() {
            return false;
        }
        r.held = Some(feeder);
        true
    }

    /// The feeder `feeder` no longer holds it silent: the player plays it again.
    pub fn unhold(&self, feeder: u64) {
        let mut r = self.run();
        if r.held == Some(feeder) {
            r.held = None;
        }
    }

    /// The call feeder `feeder` plays it from now on, at the next sample; `None` if it is over or another feeder has
    /// it. Else how long the call's mix waits before that sample: what the player's stream still has of it, queued and
    /// not played, so the two streams never overlap (the call's first sample follows the player's last).
    pub fn claim(&self, feeder: u64) -> Option<usize> {
        let mut r = self.run();
        if r.over || r.call.is_some_and(|c| c != feeder) {
            return None;
        }
        let pending = if r.call.is_some() {
            0
        } else {
            (r.player_queued + r.in_flight).min(PLAYER_PENDING_CAP)
        };
        r.call = Some(feeder);
        r.held = None;
        Some(pending)
    }

    /// The next `out.len()` samples for the feeder that claimed it, at its gain (the rest of `out` silent once it is
    /// over); how many it played, and the state before the first of them (for [`SharedLoop::release`]). Nothing for
    /// anyone else.
    pub fn take(&self, feeder: u64, out: &mut [i16]) -> (usize, LoopMark) {
        self.take_at(feeder, out, app_gain())
    }

    /// [`SharedLoop::take`] at the app sounds gain `app`.
    fn take_at(&self, feeder: u64, out: &mut [i16], app: f32) -> (usize, LoopMark) {
        let mut r = self.run();
        let mark = LoopMark {
            at: r.at,
            gain: r.gain,
            target: r.target,
            step: r.step,
            fade: r.fade,
            played: r.played,
            over: r.over,
            requests: r.requests,
        };
        if r.call != Some(feeder) {
            return (0, mark);
        }
        let mut n = 0;
        for slot in out.iter_mut() {
            match r.next() {
                Some(s) => {
                    let s = s.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
                    *slot = scaled(s, app);
                    n += 1;
                }
                None => *slot = 0,
            }
        }
        (n, mark)
    }

    /// The feeder `feeder` lets go (its call ended, or it took another loop): the sounds player plays it again from
    /// the first sample the call's speaker did not play, `from`: the state of a [`SharedLoop::take`] and how many of
    /// that take's samples were played. Position, gain, ramp and fade go back to that sample together (the tail of a
    /// fade the feeder took to its end too, so a leave mid-fade ends without a click), and a gain change or stop asked
    /// for since is kept, from that sample on. `None`: it goes on as it is. A replaced loop stays over.
    pub fn release(&self, feeder: u64, from: Option<(LoopMark, usize)>) {
        let mut r = self.run();
        if r.call != Some(feeder) {
            return;
        }
        r.call = None;
        if r.cut {
            return;
        }
        let Some((mark, skip)) = from else { return };
        let (target, fading, requests) = (r.target, r.fade.is_some(), r.requests);
        r.at = mark.at;
        r.gain = mark.gain;
        r.target = mark.target;
        r.step = mark.step;
        r.fade = mark.fade;
        r.played = mark.played;
        r.over = mark.over;
        for _ in 0..skip {
            if r.next().is_none() {
                break;
            }
        }
        if requests != mark.requests {
            if r.target != target {
                r.target = target;
                r.step = (target - r.gain) / (LOOP_RAMP_MS * RATE / 1000) as f32;
            }
            if fading && r.fade.is_none() && !r.over {
                r.fade = Some(LOOP_FADE);
            }
        }
    }

    /// The player's output stream has `queued` samples it has not played yet (the frame just mixed is among them now).
    fn player_output(&self, queued: usize) {
        let mut r = self.run();
        r.player_queued = queued;
        r.in_flight = 0;
    }

    /// The player's share of a frame: the loop's next samples added to `out`, unless a call's feeder has it or it is
    /// over; whether it played.
    fn mix_into(&self, out: &mut [f32]) -> bool {
        let mut r = self.run();
        if r.call.is_some() || r.over {
            return false;
        }
        if r.held.is_some() {
            // Held silent for a call: it moves on, and the player plays none of it.
            for _ in 0..out.len() {
                r.next();
            }
            return false;
        }
        for slot in out.iter_mut() {
            *slot += r.next().unwrap_or(0.0);
        }
        r.in_flight = out.len();
        true
    }

    fn set_gain(&self, gain: f32, ms: u32) {
        let mut r = self.run();
        // A loop that is fading out keeps its gain; a request for the gain it already moves to leaves the ramp as it is.
        if r.fade.is_none() && !r.over && r.target != gain {
            r.requests += 1;
            let samples = (ms * RATE / 1000).max(1) as f32;
            r.target = gain;
            r.step = (gain - r.gain) / samples;
        }
    }

    fn stop(&self) {
        let mut r = self.run();
        if r.fade.is_none() && !r.over {
            r.requests += 1;
            r.fade = Some(LOOP_FADE);
        }
    }

    /// Ends it at once (a new start replaces it).
    fn cut(&self) {
        let mut r = self.run();
        r.over = true;
        r.cut = true;
    }
}

/// What the loop slot holds, for tests (feature `test-hooks`): the loop's id, how many samples it has played, its gain,
/// whether it is fading, whether a call's feeder plays it and whether one holds it silent (no slot yet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopSeen {
    pub id: u64,
    pub played: u64,
    pub gain: f32,
    pub fading: bool,
    pub in_call: bool,
    pub held: bool,
}

struct RingRun {
    /// Pings queued so far.
    pings: u32,
    /// Frames since the last ping was queued.
    frames: u64,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            queued: VecDeque::new(),
            ring: None,
            looping: None,
        }
    }

    /// Starts `samples` looping at `gain` from sample 0, replacing any loop at once (a fading one is cut): one copy
    /// plays. Returns the loop's id for [`Mixer::stop_loop`].
    pub fn start_loop(&mut self, samples: Arc<[i16]>, gain: f32) -> u64 {
        let id = next_loop_id();
        self.start_shared(SharedLoop::new(id, samples, gain));
        id
    }

    /// Puts `run` in the slot, cutting what was there (wherever it played).
    fn start_shared(&mut self, run: Option<SharedLoop>) {
        if let Some(old) = self.looping.take() {
            old.cut();
        }
        self.looping = run;
    }

    /// The player's output stream has `queued` samples it has not played yet ([`SharedLoop::claim`] waits for them).
    pub fn player_output(&mut self, queued: usize) {
        if let Some(run) = &self.looping {
            run.player_output(queued);
        }
    }

    /// The loop in the slot, for a call's feeder to claim (tests; the app's player publishes it, [`current_loop`]).
    pub fn shared_loop(&self) -> Option<SharedLoop> {
        self.looping.clone()
    }

    /// Moves the gain of the loop `id` to `gain` linearly over `ms`, from where it is now, without restarting it (a
    /// loop that is fading out, or no longer in the slot, is left alone).
    pub fn set_loop_gain(&mut self, id: u64, gain: f32, ms: u32) {
        if let Some(run) = self.looping.as_ref().filter(|r| r.id() == id) {
            run.set_gain(gain, ms);
        }
    }

    /// Fades the loop out over [`LOOP_FADE_MS`] if the slot still holds `id`; the slot is free after.
    pub fn stop_loop(&mut self, id: u64) {
        if let Some(run) = self.looping.as_ref().filter(|r| r.id() == id) {
            run.stop();
        }
    }

    /// The loop slot, as [`LoopSeen`].
    pub fn loop_seen(&self) -> Option<LoopSeen> {
        self.looping.as_ref().map(SharedLoop::seen)
    }

    /// Plays a cue from the default set now (what still plays is cut: the new sound replaces it; a running ring goes on
    /// with its next ping).
    pub fn play(&mut self, kind: SoundKind) {
        self.play_in(kind, None);
    }

    /// Plays a cue from `set` now (`None`: the default set), as [`Mixer::play`] does.
    pub fn play_in(&mut self, kind: SoundKind, set: Option<Theme>) {
        self.queued.clear();
        self.queued
            .extend(cue_samples_in(kind, set).iter().copied());
    }

    /// Starts the ring: a ping now, then every 2 s, at most 15 times (a ring already running starts over).
    pub fn start_ring(&mut self) {
        self.queued.clear();
        self.queued.extend(synth_ping());
        self.ring = Some(RingRun {
            pings: 1,
            frames: 0,
        });
    }

    pub fn stop_ring(&mut self) {
        self.ring = None;
        self.queued.clear();
    }

    pub fn ringing(&self) -> bool {
        self.ring.is_some()
    }

    /// Nothing is queued, no ping is still to come and no loop plays.
    pub fn idle(&self) -> bool {
        self.queued.is_empty() && self.ring.is_none() && self.looping.is_none()
    }

    /// The next 10 ms, or `None` while idle. A loop a call's feeder plays adds nothing here.
    pub fn next_frame(&mut self) -> Option<[i16; FRAME_SAMPLES]> {
        self.next_frame_at(app_gain())
    }

    /// [`Mixer::next_frame`] at the app sounds gain `app`, over the whole mix (cue, ring and loop).
    fn next_frame_at(&mut self, app: f32) -> Option<[i16; FRAME_SAMPLES]> {
        if let Some(run) = &mut self.ring {
            run.frames += 1;
            if run.frames >= RING_FRAMES && run.pings < RING.cycles {
                run.pings += 1;
                run.frames = 0;
                self.queued.extend(synth_ping());
            }
            // The last ping has played out: the ring is over.
            if run.pings >= RING.cycles && self.queued.is_empty() {
                self.ring = None;
            }
        }
        if self.looping.as_ref().is_some_and(SharedLoop::is_done) {
            self.looping = None;
        }
        let mut looped = [0f32; FRAME_SAMPLES];
        let plays = self
            .looping
            .as_ref()
            .is_some_and(|l| l.mix_into(&mut looped));
        if self.looping.as_ref().is_some_and(SharedLoop::is_done) {
            // The fade's last sample: the slot is free.
            self.looping = None;
        }
        if self.queued.is_empty() && !plays {
            return None;
        }
        let mut frame = [0i16; FRAME_SAMPLES];
        for (slot, looped) in frame.iter_mut().zip(looped) {
            let cue = self.queued.pop_front().map_or(0.0, f32::from);
            let mixed = (cue + looped)
                .round()
                .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
            *slot = scaled(mixed, app);
        }
        Some(frame)
    }
}

enum Cmd {
    Play(SoundKind, Option<Theme>),
    StartLoop(Option<SharedLoop>),
    StopLoop(u64),
    SetLoopGain(u64, f32, u32),
    StartRing,
    StopRing,
    Output(Option<String>),
}

/// How long the speaker stays open after the last sound.
const LINGER: Duration = Duration::from_secs(5);

/// The thread that feeds the speaker.
pub struct Player {
    tx: std::sync::mpsc::Sender<Cmd>,
}

impl Player {
    /// A player on `host`, playing on `output` (`None`: the system default).
    pub fn start(host: Arc<dyn AudioHost>, output: Option<String>) -> Player {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("dilla-sounds".into())
            .spawn(move || run(host, output, rx));
        if let Err(e) = spawned {
            log::warn!("dilla: the sounds thread did not start ({:?})", e.kind());
        }
        Player { tx }
    }

    /// Plays a cue from the default set.
    pub fn play(&self, kind: SoundKind) {
        self.play_in(kind, None);
    }

    /// Plays a cue from `set` (`None`: the default set).
    pub fn play_in(&self, kind: SoundKind, set: Option<Theme>) {
        let _ = self.tx.send(Cmd::Play(kind, set));
    }

    pub fn start_ring(&self) {
        let _ = self.tx.send(Cmd::StartRing);
    }

    /// Starts `samples` looping at `gain` from sample 0, replacing any loop ([`Mixer::start_loop`]), and publishes it
    /// as the app's loop ([`current_loop`]), so a running call's feeder can claim it.
    pub fn start_loop(&self, samples: Arc<[i16]>, gain: f32) -> u64 {
        let id = next_loop_id();
        let run = SharedLoop::new(id, samples, gain);
        // The replaced loop ends now, wherever it plays, before a feeder could see the new one: one copy at most.
        if let Some(old) = CURRENT.send_replace(run.clone()) {
            old.cut();
        }
        let _ = self.tx.send(Cmd::StartLoop(run));
        id
    }

    /// Moves the gain of the loop `id` over `ms` ([`Mixer::set_loop_gain`]).
    pub fn set_loop_gain(&self, id: u64, gain: f32, ms: u32) {
        let _ = self.tx.send(Cmd::SetLoopGain(id, gain, ms));
    }

    /// Fades the loop `id` out, if it still plays ([`Mixer::stop_loop`]).
    pub fn stop_loop(&self, id: u64) {
        let _ = self.tx.send(Cmd::StopLoop(id));
    }

    pub fn stop_ring(&self) {
        let _ = self.tx.send(Cmd::StopRing);
    }

    /// The output device changed (`None`: the system default).
    pub fn set_output(&self, output: Option<String>) {
        let _ = self.tx.send(Cmd::Output(output));
    }
}

fn run(host: Arc<dyn AudioHost>, mut output: Option<String>, rx: std::sync::mpsc::Receiver<Cmd>) {
    let mut mixer = Mixer::new();
    let mut speaker: Option<(Speaker, PlayoutSink)> = None;
    let mut quiet_for = Duration::ZERO;
    // Whether the current speaker choice's failure was logged already (reset when the choice changes).
    let mut warned = false;
    // After a round where no speaker opened at all, no new round before this (the next sound, LINGER later).
    let mut retry_at: Option<std::time::Instant> = None;
    let frame_every = Duration::from_millis(10);
    let mut next = std::time::Instant::now();
    loop {
        let wait = if mixer.idle() && speaker.is_none() {
            // Nothing to do: sleep until a command.
            match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => return,
            }
        } else {
            let now = std::time::Instant::now();
            match rx.recv_timeout(next.saturating_duration_since(now)) {
                Ok(cmd) => Some(cmd),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        if let Some(cmd) = wait {
            match cmd {
                Cmd::Play(kind, set) => mixer.play_in(kind, set),
                Cmd::StartRing => mixer.start_ring(),
                Cmd::StartLoop(run) => mixer.start_shared(run),
                Cmd::StopLoop(id) => mixer.stop_loop(id),
                Cmd::SetLoopGain(id, gain, ms) => mixer.set_loop_gain(id, gain, ms),
                Cmd::StopRing => mixer.stop_ring(),
                Cmd::Output(device) => {
                    output = device;
                    speaker = None;
                    warned = false;
                    retry_at = None;
                }
            }
            if speaker.is_none() && !mixer.idle() {
                next = std::time::Instant::now();
            }
        }
        let now = std::time::Instant::now();
        if now < next {
            continue;
        }
        next += frame_every;
        if mixer.idle() && speaker.is_none() {
            continue;
        }
        let frame = mixer.next_frame();
        #[cfg(feature = "test-hooks")]
        {
            *lock(&LOOP_SEEN) = mixer.loop_seen();
        }
        match frame {
            Some(frame) => {
                quiet_for = Duration::ZERO;
                if speaker.is_none() && retry_at.is_none_or(|at| now >= at) {
                    let open = |device: Option<DeviceId>| {
                        Speaker::open_with(
                            host.clone(),
                            dilla_media::apm::Apm::default(),
                            None,
                            device,
                        )
                    };
                    // The saved speaker may be gone (unplugged since it was chosen): the system default plays instead
                    // (final fix wave C3). Each failure is logged once per speaker choice, not every 10 ms frame.
                    let mut fell_back = false;
                    let opened = match open(output.clone().map(DeviceId)) {
                        Err(e) if output.is_some() => {
                            fell_back = true;
                            if !warned {
                                log::warn!(
                                    "dilla: the sounds' speaker is missing ({}); playing on the system default",
                                    e.code()
                                );
                            }
                            open(None)
                        }
                        other => other,
                    };
                    match opened {
                        Ok(s) => {
                            let sink = s.sink();
                            speaker = Some((s, sink));
                        }
                        Err(e) if !warned => {
                            log::warn!("dilla: the sounds have no speaker ({})", e.code())
                        }
                        Err(_) => {}
                    }
                    warned = speaker.is_none() || fell_back;
                    retry_at = speaker.is_none().then(|| now + LINGER);
                }
                if let Some((_, sink)) = &speaker {
                    sink.push("sounds", &frame);
                }
            }
            None => {
                quiet_for += frame_every;
                if quiet_for >= LINGER {
                    speaker = None;
                }
            }
        }
        // What the speaker has still to play: a call that takes the loop over starts after it, so the two never overlap.
        let queued = speaker
            .as_ref()
            .and_then(|(_, sink)| sink.queued("sounds"))
            .unwrap_or(0);
        mixer.player_output(queued);
    }
}

/// App-wide by design (final review sweep): the one output stream the app's sounds (rings, joins) play on, and the device it plays to;
/// the ring sound is refcounted over the windows that ring (`ring::effects`). No client is held.
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
static OUTPUT: Mutex<Option<String>> = Mutex::new(None);

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Uses `host` for the sounds from now on (tests give a fake one; the app keeps the system's). Any running player is
/// dropped, so the next sound opens a speaker on `host`.
pub fn set_host(host: Arc<dyn AudioHost>) {
    super::set_audio_host(host);
    *lock(&PLAYER) = None;
    if let Some(old) = CURRENT.send_replace(None) {
        old.cut();
    }
    #[cfg(feature = "test-hooks")]
    {
        *lock(&LOOP_SEEN) = None;
    }
}

/// The output device the sounds play on (the `voice.output` setting; `None`: the system default). App-wide: the last
/// instance to set it wins.
pub fn set_output_device(output: Option<String>) {
    *lock(&OUTPUT) = output.clone();
    if let Some(player) = lock(&PLAYER).as_ref() {
        player.set_output(output);
    }
}

fn with_player(f: impl FnOnce(&Player)) {
    let mut player = lock(&PLAYER);
    let player =
        player.get_or_insert_with(|| Player::start(super::audio_host(), lock(&OUTPUT).clone()));
    f(player);
}

/// Plays a cue, from the set of the moment (resolved now, on the UI thread: an app open over midnight changes set with
/// no timer).
pub fn play(kind: SoundKind, cx: &mut App) {
    let set = super::seasonal::current_set(cx);
    with_player(|p| p.play_in(kind, set));
}

/// Starts the ring (2 pings every 2 s, at most 15 times).
pub fn start_ring(_cx: &mut App) {
    with_player(Player::start_ring);
}

/// Stops the ring.
pub fn stop_ring(_cx: &mut App) {
    with_player(Player::stop_ring);
}

/// Starts `samples` looping at `gain` on the app's player ([`Mixer::start_loop`]); returns its id.
pub fn start_loop(samples: Arc<[i16]>, gain: f32) -> u64 {
    let mut id = 0;
    with_player(|p| id = p.start_loop(samples, gain));
    id
}

/// Moves the gain of the loop `id` to `gain` over `ms`, without restarting it ([`Mixer::set_loop_gain`]).
pub fn set_loop_gain(id: u64, gain: f32, ms: u32) {
    with_player(|p| p.set_loop_gain(id, gain, ms));
}

/// Fades the loop `id` out ([`Mixer::stop_loop`]).
pub fn stop_loop(id: u64) {
    with_player(|p| p.stop_loop(id));
}

/// The app's loop ([`Player::start_loop`]): the last one started, which may be over. A call's feeder watches it
/// ([`current_loop`]); this is the About view's way into the call's speaker mix.
static CURRENT: std::sync::LazyLock<tokio::sync::watch::Sender<Option<SharedLoop>>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(None));

/// Watches the app's loop: a call's feeder claims it while the call runs (`screens::voice::session::SoundFeeder`).
pub fn current_loop() -> tokio::sync::watch::Receiver<Option<SharedLoop>> {
    CURRENT.subscribe()
}

/// The player's loop slot after its last frame (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
static LOOP_SEEN: Mutex<Option<LoopSeen>> = Mutex::new(None);

/// What the app's player's loop slot held after its last frame (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub fn loop_seen() -> Option<LoopSeen> {
    *lock(&LOOP_SEEN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seasonal::calendar::Theme;

    fn peak(x: &[i16]) -> f32 {
        x.iter().map(|s| f32::from(s.abs())).fold(0.0, f32::max) / f32::from(i16::MAX)
    }

    fn rms(x: &[i16]) -> f32 {
        (x.iter().map(|s| f32::from(*s).powi(2)).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The fundamental of a stretch of samples, from its rising zero crossings (a triangle crosses zero once per cycle
    /// upwards).
    fn hz(x: &[i16]) -> f32 {
        let ups = x.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count();
        ups as f32 * RATE as f32 / x.len() as f32
    }

    fn ms(n: usize) -> usize {
        n * RATE as usize / 1000
    }

    /// Every set (the default and each theme with sounds) in table order, with its four files' bytes.
    fn every_set() -> Vec<(Option<Theme>, [&'static [u8]; 4])> {
        std::iter::once(None)
            .chain(
                Theme::ALL
                    .iter()
                    .copied()
                    .filter(|t| t.has_sounds())
                    .map(Some),
            )
            .map(|set| (set, SETS[slot(set)]))
            .collect()
    }

    const SET_CUES: [(SoundKind, SetCue); 4] = [
        (SoundKind::Join, SetCue::VoiceJoin),
        (SoundKind::Leave, SetCue::VoiceLeave),
        (SoundKind::ShareOn, SetCue::ScreenshareStart),
        (SoundKind::CameraOn, SetCue::WebcamStart),
    ];

    /// A short, audible cue with headroom: not silent, peak at least 0.15 and under 0.5, lasting `range`.
    fn assert_cue(what: &str, x: &[i16], range: std::ops::RangeInclusive<usize>) {
        assert!(range.contains(&x.len()), "{what}: {} samples", x.len());
        assert!(rms(x) > 0.0, "{what} is not silent");
        let p = peak(x);
        assert!(p >= 0.15, "{what}: peak {p} is too quiet");
        assert!(p < 0.5, "{what}: peak {p}, headroom kept");
    }

    /// The 44 files of the sets: mono, 16-bit PCM, 48 kHz (`decode_wav` refuses anything else, so it is checked here,
    /// never at run time), each a short cue (0.25 to 0.85 s), played at [`SET_GAIN`]. The bounds are properties, not one
    /// file's numbers. Share-off and camera-off keep their own files and 0.25 to 0.45 s.
    #[test]
    fn every_set_decodes_as_a_short_cue() {
        let sets = every_set();
        assert_eq!(sets.len(), 11, "the default and ten themes");
        assert_eq!(SETS.len(), 11);
        let mut files = 0;
        for (set, wavs) in sets {
            for (kind, cue) in SET_CUES {
                assert_eq!(kind.set_cue(), Some(cue));
                let decoded = decode_wav(wavs[cue as usize])
                    .unwrap_or_else(|why| panic!("{set:?} {cue:?}: {why}"));
                assert_eq!(
                    cue_samples_in(kind, set),
                    with_set_gain(decoded.clone()).as_slice(),
                    "{set:?} {kind:?}"
                );
                assert_cue(&format!("{set:?} {cue:?}"), &decoded, ms(250)..=ms(850));
                files += 1;
            }
            assert_ne!(
                cue_samples_in(SoundKind::Join, set),
                cue_samples_in(SoundKind::Leave, set),
                "{set:?}"
            );
        }
        assert_eq!(files, 44);
        for (kind, wav) in [
            (SoundKind::ShareOff, SHARE_OFF_WAV),
            (SoundKind::CameraOff, CAMERA_OFF_WAV),
        ] {
            let decoded = decode_wav(wav).expect("the shipped file is mono 16-bit PCM at 48 kHz");
            assert_eq!(cue_samples(kind), decoded.as_slice(), "{kind:?}");
            assert_cue(&format!("{kind:?}"), &decoded, ms(250)..=ms(450));
        }
    }

    /// Jonas 2026-12-19 ("can we lower all new sounds by 20%? not the about sound"): every set cue plays at 0.8 of its
    /// file's samples (rounded, so within one step), the default's and each theme's; share-off, camera-off and the ring
    /// play as before.
    #[test]
    fn the_set_cues_play_20_percent_quieter() {
        for (set, wavs) in every_set() {
            for (kind, cue) in SET_CUES {
                let file = decode_wav(wavs[cue as usize]).expect("decodes");
                let played = cue_samples_in(kind, set);
                assert_eq!(played.len(), file.len(), "{set:?} {kind:?}");
                for (p, f) in played.iter().zip(&file) {
                    let want = f32::from(*f) * 0.8;
                    assert!(
                        (f32::from(*p) - want).abs() <= 1.0,
                        "{set:?} {kind:?}: {p} for {f}"
                    );
                }
                assert!(peak(played) < peak(&file), "{set:?} {kind:?} is quieter");
            }
        }
        for (kind, wav) in [
            (SoundKind::ShareOff, SHARE_OFF_WAV),
            (SoundKind::CameraOff, CAMERA_OFF_WAV),
        ] {
            assert_eq!(
                cue_samples(kind),
                decode_wav(wav).expect("decodes").as_slice(),
                "{kind:?} plays as authored"
            );
        }
        assert_eq!(PEAK, 0.2, "the ring keeps its level");
        let top = peak(&synth_ping());
        assert!((top - PEAK).abs() < 0.01, "the ring's peak: {top}");
    }

    /// Each theme plays its own folder: its row of [`SETS`] holds the files under `sets/<slug>/` (read here at run
    /// time, so a swapped `set!` row or `slot` arm fails), and there is one row per theme with sounds after the default.
    #[test]
    fn every_theme_plays_its_own_folder() {
        let sets = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/sounds/sets");
        let with_sounds: Vec<Theme> = Theme::ALL
            .iter()
            .copied()
            .filter(|t| t.has_sounds())
            .collect();
        assert_eq!(SETS.len(), 1 + with_sounds.len());
        let read = |dir: &str| {
            std::fs::read(format!("{sets}/{dir}/voice-join.wav"))
                .unwrap_or_else(|e| panic!("{dir}: {e}"))
        };
        assert_eq!(SETS[slot(None)][0], read("default").as_slice());
        for theme in with_sounds {
            assert_eq!(
                SETS[slot(Some(theme))][0],
                read(theme.slug()).as_slice(),
                "{theme:?} plays sets/{}/",
                theme.slug()
            );
        }
    }

    #[test]
    fn share_off_and_camera_off_ignore_the_set() {
        for kind in [SoundKind::ShareOff, SoundKind::CameraOff] {
            assert_eq!(kind.set_cue(), None);
            for (set, _) in every_set() {
                assert_eq!(
                    cue_samples_in(kind, set),
                    cue_samples(kind),
                    "{set:?} {kind:?}"
                );
            }
        }
    }

    /// S5: a seasonal file that does not decode plays the same cue from the default set.
    #[test]
    fn a_bad_seasonal_file_plays_the_default() {
        let default = cue_samples(SoundKind::Join);
        assert_eq!(fallback(Err("not mono"), default), default.to_vec());
        assert_eq!(fallback(Ok(vec![1, 2, 3]), default), vec![1, 2, 3]);
    }

    #[test]
    fn the_default_set_is_the_new_files() {
        let join = include_bytes!("../../../../assets/sounds/sets/default/voice-join.wav");
        assert_eq!(
            cue_samples(SoundKind::Join),
            with_set_gain(decode_wav(join).expect("decodes")).as_slice()
        );
        assert_eq!(
            cue_samples(SoundKind::Join),
            cue_samples_in(SoundKind::Join, None)
        );
    }

    #[test]
    fn play_in_queues_the_set() {
        let christmas = cue_samples_in(SoundKind::Join, Some(Theme::Christmas));
        assert_ne!(christmas, cue_samples(SoundKind::Join));
        let mut m = Mixer::new();
        m.play_in(SoundKind::Join, Some(Theme::Christmas));
        let mut played = Vec::new();
        while let Some(frame) = m.next_frame() {
            played.extend(frame);
        }
        assert_eq!(&played[..christmas.len()], christmas);
        assert!(
            played[christmas.len()..].iter().all(|s| *s == 0),
            "only the last frame's padding"
        );
    }

    #[test]
    fn decode_wav_skips_other_chunks_and_refuses_other_formats() {
        let wav = |format: u16, channels: u16, rate: u32, bits: u16, extra: &[u8]| {
            let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            v.extend(16u32.to_le_bytes());
            v.extend(format.to_le_bytes());
            v.extend(channels.to_le_bytes());
            v.extend(rate.to_le_bytes());
            v.extend((rate * 2).to_le_bytes());
            v.extend(2u16.to_le_bytes());
            v.extend(bits.to_le_bytes());
            v.extend(extra);
            v.extend(b"data");
            v.extend(4u32.to_le_bytes());
            v.extend([1, 0, 255, 127]);
            v
        };
        assert_eq!(decode_wav(&wav(1, 1, RATE, 16, &[])), Ok(vec![1, i16::MAX]));
        let list = b"LIST\x03\0\0\0abc\0";
        assert_eq!(
            decode_wav(&wav(1, 1, RATE, 16, list)),
            Ok(vec![1, i16::MAX]),
            "an odd LIST chunk is skipped with its pad byte"
        );
        assert!(decode_wav(&wav(3, 1, RATE, 16, &[])).is_err());
        assert!(decode_wav(&wav(1, 2, RATE, 16, &[])).is_err());
        assert!(decode_wav(&wav(1, 1, 44_100, 16, &[])).is_err());
        assert!(decode_wav(&wav(1, 1, RATE, 24, &[])).is_err());
        assert!(decode_wav(b"nope").is_err());
    }

    /// The table of sounds.ts for the ring: `RING` (2 x 120 ms pings at 1000 Hz, 40 ms apart), a peak gain of 0.2, under
    /// 300 ms.
    #[test]
    fn sounds_match_synth_table() {
        assert_eq!(
            (RING.hz, RING.tone_s, RING.gap_s, RING.every_ms, RING.cycles),
            (1000.0, 0.12, 0.04, 2_000, 15)
        );
        assert_eq!(PEAK, 0.2);

        let ping = synth_ping();
        assert_eq!(ping.len(), ms(280), "120 + 40 + 120 ms");
        assert!(ping.len() < ms(300));
        assert!((hz(&ping[ms(10)..ms(110)]) - 1000.0).abs() < 20.0);
        assert!((hz(&ping[ms(170)..ms(270)]) - 1000.0).abs() < 20.0);
        assert!(ping[ms(121)..ms(159)].iter().all(|s| *s == 0));
        assert!((0.19..=0.2001).contains(&peak(&ping)));
        // A triangle of peak 0.2 has an rms of 0.2 / sqrt(3).
        let level = rms(&ping[ms(10)..ms(110)]) / f32::from(i16::MAX);
        assert!((level - 0.2 / 3f32.sqrt()).abs() < 0.01, "{level}");
    }

    fn frames_until_idle(m: &mut Mixer, limit: u64) -> (u64, u64) {
        let (mut played, mut total) = (0, 0);
        for _ in 0..limit {
            if let Some(f) = m.next_frame()
                && f.iter().any(|s| *s != 0)
            {
                played += 1;
            }
            total += 1;
            if m.idle() {
                break;
            }
        }
        (played, total)
    }

    #[test]
    fn a_cue_plays_out_in_its_frames_then_the_mixer_is_idle() {
        let mut m = Mixer::new();
        assert!(m.idle() && m.next_frame().is_none());
        m.play(SoundKind::Join);
        assert!(!m.idle());
        let (played, total) = frames_until_idle(&mut m, 100);
        assert_eq!(
            total,
            cue_samples(SoundKind::Join).len().div_ceil(FRAME_SAMPLES) as u64
        );
        // Every frame that holds sound in the file sounds when played (a fade or a tail of the file can be silent).
        let sounding = cue_samples(SoundKind::Join)
            .chunks(FRAME_SAMPLES)
            .filter(|f| f.iter().any(|s| *s != 0))
            .count() as u64;
        assert_eq!(played, sounding, "played {played} of {total}");
        assert!(
            sounding * 10 >= total * 9,
            "the cue is mostly sound: {sounding} of {total}"
        );
        assert!(m.idle());
    }

    #[test]
    fn the_ring_pings_every_two_seconds_at_most_fifteen_times() {
        let mut m = Mixer::new();
        m.start_ring();
        assert!(m.ringing());
        let mut ping_starts = 0;
        let mut was_silent = true;
        let mut frames = 0u64;
        while m.ringing() || !m.idle() {
            let frame = m.next_frame();
            let sounding = frame.is_some_and(|f| f.iter().any(|s| *s != 0));
            if sounding && was_silent {
                ping_starts += 1;
            }
            was_silent = !sounding;
            frames += 1;
            assert!(frames < 10_000, "the ring never ends");
        }
        assert_eq!(ping_starts, 30, "R5: at most 15 pings of 2 tones");
        // 14 gaps of 2 s and the last ping's 280 ms: 28.28 s, a frame either way.
        assert!((2_820..=2_830).contains(&frames), "{frames}");
    }

    #[test]
    fn stop_ring_ends_the_ring_at_once() {
        let mut m = Mixer::new();
        m.start_ring();
        for _ in 0..10 {
            m.next_frame();
        }
        m.stop_ring();
        assert!(!m.ringing() && m.idle());
        assert!(m.next_frame().is_none());
    }

    /// Final fix wave C3: the saved speaker is gone (unplugged since it was chosen): the sounds play on the system
    /// default instead of not at all.
    #[test]
    fn a_missing_saved_speaker_plays_on_the_system_default() {
        let host = crate::screens::voice_settings::testing::FakeHost::new();
        let player = Player::start(Arc::new(host.clone()), Some("gone-headset".to_owned()));
        player.play(SoundKind::Join);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let mut loud = 0;
        while std::time::Instant::now() < end && loud <= 2000 {
            loud += host
                .pull(dilla_media::noise::FRAME_SAMPLES)
                .iter()
                .filter(|s| s.abs() > 1000)
                .count();
            // The player feeds the speaker in real time, a frame every 10 ms.
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(loud > 2000, "the tick is heard: {loud} loud samples");
        assert_eq!(host.playing_on().as_deref(), Some("speakers"));
        assert_eq!(
            host.outputs_opened(),
            1,
            "one fallback open, not one per frame"
        );
    }

    /// Final fix wave part 4: with no speaker at all (the saved one gone and no default), a sound does not try two
    /// opens every 10 ms frame: after one failed round it waits LINGER before trying again.
    #[test]
    fn no_speaker_at_all_is_not_retried_every_frame() {
        let host = crate::screens::voice_settings::testing::FakeHost::new();
        host.remove_default_output();
        let _player = {
            let p = Player::start(Arc::new(host.clone()), Some("gone-headset".to_owned()));
            p.play(SoundKind::Join);
            p
        };
        // The join cue lasts about 0.3 s; watch 0.4 s, stopping early once a second round is tried.
        let end = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < end && host.output_attempts() <= 2 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            host.output_attempts(),
            2,
            "one round: the saved speaker, then the default"
        );
    }

    #[test]
    fn a_tick_over_a_ring_leaves_the_ring_going() {
        let mut m = Mixer::new();
        m.start_ring();
        m.play(SoundKind::Leave);
        assert!(m.ringing());
    }

    /// Every sample the mixer plays from now on, frame by frame, until it is idle (at most `limit` frames).
    fn drain(m: &mut Mixer, limit: usize) -> Vec<i16> {
        let mut out = Vec::new();
        for _ in 0..limit {
            match m.next_frame() {
                Some(frame) => out.extend(frame),
                None => break,
            }
        }
        out
    }

    /// A2: the loop reads `samples[i % len]`: the last sample is followed by the first, with nothing between.
    #[test]
    fn the_loop_point_is_continuous() {
        let mut m = Mixer::new();
        let five: Arc<[i16]> = Arc::from(vec![1000i16, 2000, 3000, 4000, 5000]);
        m.start_loop(five, 1.0);
        let out = drain(&mut m, 3);
        assert_eq!(out.len(), 3 * FRAME_SAMPLES);
        for (i, s) in out.iter().enumerate() {
            assert_eq!(*s, [1000, 2000, 3000, 4000, 5000][i % 5], "sample {i}");
        }
        assert!(!m.idle(), "a loop runs until it is stopped");
    }

    /// A2: a stop fades linearly to silence over 200 ms (9,600 samples), then frees the slot.
    #[test]
    fn a_stop_fades_over_200_ms() {
        assert_eq!(LOOP_FADE_MS, 200);
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 4_800]), 1.0);
        drain(&mut m, 1);
        m.stop_loop(id);
        let out = drain(&mut m, 100);
        let fade = (LOOP_FADE_MS * RATE / 1000) as usize;
        assert_eq!(fade, 9_600);
        assert!(
            out.len() <= fade.div_ceil(FRAME_SAMPLES) * FRAME_SAMPLES,
            "{} samples",
            out.len()
        );
        assert!(out.windows(2).all(|w| w[1] <= w[0]), "it only falls");
        for (k, s) in out.iter().enumerate().take(fade) {
            let line = 10_000.0 * (1.0 - k as f32 / fade as f32);
            assert!(
                (f32::from(*s) - line).abs() <= 2.0,
                "sample {k}: {s}, the line {line}"
            );
        }
        assert!(
            out[fade - 1..].iter().all(|s| s.abs() <= 2),
            "silent at the end"
        );
        assert!(m.idle(), "the slot is free");
        // A stop for a loop no longer in the slot does nothing.
        let next = m.start_loop(Arc::from(vec![500i16; 10]), 1.0);
        m.stop_loop(id);
        assert_eq!(drain(&mut m, 1)[..10], [500; 10]);
        assert_ne!(next, id);
    }

    /// A4 (2026-12-19): a live gain change ramps linearly over its time, keeps the loop playing (no restart) and ignores
    /// a loop no longer in the slot.
    #[test]
    fn a_gain_change_ramps_without_restarting() {
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 100_000]), 1.0);
        drain(&mut m, 1);
        m.set_loop_gain(id, 0.4, LOOP_RAMP_MS);
        let n = (LOOP_RAMP_MS * RATE / 1000) as usize;
        let out = drain(&mut m, n.div_ceil(FRAME_SAMPLES) + 2);
        assert!(out.windows(2).all(|w| w[1] <= w[0]), "it only falls");
        for k in [0, n / 2, n - 1] {
            let line = 10_000.0 * (1.0 - 0.6 * (k + 1) as f32 / n as f32);
            assert!((f32::from(out[k]) - line).abs() <= 2.0, "sample {k}");
        }
        assert!(out[n..].iter().all(|s| *s == 4_000), "settled at 0.4");
        let seen = m.loop_seen().expect("still in the slot");
        assert_eq!(seen.gain, 0.4);
        assert!(seen.played > n as u64, "not restarted: {seen:?}");
        m.set_loop_gain(id, 1.0, LOOP_RAMP_MS);
        let up = drain(&mut m, n.div_ceil(FRAME_SAMPLES) + 2);
        assert_eq!(*up.last().expect("frames"), 10_000, "back up");
        m.set_loop_gain(id + 99, 0.0, 1);
        assert_eq!(drain(&mut m, 1)[0], 10_000, "another id changes nothing");
    }

    /// A request for the gain the loop is already moving to changes nothing: a call's state updates all the time, and
    /// each would otherwise restart the ramp so it never ended.
    #[test]
    fn the_same_target_does_not_restart_the_ramp() {
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 100_000]), 1.0);
        m.set_loop_gain(id, 0.4, LOOP_RAMP_MS);
        let n = (LOOP_RAMP_MS * RATE / 1000) as usize;
        let frames = n.div_ceil(FRAME_SAMPLES);
        let mut out = Vec::new();
        for _ in 0..frames {
            out.extend(drain(&mut m, 1));
            m.set_loop_gain(id, 0.4, LOOP_RAMP_MS);
        }
        out.extend(drain(&mut m, 1));
        assert_eq!(*out.last().expect("frames"), 4_000, "settled on time");
    }

    /// A2: a new start replaces the loop at once, from sample 0: one copy, its fading tail cut.
    #[test]
    fn a_new_start_replaces_the_loop() {
        let mut m = Mixer::new();
        let first = m.start_loop(Arc::from(vec![9_000i16; 1_000]), 1.0);
        drain(&mut m, 1);
        m.stop_loop(first);
        drain(&mut m, 1);
        let ramp: Arc<[i16]> = Arc::from((0..2_000).map(|i| i as i16).collect::<Vec<_>>());
        m.start_loop(ramp.clone(), 1.0);
        let out = drain(&mut m, 2);
        assert_eq!(
            &out[..],
            &ramp[..2 * FRAME_SAMPLES],
            "the new loop alone, from 0"
        );
    }

    /// A3: the loop plays at its gain, under a cue played at the same time.
    #[test]
    fn a_loop_plays_at_its_gain_under_a_cue() {
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![8_000i16; 100]), 0.25);
        assert!(drain(&mut m, 1).iter().all(|s| *s == 2_000));
        m.play(SoundKind::Join);
        let cue = cue_samples(SoundKind::Join);
        let out = drain(&mut m, 1);
        for (k, s) in out.iter().enumerate() {
            assert_eq!(*s, cue[k].saturating_add(2_000), "sample {k}");
        }
    }

    /// The peak of a Join cue played through `m` at app gain `app`.
    fn cue_peak_at(app: f32) -> i16 {
        let mut m = Mixer::new();
        m.play(SoundKind::Join);
        let mut peak = 0i16;
        while let Some(f) = m.next_frame_at(app) {
            peak = peak.max(f.iter().map(|s| s.saturating_abs()).max().unwrap_or(0));
        }
        peak
    }

    #[test]
    fn the_app_volume_scales_cues_and_the_loop() {
        assert_eq!(gain_of(50), 0.5);
        assert_eq!(gain_of(100), 1.0);
        let full = cue_peak_at(1.0);
        let half = cue_peak_at(0.5);
        assert!(
            (i32::from(half) - i32::from(full) / 2).abs() <= 1,
            "{half} vs {full}"
        );
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![8_000i16; 1_000]), 1.0);
        let f = m.next_frame_at(0.5).expect("loop frame");
        assert!(f.iter().all(|s| *s == 4_000));
    }

    #[test]
    fn zero_app_volume_is_silent() {
        assert_eq!(gain_of(0), 0.0);
        assert_eq!(cue_peak_at(0.0), 0);
        let mut m = Mixer::new();
        m.start_ring();
        let mut any = 0i16;
        for _ in 0..300 {
            if let Some(f) = m.next_frame_at(0.0) {
                any = any.max(f.iter().map(|s| s.saturating_abs()).max().unwrap_or(0));
            }
        }
        assert_eq!(any, 0, "the ring is silent");
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![8_000i16; 1_000]), 1.0);
        assert!(m.next_frame_at(0.0).expect("frame").iter().all(|s| *s == 0));
        let run = m.shared_loop().expect("loop");
        assert!(run.claim(7).is_some());
        let mut out = [1i16; 20];
        assert_eq!(run.take_at(7, &mut out, 0.0).0, 20);
        assert!(out.iter().all(|s| *s == 0), "also in a call");
    }

    #[test]
    fn the_app_volume_scales_the_loop_in_a_call() {
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![8_000i16; 1_000]), 1.0);
        let run = m.shared_loop().expect("loop");
        assert!(run.claim(7).is_some());
        let mut out = [0i16; 20];
        assert_eq!(run.take_at(7, &mut out, 0.5).0, 20);
        assert!(out.iter().all(|s| *s == 4_000), "{out:?}");
        let mut out = [0i16; 20];
        assert_eq!(run.take_at(7, &mut out, 1.0).0, 20);
        assert!(out.iter().all(|s| *s == 8_000), "full volume is untouched");
    }
}
