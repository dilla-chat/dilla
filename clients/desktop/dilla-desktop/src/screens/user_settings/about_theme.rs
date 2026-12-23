//! The About theme (seasonal sounds spec A1–A8): a short tune that loops while You → About & updates is open.
//!
//! The file is `assets/music/about-theme.ogg`, embedded and decoded once ([`samples`]) with symphonia's gapless trim
//! into 48 kHz mono samples (the left channel; both are the same), exactly [`SAMPLES`] long, so the loop has no gap. It
//! plays in the sounds player's one loop slot (`voice_settings::sounds`), at [`GAIN`] times the window's output volume,
//! from sample 0 on every open, and fades out when About stops drawing ([`Playing`] is dropped with the view's keyed
//! state: another section, Settings closed, the window closed).
//!
//! It stays silent when the window's instance has "Call sounds" off. In a call (any running instance's call phase not
//! `Idle`) it plays at [`IN_CALL_GAIN_FACTOR`] times its normal gain (A4, Jonas 2026-12-19, replacing the ruling that
//! it is silent in a call): a call starting while it plays keeps it going and ramps its gain down over
//! [`sounds::LOOP_RAMP_MS`] (the tune does not restart), the call ending ramps it back up, and About opened in a call
//! starts at the in-call level. Only the instances running when About opens are watched: a call on an instance started
//! later, while About stays open, does not lower it (review M1). While a call runs, the call's feeder plays the loop
//! in the call's own speaker mix instead of the sounds player (`sounds::SharedLoop`, 2026-12-20), so the call's echo
//! canceller removes it from the microphone; it moves there and back at the same sample. It is the same all year (A5). A file that cannot be
//! read leaves About silent and is logged once (A6).

use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use dilla_client::Client;
use dilla_client::calls::CallPhase;
use dilla_client::state::AppState;
use gpui::{App, Entity, Task, Window};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::screens::notify;
use crate::screens::voice_settings::sounds;
use crate::slots::SlotCx;

/// The theme's length: 37.44 s at 48 kHz.
pub const SAMPLES: usize = 1_797_120;
/// The theme's level, times the window's output volume / 100 (A3).
pub const GAIN: f32 = 0.5;

/// The theme's level in a call, times its normal level: about -8 dB, faint on speakers and audible on a headset (A4).
pub const IN_CALL_GAIN_FACTOR: f32 = 0.4;

const OGG: &[u8] = include_bytes!("../../../../assets/music/about-theme.ogg");

/// The samples of an Ogg Vorbis file at 48 kHz, its first channel, with the stream's gapless trim applied.
pub fn decode(bytes: &[u8]) -> Result<Vec<i16>, &'static str> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions {
                enable_gapless: true,
                ..FormatOptions::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|_| "not an Ogg file")?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    if track.codec_params.sample_rate != Some(sounds::RATE) {
        return Err("not 48 kHz");
    }
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| "no decoder")?;
    let mut out = Vec::with_capacity(SAMPLES);
    let mut buffer: Option<SampleBuffer<i16>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(_) => return Err("a broken packet"),
        };
        if packet.track_id() != id {
            continue;
        }
        let decoded = decoder.decode(&packet).map_err(|_| "a broken frame")?;
        let channels = decoded.spec().channels.count().max(1);
        let frames = decoded.frames();
        if frames == 0 {
            // A packet the gapless trim emptied.
            continue;
        }
        let buf = match &mut buffer {
            Some(b) if b.capacity() >= frames * channels => b,
            _ => buffer.insert(SampleBuffer::new(frames as u64, *decoded.spec())),
        };
        buf.copy_interleaved_ref(decoded);
        out.extend(buf.samples().iter().step_by(channels));
    }
    if out.is_empty() {
        return Err("no samples");
    }
    Ok(out)
}

#[cfg(feature = "test-hooks")]
static DECODED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many times the shipped theme was decoded (feature `test-hooks`): once per run.
#[cfg(feature = "test-hooks")]
pub fn decode_count() -> usize {
    DECODED.load(std::sync::atomic::Ordering::Relaxed)
}

