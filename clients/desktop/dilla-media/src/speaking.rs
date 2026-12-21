//! The speaking ring: lit whenever a participant's audio is played (Jonas, 2026-12-20: "people are sending audio
//! without being lit up with a green ring, this cannot happen").
//!
//! One rule for every ring, the own one included: a 10 ms frame at or over [`RING_RMS`] lights it at once, and it goes
//! dark [`RING_HOLD_MS`] after the last such frame. A remote device's frames are measured as the speaker mixes them,
//! after the person's and the output's gain ([`crate::playout::PlayoutSink::take_played`]), over every stream it
//! plays (its microphone and its screen share's sound), so whatever reaches the speaker over the line lights the
//! person. The own ring measures each 10 ms frame the microphone sends, after the gate and the mute.
//!
//! The line is -60 dBFS: a closed gate sends exact zeros, which the encoder's DTX sends as no packet, so anything
//! decoded over it is what someone's gate passed. The comfort noise and concealment the decoder makes in a closed
//! gate's silence stay under it (tests/call.rs `dtx_silence_decodes_under_ring_rms`), so no ring is held on by them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The RMS (0 to 1) of a 10 ms frame that lights the ring: -60 dBFS.
pub const RING_RMS: f32 = 0.001;
/// How long a ring stays lit after its last frame at or over [`RING_RMS`].
pub const RING_HOLD_MS: f64 = 300.0;

/// One ring: on at the first frame at or over [`RING_RMS`], off [`RING_HOLD_MS`] after the last one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    /// When (ms, on the caller's clock) the last frame at or over the line came.
    last_loud: Option<f64>,
}

impl Hold {
    /// Takes the level of what was played or sent at `now_ms`; answers whether the ring is lit.
    pub fn update(&mut self, level: f32, now_ms: f64) -> bool {
        if level >= RING_RMS {
            self.last_loud = Some(now_ms);
        }
        self.is_on(now_ms)
    }

    /// Whether the ring is lit at `now_ms`.
    pub fn is_on(&self, now_ms: f64) -> bool {
        self.last_loud.is_some_and(|t| now_ms - t < RING_HOLD_MS)
    }
}

/// The remote rings: one [`Hold`] per device, fed with the loudest frame each device played since the last reading
/// (every stream of the device at once, so its microphone and its screen share's sound aggregate by max).
#[derive(Debug, Default)]
pub struct RingDetector {
    devices: HashMap<String, Hold>,
}

impl RingDetector {
    /// Takes one reading (`played`: each device with a stream in the speaker, and the loudest 10 ms it played since the
    /// last reading, after gain; 0 for none) at `now_ms`; answers the devices lit. A device with no stream left in the
    /// speaker (its tracks ended, or it is no longer verified) goes dark at once: nothing of it can play any more.
    pub fn update(&mut self, played: &BTreeMap<String, f32>, now_ms: f64) -> BTreeSet<String> {
        self.devices.retain(|d, _| played.contains_key(d));
        for (device, level) in played {
            self.devices
                .entry(device.clone())
                .or_default()
                .update(*level, now_ms);
        }
        self.devices
            .iter()
            .filter(|(_, h)| h.is_on(now_ms))
            .map(|(d, _)| d.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::FRAME_SAMPLES;
    use crate::playout::PlayoutSink;

    /// A 10 ms frame of a 440 Hz sine whose RMS is `dbfs`.
    fn frame_at(dbfs: f32) -> Vec<i16> {
        let amp = 10f32.powf(dbfs / 20.0) * 2f32.sqrt() * 32768.0;
        (0..FRAME_SAMPLES)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                (amp * (t * 440.0 * std::f32::consts::TAU).sin()) as i16
            })
            .collect()
    }

    /// Plays `frames` (one per source, as the reader pushes them) through `sink` as the device callback does, 10 ms of
    /// output, and answers the reading the ring takes.
    fn play(sink: &PlayoutSink, frames: &[(&str, Vec<i16>)]) -> BTreeMap<String, f32> {
        for (source, frame) in frames {
            sink.push(source, frame);
        }
        sink.mix(&mut [0i16; FRAME_SAMPLES]);
        let mut played = BTreeMap::new();
        sink.take_played(&mut played);
        played
    }

    fn sink_with(sources: &[(&str, &str)]) -> PlayoutSink {
        let sink = PlayoutSink::default();
        for (source, device) in sources {
            sink.lights(source, device);
        }
        sink
    }

