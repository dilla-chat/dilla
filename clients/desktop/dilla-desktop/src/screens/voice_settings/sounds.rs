//! The call sounds, played through dilla-media's `Speaker` (Task 19): the join and leave sounds are Dilla's own files
//! (`assets/sounds/join.wav` and `leave.wav`, Task 17), the ring is synthesised (packages/web/src/call/sounds.ts
//! `Sounds`). The instance's state observer (`ring::effects::watch_instance`) plays the join and leave sounds
//! (`screens::voice::cues` decides them) and the ring. Whether a sound may play at all (the settings, deafened, one's
//! own join or leave, busy or quiet rings, Do Not Disturb) is the caller's decision, as on the web
//! (screens/voice/useSounds.tsx): this module only plays.
//!
//! The two files are 16-bit PCM, mono, 48 kHz (as the speaker takes them), embedded and read once, at the first play
//! ([`cue_samples`]), played as authored. The ring is a few triangle tones under 300 ms, shaped by a 5 ms attack and
//! release so none clicks: [`RING`] and [`PEAK`] are the table of sounds.ts and [`synth_ping`] makes the samples.
//! [`Mixer`] schedules them and the [`Player`] thread feeds the
//! speaker, which it opens on the first sound and closes after a few quiet seconds.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dilla_media::devices::{AudioHost, DeviceId};
use dilla_media::noise::FRAME_SAMPLES;
use dilla_media::playout::{PlayoutSink, Speaker};
use gpui::App;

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

/// Dilla's join sound, as authored.
const JOIN_WAV: &[u8] = include_bytes!("../../../../assets/sounds/join.wav");
/// Dilla's leave sound, as authored.
const LEAVE_WAV: &[u8] = include_bytes!("../../../../assets/sounds/leave.wav");
/// The cues of a share and a camera starting or stopping, as authored.
const SHARE_ON_WAV: &[u8] = include_bytes!("../../../../assets/sounds/share-on.wav");
const SHARE_OFF_WAV: &[u8] = include_bytes!("../../../../assets/sounds/share-off.wav");
const CAMERA_ON_WAV: &[u8] = include_bytes!("../../../../assets/sounds/camera-on.wav");
const CAMERA_OFF_WAV: &[u8] = include_bytes!("../../../../assets/sounds/camera-off.wav");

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

/// The samples of a join or leave sound, decoded once at the first play. Own and others' joins and leaves share them.
pub fn cue_samples(kind: SoundKind) -> &'static [i16] {
    static JOIN: OnceLock<Vec<i16>> = OnceLock::new();
    static LEAVE: OnceLock<Vec<i16>> = OnceLock::new();
    static SHARE_ON: OnceLock<Vec<i16>> = OnceLock::new();
    static SHARE_OFF: OnceLock<Vec<i16>> = OnceLock::new();
    static CAMERA_ON: OnceLock<Vec<i16>> = OnceLock::new();
    static CAMERA_OFF: OnceLock<Vec<i16>> = OnceLock::new();
    let (cell, wav) = match kind {
        SoundKind::Join => (&JOIN, JOIN_WAV),
        SoundKind::Leave => (&LEAVE, LEAVE_WAV),
        SoundKind::ShareOn => (&SHARE_ON, SHARE_ON_WAV),
        SoundKind::ShareOff => (&SHARE_OFF, SHARE_OFF_WAV),
        SoundKind::CameraOn => (&CAMERA_ON, CAMERA_ON_WAV),
        SoundKind::CameraOff => (&CAMERA_OFF, CAMERA_OFF_WAV),
    };
    cell.get_or_init(|| {
        decode_wav(wav).unwrap_or_else(|why| {
            log::warn!("dilla: a cue sound cannot be read ({why}); it plays nothing");
            Vec::new()
        })
    })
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

