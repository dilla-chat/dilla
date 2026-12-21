//! The speaking ring: lit whenever a participant's microphone is heard (Jonas, 2026-12-20: "people are sending audio
//! without being lit up with a green ring, this cannot happen"; 2026-12-21: rings are the microphone's only, a screen
//! share's sound lights nobody).
//!
//! One rule for every ring, the own one included: a 10 ms frame at or over [`RING_RMS`] lights it at once, and it goes
//! dark [`RING_HOLD_MS`] after the last such frame. A remote device's microphone frames are measured both as the speaker
//! mixes them, after the person's and the output's gain, and as they reach the speaker decoded, before any gain
//! ([`crate::playout::PlayoutSink::take_played`]); the louder counts. So whatever the speaker plays over the line lights
//! the person, and so does a verified device heard while this device is deafened, has them at 0 % or has no output
//! device. The own ring measures each 10 ms frame the microphone sends, after the gate and the mute.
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

/// One reading of the speaker for the rings ([`crate::playout::PlayoutSink::take_played`]).
#[derive(Clone, Debug, Default)]
pub struct Played {
    /// Each device with a microphone stream in the speaker (or one that left it since the last reading), and the
    /// loudest 10 ms of it since then; 0 for none.
    pub levels: BTreeMap<String, f32>,
    /// The devices whose ring goes dark now, held or not: they are no longer verified.
    pub dark: BTreeSet<String>,
}

/// The remote rings: one [`Hold`] per device, fed with the loudest microphone frame each device had since the last
/// reading (every microphone stream of the device at once, aggregated by max).
#[derive(Debug, Default)]
pub struct RingDetector {
    devices: HashMap<String, Hold>,
}