static THEME: OnceLock<Option<Arc<[i16]>>> = OnceLock::new();

/// The theme's samples, decoded once; `None` (logged once) when the file cannot be read. The first call decodes 37 s
/// of Vorbis: call it off the UI thread ([`AboutTheme`] does).
pub fn samples() -> Option<Arc<[i16]>> {
    THEME
        .get_or_init(|| {
            #[cfg(feature = "test-hooks")]
            DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match decode(OGG) {
                Ok(s) => Some(Arc::from(s)),
                // `reason` is a compiled-in `&'static str`, never decoder or file text.
                Err(reason) => {
                    log::warn!(
                        "dilla: the About music cannot be read ({reason}); About stays silent"
                    );
                    None
                }
            }
        })
        .clone()
}

/// Whether the theme may start: "Call sounds" is on (A4). A call only lowers it ([`call_gain`]).
pub fn may_play(call_sounds_on: bool) -> bool {
    call_sounds_on
}

/// The theme's gain: `base` (the level times the output volume), times [`IN_CALL_GAIN_FACTOR`] in a call (A4).
pub fn call_gain(base: f32, any_call: bool) -> f32 {
    if any_call {
        base * IN_CALL_GAIN_FACTOR
    } else {
        base
    }
}

/// Tests (feature `test-hooks`): the theme's samples instead of the shipped file's (a file that cannot be read: `None`).
#[cfg(feature = "test-hooks")]
pub struct TestSamples(pub Option<Arc<[i16]>>);

#[cfg(feature = "test-hooks")]
impl gpui::Global for TestSamples {}

/// Tests (feature `test-hooks`): "Call sounds" for a window with no client (a fixture's window has the defaults:
/// "Call sounds" on).
#[cfg(feature = "test-hooks")]
pub struct LocalCallSounds(pub bool);

#[cfg(feature = "test-hooks")]
impl gpui::Global for LocalCallSounds {}

/// Tests (feature `test-hooks`): the states of running instances, watched as a running client's are (a client needs a
/// server).
#[cfg(feature = "test-hooks")]
pub struct TestCalls(pub Vec<tokio::sync::watch::Receiver<Arc<AppState>>>);

#[cfg(feature = "test-hooks")]
impl gpui::Global for TestCalls {}

/// Tests (feature `test-hooks`): the window's instance preferences, read as a running client's are.
#[cfg(feature = "test-hooks")]
pub struct TestPrefs(pub HashMap<String, String>);

#[cfg(feature = "test-hooks")]
impl gpui::Global for TestPrefs {}

/// Tests (feature `test-hooks`): the decode takes this long (on the executor's clock), so a test sees About before it
/// ends.
#[cfg(feature = "test-hooks")]
pub struct TestDecodeDelay(pub std::time::Duration);

#[cfg(feature = "test-hooks")]
impl gpui::Global for TestDecodeDelay {}

fn start(samples: Arc<[i16]>, gain: f32) -> Playing {
    Playing {
        id: sounds::start_loop(samples, gain),
    }
}

/// The loop that plays: dropping it fades it out.
pub struct Playing {
    id: u64,
}

impl Playing {
    /// Ramps the loop to `gain` over [`sounds::LOOP_RAMP_MS`], without restarting it.
    fn set_gain(&self, gain: f32) {
        sounds::set_loop_gain(self.id, gain, sounds::LOOP_RAMP_MS);
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        sounds::stop_loop(self.id);
    }
}

/// The About view's keyed state: the theme while it plays, the decode it waits for, and the watches of the running
/// instances' calls. Only the instances running when About opens are watched; one started later while About stays
/// open does not lower the theme (review M1).
pub struct AboutTheme {
    playing: Option<Playing>,
    /// The theme's level out of a call: its gain times the window's output volume.
    base_gain: f32,
    /// A call in the window's own instance now (its state arrives through [`keep`]).
    window_call: bool,
    /// The running instances' states and the window's client, read again when the decode ends.
    states: Vec<tokio::sync::watch::Receiver<Arc<AppState>>>,
    client: Option<Rc<Client>>,
    _decode: Option<Task<()>>,
    _calls: Vec<Task<()>>,
}