/// The scheduler: what is queued to play, cut into the 10 ms frames the speaker is fed. It owns no clock; the caller
/// takes a frame every 10 ms.
pub struct Mixer {
    queued: VecDeque<i16>,
    ring: Option<RingRun>,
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
        }
    }

    /// Plays a join or leave sound now (what still plays is cut: the new sound replaces it; a running ring goes on with its next ping).
    pub fn play(&mut self, kind: SoundKind) {
        self.queued.clear();
        self.queued.extend(cue_samples(kind).iter().copied());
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

    /// Nothing is queued and no ping is still to come.
    pub fn idle(&self) -> bool {
        self.queued.is_empty() && self.ring.is_none()
    }

    /// The next 10 ms, or `None` while idle.
    pub fn next_frame(&mut self) -> Option<[i16; FRAME_SAMPLES]> {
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
        if self.queued.is_empty() {
            return None;
        }
        let mut frame = [0i16; FRAME_SAMPLES];
        for slot in &mut frame {
            match self.queued.pop_front() {
                Some(s) => *slot = s,
                None => break,
            }
        }
        Some(frame)
    }
}

enum Cmd {
    Play(SoundKind),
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
            log::warn!("dilla: the sounds thread did not start: {e}");
        }
        Player { tx }
    }

    pub fn play(&self, kind: SoundKind) {
        let _ = self.tx.send(Cmd::Play(kind));
    }

    pub fn start_ring(&self) {
        let _ = self.tx.send(Cmd::StartRing);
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
                Cmd::Play(kind) => mixer.play(kind),
                Cmd::StartRing => mixer.start_ring(),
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
        match mixer.next_frame() {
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
                                    "dilla: the sounds' speaker is missing ({e}); playing on the system default"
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
                        Err(e) if !warned => log::warn!("dilla: the sounds have no speaker: {e}"),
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

/// Plays a join or leave sound.
pub fn play(kind: SoundKind, _cx: &mut App) {
    with_player(|p| p.play(kind));
}

/// Starts the ring (2 pings every 2 s, at most 15 times).
pub fn start_ring(_cx: &mut App) {
    with_player(Player::start_ring);
}

/// Stops the ring.
pub fn stop_ring(_cx: &mut App) {
    with_player(Player::stop_ring);
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Dilla's files: mono, 16-bit PCM, 48 kHz (`decode_wav` refuses anything else, so it is checked here, never at run
    /// time), a short cue (0.25 to 0.45 s), played as authored: not silent, audible (peak at least 0.15) and below full
    /// scale (peak under 0.5). The bounds are properties, not one file's numbers, so a new sound set (the pixel set is
    /// 0.32 s and 0.35 s, peaks 0.24 and 0.26) passes as long as it is a short, audible cue with headroom.
    #[test]
    fn the_cue_buffers_come_from_the_files() {
        for (kind, wav) in [
            (SoundKind::Join, JOIN_WAV),
            (SoundKind::Leave, LEAVE_WAV),
            (SoundKind::ShareOn, SHARE_ON_WAV),
            (SoundKind::ShareOff, SHARE_OFF_WAV),
            (SoundKind::CameraOn, CAMERA_ON_WAV),
            (SoundKind::CameraOff, CAMERA_OFF_WAV),
        ] {
            let decoded = decode_wav(wav).expect("the shipped file is mono 16-bit PCM at 48 kHz");
            assert_eq!(cue_samples(kind), decoded.as_slice(), "{kind:?}");
            assert!(
                (ms(250)..=ms(450)).contains(&decoded.len()),
                "{kind:?}: {} samples",
                decoded.len()
            );
            assert!(rms(&decoded) > 0.0, "{kind:?} is not silent");
            let p = peak(&decoded);
            assert!(p >= 0.15, "{kind:?}: peak {p} is too quiet");
            assert!(p < 0.5, "{kind:?}: peak {p}, headroom kept");
        }
        assert_ne!(cue_samples(SoundKind::Join), cue_samples(SoundKind::Leave));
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
        // Every frame of the cue sounds but at most its two edges (a fade in or out can round to silence).
        assert!(played + 2 >= total, "played {played} of {total}");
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
}