    #[test]
    fn one_loud_10ms_frame_lights_for_300ms() {
        let sink = sink_with(&[("aa:mic", "aa")]);
        let mut ring = RingDetector::default();
        let silent = vec![0i16; FRAME_SAMPLES];
        let lit = ring.update(&play(&sink, &[("aa:mic", frame_at(-20.0))]), 0.0);
        assert_eq!(
            lit,
            BTreeSet::from(["aa".to_owned()]),
            "lit by its one frame"
        );
        for ms in (10..300).step_by(10) {
            let played = play(&sink, &[("aa:mic", silent.clone())]);
            assert!(
                ring.update(&played, f64::from(ms)).contains("aa"),
                "held at {ms} ms"
            );
        }
        let played = play(&sink, &[("aa:mic", silent)]);
        assert!(ring.update(&played, 300.0).is_empty(), "dark 300 ms on");
    }

    /// R1: the dishwasher a gate let through at -55 dBFS is heard, so it lights.
    #[test]
    fn a_frame_at_minus_55_dbfs_lights() {
        let sink = sink_with(&[("aa:mic", "aa")]);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("aa:mic", frame_at(-55.0))]), 0.0)
                .contains("aa")
        );
        // Under the line nothing lights: -66 dBFS at 100 %.
        let sink = sink_with(&[("bb:mic", "bb")]);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("bb:mic", frame_at(-66.0))]), 0.0)
                .is_empty()
        );
    }

    /// R3: a loud microphone and a silent screen share's sound of one device, their frames interleaved: the device
    /// stays lit, as the loudest of its streams says.
    #[test]
    fn mic_and_screen_audio_aggregate_by_max() {
        let sink = sink_with(&[("aa:mic", "aa"), ("aa:screen", "aa")]);
        let mut ring = RingDetector::default();
        let silent = vec![0i16; FRAME_SAMPLES];
        for n in 0..50u32 {
            let ms = f64::from(n) * 10.0;
            let frames = if n % 2 == 0 {
                vec![("aa:screen", silent.clone()), ("aa:mic", frame_at(-30.0))]
            } else {
                vec![("aa:mic", frame_at(-30.0)), ("aa:screen", silent.clone())]
            };
            let played = play(&sink, &frames);
            assert_eq!(played.len(), 1, "one reading per device");
            assert!(ring.update(&played, ms).contains("aa"), "lit at {ms} ms");
        }
        // The screen share's sound alone lights the person too.
        let sink = sink_with(&[("bb:mic", "bb"), ("bb:screen", "bb")]);
        let mut ring = RingDetector::default();
        let played = play(
            &sink,
            &[("bb:mic", silent.clone()), ("bb:screen", frame_at(-30.0))],
        );
        assert!(ring.update(&played, 0.0).contains("bb"));
    }

    /// R4: what is played is measured, after the person's and the output's gain: a -66 dBFS frame at 400 % plays at
    /// -54 dBFS and lights; at 0 % nothing plays and nothing lights.
    #[test]
    fn gain_is_applied_before_the_threshold() {
        let sink = sink_with(&[("aa:mic", "aa")]);
        sink.group("aa:mic", "aa:voice");
        sink.set_gain("aa:voice", 4.0);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("aa:mic", frame_at(-66.0))]), 0.0)
                .contains("aa")
        );
        let sink = sink_with(&[("bb:mic", "bb")]);
        sink.group("bb:mic", "bb:voice");
        sink.set_gain("bb:voice", 0.0);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("bb:mic", frame_at(-10.0))]), 0.0)
                .is_empty()
        );
    }

    /// A device whose streams all left the speaker goes dark at once, held or not; a source that lights nobody (a
    /// sound) is never read.
    #[test]
    fn a_device_with_no_stream_left_goes_dark_at_once() {
        let sink = sink_with(&[("aa:mic", "aa")]);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("aa:mic", frame_at(-20.0))]), 0.0)
                .contains("aa")
        );
        sink.remove("aa:mic");
        let played = play(&sink, &[]);
        assert!(played.is_empty());
        assert!(ring.update(&played, 10.0).is_empty());
        let played = play(&sink, &[("sound:ab", frame_at(-10.0))]);
        assert!(played.is_empty(), "a sound lights no device: {played:?}");
    }

    #[test]
    fn the_hold_lights_at_once_and_ends_300_ms_after_the_last_loud_frame() {
        let mut h = Hold::default();
        assert!(!h.update(0.0, 0.0));
        assert!(!h.update(RING_RMS * 0.99, 10.0));
        assert!(h.update(RING_RMS, 20.0), "at the line: lit at once");
        assert!(h.update(0.0, 310.0));
        assert!(
            h.update(RING_RMS * 4.0, 310.0),
            "a new loud frame restarts the hold"
        );
        assert!(h.update(0.0, 609.0));
        assert!(!h.update(0.0, 610.0));
    }
}
