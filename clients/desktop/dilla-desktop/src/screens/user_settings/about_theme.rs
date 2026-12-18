//! The About theme (seasonal sounds spec A1–A8): a short tune that loops while You → About & updates is open.
//!
//! The file is `assets/music/about-theme.ogg`, embedded and decoded once ([`samples`]) with symphonia's gapless trim
//! into 48 kHz mono samples (the left channel; both are the same), exactly [`SAMPLES`] long, so the loop has no gap. It
//! plays in the sounds player's one loop slot (`voice_settings::sounds`), at [`GAIN`] times the window's output volume,
//! from sample 0 on every open, and fades out when About stops drawing ([`Playing`] is dropped with the view's keyed
//! state: another section, Settings closed, the window closed).
//!
//! It stays silent when the window's instance has "Call sounds" off, or any running instance is in a call; a call
//! starting while it plays stops it, and it does not start again until About is opened again (A4). It is the same all
//! year (A5). A file that cannot be read leaves About silent and is logged once (A6).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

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

/// The theme's samples, decoded once; `None` (logged once) when the file cannot be read.
pub fn samples() -> Option<Arc<[i16]>> {
    static THEME: OnceLock<Option<Arc<[i16]>>> = OnceLock::new();
    THEME
        .get_or_init(|| {
            #[cfg(feature = "test-hooks")]
            DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match decode(OGG) {
                Ok(s) => Some(Arc::from(s)),
                Err(why) => {
                    log::warn!("dilla: the About music cannot be read ({why}); About stays silent");
                    None
                }
            }
        })
        .clone()
}

/// Whether the theme may start: "Call sounds" is on and no running instance is in a call (A4).
pub fn may_play(call_sounds_on: bool, any_call: bool) -> bool {
    call_sounds_on && !any_call
}

/// Tests (feature `test-hooks`): the theme's samples instead of the shipped file's (a file that cannot be read: `None`).
#[cfg(feature = "test-hooks")]
pub struct TestSamples(pub Option<Arc<[i16]>>);

#[cfg(feature = "test-hooks")]
impl gpui::Global for TestSamples {}

/// Tests (feature `test-hooks`): "Call sounds" for a window with no client (a fixture's window keeps its sounds in the
/// section's own preferences, which start at the defaults).
#[cfg(feature = "test-hooks")]
pub struct LocalCallSounds(pub bool);

#[cfg(feature = "test-hooks")]
impl gpui::Global for LocalCallSounds {}

/// The loop that plays: dropping it fades it out.
pub struct Playing {
    id: u64,
}

impl Drop for Playing {
    fn drop(&mut self) {
        sounds::stop_loop(self.id);
    }
}

/// The About view's keyed state: the theme while it plays, and the watches of the running instances' calls.
pub struct AboutTheme {
    playing: Option<Playing>,
    _calls: Vec<Task<()>>,
}

fn in_call(state: &AppState) -> bool {
    state.voice.call.phase != CallPhase::Idle
}

/// "Call sounds" and the output volume of the window's instance (no client: the defaults the section starts from).
fn instance_sounds(ctx: &SlotCx, cx: &App) -> (bool, u32) {
    match &ctx.client {
        Some(client) => (
            notify::sounds(&client.prefs()).0,
            client.voice_prefs().load().output_volume,
        ),
        None => {
            let on = notify::sounds(&HashMap::<String, String>::new()).0;
            #[cfg(feature = "test-hooks")]
            let on = cx.try_global::<LocalCallSounds>().map_or(on, |l| l.0);
            let _ = cx;
            (on, ctx.state.voice_prefs.values.output_volume)
        }
    }
}

fn theme_samples(cx: &App) -> Option<Arc<[i16]>> {
    #[cfg(feature = "test-hooks")]
    if let Some(test) = cx.try_global::<TestSamples>() {
        return test.0.clone();
    }
    let _ = cx;
    samples()
}

impl AboutTheme {
    fn new(ctx: &SlotCx, cx: &mut gpui::Context<Self>) -> Self {
        let states: Vec<_> = crate::windows::running_instances(cx)
            .into_iter()
            .filter_map(|id| crate::windows::running_client(cx, id))
            .map(|client| client.state())
            .collect();
        let any_call = in_call(&ctx.state) || states.iter().any(|s| in_call(&s.borrow()));
        let (call_sounds, volume) = instance_sounds(ctx, cx);
        // A test build plays only to an audio host a test gave: a fixture's About never sounds on the machine's speaker.
        let host_ok = !cfg!(any(test, feature = "test-hooks"))
            || crate::screens::voice_settings::audio_host_is_set();
        let playing = if host_ok && may_play(call_sounds, any_call) {
            theme_samples(cx).map(|samples| Playing {
                id: sounds::start_loop(samples, GAIN * volume as f32 / 100.0),
            })
        } else {
            None
        };
        // The first call to start on any running instance stops the theme for as long as About stays open.
        let calls = states
            .into_iter()
            .map(|mut state| {
                cx.spawn(async move |this, cx| {
                    loop {
                        let calling = in_call(&state.borrow_and_update());
                        if calling {
                            let _ = this.update(cx, |theme: &mut AboutTheme, _| theme.stop());
                            break;
                        }
                        if state.changed().await.is_err() {
                            break;
                        }
                    }
                })
            })
            .collect();
        Self {
            playing,
            _calls: calls,
        }
    }

    /// Fades the theme out; it does not start again while About stays open.
    fn stop(&mut self) {
        self.playing = None;
    }

    /// Whether the theme plays.
    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }
}

/// Keeps the theme going while the About view draws: its keyed state starts it once per open, and is dropped (fading
/// the theme out) when About stops drawing. The window's own state stops it when a call starts there.
pub fn keep(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Entity<AboutTheme> {
    let theme = window.use_keyed_state("about-theme", cx, |_, cx| AboutTheme::new(ctx, cx));
    if in_call(&ctx.state) && theme.read(cx).playing() {
        theme.update(cx, |t, _| t.stop());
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
    fn may_play_table() {
        assert!(may_play(true, false));
        assert!(!may_play(false, false), "Call sounds off");
        assert!(!may_play(true, true), "in a call");
        assert!(!may_play(false, true));
    }
}