impl RingDetector {
    /// Takes one reading at `now_ms`; answers the devices lit. A device whose stream ended keeps the rest of its hold
    /// (what it played was heard); one in `dark` (no longer verified) goes dark at once.
    pub fn update(&mut self, played: &Played, now_ms: f64) -> BTreeSet<String> {
        for (device, level) in &played.levels {
            self.devices
                .entry(device.clone())
                .or_default()
                .update(*level, now_ms);
        }
        for device in &played.dark {
            self.devices.remove(device);
        }
        self.devices.retain(|_, h| h.is_on(now_ms));
        self.devices.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::FRAME_SAMPLES;
    use crate::playout::PlayoutSink;
    use dilla_core::sframe::Slot;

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
    fn play(sink: &PlayoutSink, frames: &[(&str, Vec<i16>)]) -> Played {
        for (source, frame) in frames {
            sink.push(source, frame);
        }
        sink.mix(&mut [0i16; FRAME_SAMPLES]);
        read(sink)
    }

    fn read(sink: &PlayoutSink) -> Played {
        let mut played = Played::default();
        sink.take_played(&mut played);
        played
    }

    /// A sink whose sources are registered as the call does ([`crate::room::lights_a_ring`]): `(source, device, slot)`.
    fn sink_with(sources: &[(&str, &str, Slot)]) -> PlayoutSink {
        let sink = PlayoutSink::default();
        for (source, device, slot) in sources {
            if crate::room::lights_a_ring(*slot) {
                sink.lights(source, device);
            }
        }
        sink
    }

    fn mic(source: &'static str, device: &'static str) -> (&'static str, &'static str, Slot) {
        (source, device, Slot::Microphone)
    }

    #[test]
    fn one_loud_10ms_frame_lights_for_300ms() {
        let sink = sink_with(&[mic("aa:mic", "aa")]);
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
        let sink = sink_with(&[mic("aa:mic", "aa")]);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("aa:mic", frame_at(-55.0))]), 0.0)
                .contains("aa")
        );
        // Under the line nothing lights: -66 dBFS at 100 %.
        let sink = sink_with(&[mic("bb:mic", "bb")]);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("bb:mic", frame_at(-66.0))]), 0.0)
                .is_empty()
        );
    }

    /// Jonas, 2026-12-21: rings are the microphone's. A loud screen share's sound with a silent microphone plays, but
    /// the person's ring stays dark.
    #[test]
    fn a_loud_screen_share_with_a_silent_mic_lights_nothing() {
        let sink = sink_with(&[mic("aa:mic", "aa"), ("aa:screen", "aa", Slot::ScreenAudio)]);
        let mut ring = RingDetector::default();
        let silent = vec![0i16; FRAME_SAMPLES];
        for n in 0..50u32 {
            sink.push("aa:mic", &silent);
            sink.push("aa:screen", &frame_at(-20.0));
            let mut out = [0i16; FRAME_SAMPLES];
            sink.mix(&mut out);
            assert_ne!(out, [0; FRAME_SAMPLES], "the share's sound plays");
            let lit = ring.update(&read(&sink), f64::from(n) * 10.0);
            assert!(lit.is_empty(), "lit at {} ms by the share's sound", n * 10);
        }
    }

    /// R3: a loud microphone and a silent screen share's sound of one device, their frames interleaved: the share
    /// neither resets nor dims the microphone's ring.
    #[test]
    fn a_silent_screen_share_never_dims_a_loud_mic() {
        let sink = sink_with(&[mic("aa:mic", "aa"), ("aa:screen", "aa", Slot::ScreenAudio)]);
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
            assert_eq!(played.levels.len(), 1, "one reading per device");
            assert!(ring.update(&played, ms).contains("aa"), "lit at {ms} ms");
        }
    }

    /// R4: what is played is measured after the person's and the output's gain: a -66 dBFS frame at 400 % plays at
    /// -54 dBFS and lights. A person at 0 % plays nothing here, but their decoded voice still lights their ring
    /// (controller ruling, fix round 1: a ring follows what was heard from them, played here or not).
    #[test]
    fn gain_is_applied_before_the_threshold() {
        let sink = sink_with(&[mic("aa:mic", "aa")]);
        sink.group("aa:mic", "aa:voice");
        sink.set_gain("aa:voice", 4.0);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("aa:mic", frame_at(-66.0))]), 0.0)
                .contains("aa")
        );
        let sink = sink_with(&[mic("bb:mic", "bb")]);
        sink.group("bb:mic", "bb:voice");
        sink.set_gain("bb:voice", 0.0);
        let mut ring = RingDetector::default();
        assert!(
            ring.update(&play(&sink, &[("bb:mic", frame_at(-10.0))]), 0.0)
                .contains("bb"),
            "at 0 %: still lit by what was decoded"
        );
    }

    /// A device whose stream ended keeps the rest of its hold; one no longer verified goes dark at once, held or not.
    /// A source that lights nobody (a sound) is never read.
    #[test]
    fn an_ended_stream_keeps_its_hold_and_an_unverified_one_goes_dark_at_once() {
        let sink = sink_with(&[mic("aa:mic", "aa"), mic("bb:mic", "bb")]);
        let mut ring = RingDetector::default();
        let lit = ring.update(
            &play(
                &sink,
                &[("aa:mic", frame_at(-20.0)), ("bb:mic", frame_at(-20.0))],
            ),
            0.0,
        );
        assert_eq!(lit.len(), 2);
        sink.remove("aa:mic");
        sink.remove_unverified("bb:mic");
        let played = play(&sink, &[]);
        assert_eq!(played.dark, BTreeSet::from(["bb".to_owned()]));
        let lit = ring.update(&played, 10.0);
        assert_eq!(lit, BTreeSet::from(["aa".to_owned()]), "aa held, bb dark");
        assert!(ring.update(&play(&sink, &[]), 290.0).contains("aa"));
        assert!(ring.update(&play(&sink, &[]), 300.0).is_empty());
        let played = play(&sink, &[("sound:ab", frame_at(-10.0))]);
        assert!(
            played.levels.is_empty(),
            "a sound lights no device: {played:?}"
        );
    }

    /// Fix round 1 (3): a burst mixed just before its stream ended (the sender left, a microphone republish) lights the
    /// ring and holds it 300 ms, though the ring reads it only after the end; also when the slot was already handed to
    /// a new source before the ring's reading.
    #[test]
    fn a_burst_mixed_just_before_its_stream_ends_still_lights_for_300_ms() {
        let silent = vec![0i16; FRAME_SAMPLES];
        for reused in [false, true] {
            let sink = sink_with(&[mic("aa:mic", "aa"), mic("bb:mic", "bb")]);
            let mut ring = RingDetector::default();
            sink.push("aa:mic", &frame_at(-20.0));
            sink.mix(&mut [0i16; FRAME_SAMPLES]);
            sink.remove("aa:mic");
            sink.mix(&mut [0i16; FRAME_SAMPLES]);
            if reused {
                // The callback emptied the slot, and a new source takes it before the ring reads.
                sink.push("bb:mic", &silent);
            }
            let lit = ring.update(&read(&sink), 0.0);
            assert!(lit.contains("aa"), "reused {reused}: the burst lights");
            assert!(!lit.contains("bb"));
            for ms in (10..300).step_by(10) {
                let lit = ring.update(&play(&sink, &[]), f64::from(ms));
                assert!(lit.contains("aa"), "reused {reused}: held at {ms} ms");
            }
            assert!(ring.update(&play(&sink, &[]), 300.0).is_empty());
        }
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