fn in_call(state: &AppState) -> bool {
    state.voice.call.phase != CallPhase::Idle
}

/// "Call sounds" and the output volume of the window's instance. A window with no client (a fixture's) has the
/// defaults: "Call sounds" on (review M2).
fn instance_sounds(ctx: &SlotCx, cx: &App) -> (bool, u32) {
    let volume = match &ctx.client {
        Some(client) => client.voice_prefs().load().output_volume,
        None => ctx.state.voice_prefs.values.output_volume,
    };
    (call_sounds(ctx.client.as_ref(), cx), volume)
}

/// "Call sounds" of the window's instance now: its client's preferences, or the defaults with no client.
fn call_sounds(client: Option<&Rc<Client>>, cx: &App) -> bool {
    match client {
        Some(client) => notify::sounds(&client.prefs()).0,
        None => {
            let on = notify::sounds(&HashMap::<String, String>::new()).0;
            #[cfg(feature = "test-hooks")]
            let on = cx
                .try_global::<TestPrefs>()
                .map_or(on, |p| notify::sounds(&p.0).0);
            #[cfg(feature = "test-hooks")]
            let on = cx.try_global::<LocalCallSounds>().map_or(on, |l| l.0);
            let _ = cx;
            on
        }
    }
}

/// The running instances' states: their clients', and a test's.
fn running_states(cx: &App) -> Vec<tokio::sync::watch::Receiver<Arc<AppState>>> {
    #[allow(unused_mut)]
    let mut states: Vec<_> = crate::windows::running_instances(cx)
        .into_iter()
        .filter_map(|id| crate::windows::running_client(cx, id))
        .map(|client| client.state())
        .collect();
    #[cfg(feature = "test-hooks")]
    if let Some(test) = cx.try_global::<TestCalls>() {
        states.extend(test.0.iter().cloned());
    }
    states
}

/// The theme's samples now, when they are decoded already (or a test gives them at once); else `None`, and
/// [`decoding`] gets them.
fn ready_samples(cx: &App) -> Option<Option<Arc<[i16]>>> {
    #[cfg(feature = "test-hooks")]
    if let Some(test) = cx.try_global::<TestSamples>() {
        return (!cx.has_global::<TestDecodeDelay>()).then(|| test.0.clone());
    }
    let _ = cx;
    THEME.get().cloned()
}

/// The theme's samples, decoded off the UI thread.
fn decoding(cx: &App) -> Task<Option<Arc<[i16]>>> {
    #[cfg(feature = "test-hooks")]
    if let Some(delay) = cx.try_global::<TestDecodeDelay>() {
        let timer = cx.background_executor().timer(delay.0);
        let test = cx.try_global::<TestSamples>().map(|t| t.0.clone());
        return cx.background_executor().spawn(async move {
            timer.await;
            test.unwrap_or_else(samples)
        });
    }
    cx.background_executor().spawn(async { samples() })
}

impl AboutTheme {
    fn new(ctx: &SlotCx, cx: &mut gpui::Context<Self>) -> Self {
        let states = running_states(cx);
        let any_call = in_call(&ctx.state) || states.iter().any(|s| in_call(&s.borrow()));
        let (call_sounds, volume) = instance_sounds(ctx, cx);
        let base_gain = GAIN * volume as f32 / 100.0;
        let gain = call_gain(base_gain, any_call);
        // A test build plays only to an audio host a test gave: a fixture's About never sounds on the machine's speaker.
        let host_ok = !cfg!(any(test, feature = "test-hooks"))
            || crate::screens::voice_settings::audio_host_is_set();
        let mut playing = None;
        let mut decode = None;
        if host_ok && may_play(call_sounds) {
            match ready_samples(cx) {
                Some(samples) => playing = samples.map(|s| start(s, gain)),
                // The first open decodes off the UI thread; About draws meanwhile.
                None => {
                    let task = decoding(cx);
                    decode = Some(cx.spawn(async move |this, cx| {
                        let samples = task.await;
                        let _ = this
                            .update(cx, |theme: &mut AboutTheme, cx| theme.decoded(samples, cx));
                    }));
                }
            }
        }
        // A call starting or ending on any running instance moves the theme's gain, as long as About stays open.
        let calls = states
            .into_iter()
            .map(|mut state| {
                cx.spawn(async move |this, cx| {
                    loop {
                        if state.changed().await.is_err() {
                            break;
                        }
                        let _ = this.update(cx, |theme: &mut AboutTheme, _| theme.sync_gain());
                    }
                })
            })
            .collect();
        Self {
            playing,
            base_gain,
            window_call: in_call(&ctx.state),
            states: running_states(cx),
            client: ctx.client.clone(),
            _decode: decode,
            _calls: calls,
        }
    }

    /// Whether any running instance, or the window's own, is in a call now.
    fn any_call(&self) -> bool {
        self.window_call || self.states.iter().any(|s| in_call(&s.borrow()))
    }

    /// The theme's gain now: its level, lowered in a call ([`call_gain`]).
    fn gain(&self) -> f32 {
        call_gain(self.base_gain, self.any_call())
    }

    /// A call started or ended: the playing theme ramps to the gain now, and keeps playing.
    fn sync_gain(&mut self) {
        let gain = self.gain();
        if let Some(playing) = &self.playing {
            playing.set_gain(gain);
        }
    }

    /// The decode ended: the theme starts if "Call sounds" is still on, at the gain of the calls now.
    /// (About closed meanwhile dropped this state, and the decode's task with it.)
    fn decoded(&mut self, samples: Option<Arc<[i16]>>, cx: &App) {
        if self.playing.is_some() || !may_play(call_sounds(self.client.as_ref(), cx)) {
            return;
        }
        let gain = self.gain();
        self.playing = samples.map(|s| start(s, gain));
    }

    /// Whether the theme plays.
    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }
}

/// Keeps the theme going while the About view draws: its keyed state starts it once per open, and is dropped (fading
/// the theme out) when About stops drawing. The window's own state lowers it when a call starts there, and raises it
/// when the call ends.
pub fn keep(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Entity<AboutTheme> {
    let theme = window.use_keyed_state("about-theme", cx, |_, cx| AboutTheme::new(ctx, cx));
    let calling = in_call(&ctx.state);
    if theme.read(cx).window_call != calling {
        theme.update(cx, |t, _| {
            t.window_call = calling;
            t.sync_gain();
        });
    }
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A1: the shipped file decodes to exactly the loop's length (no gap at the loop point), at a level with headroom,
    /// and its end joins its start as smoothly as any two neighbours inside it.
    #[test]
    fn the_theme_decodes_to_the_exact_loop() {
        let s =
            decode(include_bytes!("../../../../assets/music/about-theme.ogg")).expect("decodes");
        assert_eq!(s.len(), SAMPLES);
        let peak = s
            .iter()
            .map(|x| f32::from(x.unsigned_abs()))
            .fold(0.0, f32::max)
            / f32::from(i16::MAX);
        assert!((0.3..=0.4).contains(&peak), "peak {peak}");
        let step = |a: i16, b: i16| (i32::from(a) - i32::from(b)).abs();
        let largest = s.windows(2).map(|w| step(w[0], w[1])).max().unwrap_or(0);
        assert!(
            step(s[SAMPLES - 1], s[0]) <= largest,
            "the loop point steps {} (largest inside: {largest})",
            step(s[SAMPLES - 1], s[0])
        );
        assert!(decode(b"junk").is_err());
    }

    #[test]
    fn may_play_and_call_gain_table() {
        assert!(may_play(true));
        assert!(!may_play(false), "Call sounds off");
        assert_eq!(IN_CALL_GAIN_FACTOR, 0.4);
        assert_eq!(call_gain(0.5, false), 0.5);
        assert!((call_gain(0.5, true) - 0.2).abs() < 1e-6, "in a call");
    }
}
