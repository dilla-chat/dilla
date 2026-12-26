//! The speaker: mixes every remote audio source into one 48 kHz mono stream for the output device
//! and hands every rendered frame to the audio processing module as the echo reference
//! ([`crate::apm::Apm::process_render`]), so the microphone's echo canceller hears what the
//! speaker plays.
//!
//! The device callback is real-time: it neither allocates nor takes a lock a network or worker
//! thread takes. Each remote source has its own preallocated SPSC [`Ring`] in a fixed pool (the
//! callback reads them; the map from source key to slot is only touched by the threads that push
//! and remove), and the mixed output goes to a render ring that the worker thread drains into the
//! APM, so the APM's mutex is never taken in the callback.
//!
//! The device stream lives on the worker thread (cpal's streams are not `Send` everywhere). When
//! the output device goes away the worker moves to the system default and sends
//! [`MediaEvent::DevicesChanged`], or [`MediaEvent::SpeakerLost`] when there is none. A stream that failed after it
//! ran [`SETTLED`](devices::SETTLED) while its device is still there (a restarted sound server) is opened again, and
//! nothing is said: a picked device on itself, System default when it opens on the device it was on. One that dies
//! sooner falls back to System default with a notice.
//!
//! A call's speaker ([`Speaker::open_waiting`]) never fails for want of a device: a picked one that cannot be opened
//! (at the join or on a switch) gives way to the system default with one [`MediaEvent::SpeakerNotOpened`]; with none (a
//! machine with no output, or one that lost its last), it plays nowhere as beta.5's call did, keeps every source
//! drained so nothing queues up, and opens the system default as soon as one appears. Whichever device plays feeds the
//! call's echo canceller its reference.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedSender;

use crate::MediaError;
use crate::apm::Apm;
use crate::capture::{same_device, settled};
use crate::devices::{self, AudioHost, DeviceId, Running};
use crate::noise::{FRAME_SAMPLES, RATE};
use crate::ring::Ring;
use crate::{MediaEvent, Side};

/// The most a source may queue: 200 ms. A source that delivers faster than the device plays (a
/// burst after a stall) loses its oldest samples instead of adding delay.
const MAX_QUEUED: usize = RATE as usize / 5;
/// How many remote sources can play at once; one more is dropped with a warning.
pub const SLOTS: usize = 16;
/// How many of the [`SLOTS`] only voices may take (final review M3): a sound takes a slot only while fewer than
/// `SLOTS - VOICE_RESERVE` sources play ([`PlayoutSink::has_free_sound_slot`]), so a voice that arrives after sounds
/// filled their share still plays.
pub const VOICE_RESERVE: usize = 4;
/// The mixing step: the callback works in chunks of this size on the stack.
const CHUNK: usize = 1024;
/// How often the worker moves the render reference into the APM and reads the stream's latency.
const TICK: Duration = Duration::from_millis(5);
/// How often a speaker with no device tries the system default again.
const RETRY: Duration = Duration::from_secs(1);

struct Slot {
    ring: Ring,
    active: AtomicBool,
    /// Set when the source ended; the callback empties the ring and then resets it. A slot is
    /// handed to a new source only once this is false again, so a new source's first samples are
    /// never emptied with the old one's (the clear-versus-first-push race).
    clear: AtomicBool,
    /// The source's gain (f32 bits): its person's volume, 1.0 by default.
    gain: AtomicU32,
    /// The loudest RMS (f32 bits, 0 to 1) of what the callback played of this source since the last
    /// [`PlayoutSink::take_played`], after its gain: what the speaking ring reads ([`crate::speaking`]). A positive
    /// f32's bits order as the number does, so the callback keeps the maximum with one `fetch_max`.
    played: AtomicU32,
    /// The loudest RMS (f32 bits) of what was pushed for this source since the last reading, before any gain: the frames
    /// that reached the speaker decoded, whether or not they play (a deafened speaker, a person at 0 %, no output
    /// device). Written by [`PlayoutSink::push`], never by the callback.
    decoded: AtomicU32,
}

impl Slot {
    /// The loudest of the slot's two levels since the last reading; both start over.
    fn take_level(&self) -> f32 {
        let played = f32::from_bits(self.played.swap(0, Ordering::AcqRel));
        let decoded = f32::from_bits(self.decoded.swap(0, Ordering::AcqRel));
        played.max(decoded)
    }
}

/// The most a source is amplified: 200 % of the person's volume times 200 % of the output volume.
pub const MAX_GAIN: f32 = 4.0;

struct Pool {
    slots: Vec<Slot>,
    /// Source key to slot. Taken by `push` and `remove` only, never by the audio callback; it also
    /// serialises the producers, so each ring has one at a time.
    keys: Mutex<Keys>,
    deafened: AtomicBool,
}

#[derive(Default)]
struct Keys {
    slots: HashMap<String, usize>,
    /// The sources refused for want of a slot: each is warned about once, not per frame.
    refused: std::collections::HashSet<String>,
    /// Each source's gain group ([`PlayoutSink::group`]): a person's voice, or their stream's sound.
    /// Kept after the source ends (a resubscribed track keeps its key; a call has few).
    groups: HashMap<String, String>,
    /// Each gain group's gain ([`PlayoutSink::set_gain`]); a group without one plays at 1.0.
    gains: HashMap<String, f32>,
    /// The device whose speaking ring each source lights ([`PlayoutSink::lights`]): a remote device's microphone and its
    /// screen share's sound. A source without one (a soundboard sound, the About theme) lights nobody. Kept after the
    /// source ends, as `groups`.
    rings: HashMap<String, String>,
    /// The slots of ringed sources removed ([`PlayoutSink::remove`]) whose levels the ring has not read since the
    /// callback emptied them, and the device each lights: a burst mixed just before its stream ended still lights.
    draining: HashMap<usize, String>,
    /// Levels of removed sources folded in before their slot was read (it was handed to a new source), by device.
    carry: HashMap<String, f32>,
    /// The devices whose ring goes dark at once ([`PlayoutSink::remove_unverified`]).
    dark: std::collections::BTreeSet<String>,
}

impl Keys {
    fn gain_of(&self, source: &str) -> f32 {
        self.groups
            .get(source)
            .and_then(|g| self.gains.get(g))
            .copied()
            .unwrap_or(1.0)
    }
}

/// Where decoded remote audio goes. Cheap to clone; every clone feeds the same speaker.
#[derive(Clone)]
pub struct PlayoutSink {
    pool: Arc<Pool>,
    /// The recording sink's log ([`PlayoutSink::recording`]); `None` for every other sink.
    #[cfg(any(test, feature = "testing"))]
    recorder: Option<Recorder>,
}

/// One call a recording sink saw ([`PlayoutSink::recording`]).
#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Debug, PartialEq)]
pub enum SinkCall {
    /// [`PlayoutSink::push`] of `samples` samples.
    Push { source: String, samples: usize },
    /// [`PlayoutSink::remove`].
    Remove(String),
    /// [`PlayoutSink::group`].
    Group { source: String, group: String },
    /// [`PlayoutSink::set_gain`], with the gain as asked (before the clamp).
    Gain { group: String, gain: f32 },
}

/// The log of a recording sink: every call, in order. Cheap to clone; clones share the log.
#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Vec<SinkCall>>>);

#[cfg(any(test, feature = "testing"))]
impl Recorder {
    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<SinkCall> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn log(&self, call: SinkCall) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(call);
    }
}

impl Default for PlayoutSink {
    fn default() -> Self {
        Self {
            pool: Arc::new(Pool {
                slots: (0..SLOTS)
                    .map(|_| Slot {
                        ring: Ring::new(2 * MAX_QUEUED),
                        active: AtomicBool::new(false),
                        clear: AtomicBool::new(false),
                        gain: AtomicU32::new(1.0f32.to_bits()),
                        played: AtomicU32::new(0),
                        decoded: AtomicU32::new(0),
                    })
                    .collect(),
                keys: Mutex::new(Keys::default()),
                deafened: AtomicBool::new(false),
            }),
            #[cfg(any(test, feature = "testing"))]
            recorder: None,
        }
    }
}

impl PlayoutSink {
    /// Tests: a working sink (it mixes as any other) that also logs every [`push`](Self::push),
    /// [`remove`](Self::remove), [`group`](Self::group) and [`set_gain`](Self::set_gain) to the [`Recorder`].
    #[cfg(any(test, feature = "testing"))]
    pub fn recording() -> (PlayoutSink, Recorder) {
        let recorder = Recorder::default();
        let sink = PlayoutSink {
            recorder: Some(recorder.clone()),
            ..PlayoutSink::default()
        };
        (sink, recorder)
    }

    #[cfg(any(test, feature = "testing"))]
    fn record(&self, call: impl FnOnce() -> SinkCall) {
        if let Some(r) = &self.recorder {
            r.log(call());
        }
    }

    /// Queues 48 kHz mono samples of one remote source (any stable key: device and track).
    pub fn push(&self, source: &str, samples: &[i16]) {
        #[cfg(any(test, feature = "testing"))]
        self.record(|| SinkCall::Push {
            source: source.to_owned(),
            samples: samples.len(),
        });
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        let index = match keys.slots.get(source) {
            Some(i) => *i,
            None => {
                let free = (0..SLOTS).find(|i| {
                    !keys.slots.values().any(|u| u == i)
                        && !self.pool.slots[*i].clear.load(Ordering::Acquire)
                });
                let Some(i) = free else {
                    if keys.refused.insert(source.to_owned()) {
                        log::warn!(
                            "dilla-media: more than {SLOTS} remote sources: one is not played"
                        );
                    }
                    return;
                };
                keys.refused.remove(source);
                // What the slot's last source played and the ring has not read yet stays that source's device's.
                let level = self.pool.slots[i].take_level();
                if let Some(device) = keys.draining.remove(&i) {
                    let carried = keys.carry.entry(device).or_insert(0.0);
                    *carried = carried.max(level);
                }
                let gain = keys.gain_of(source);
                self.pool.slots[i]
                    .gain
                    .store(gain.to_bits(), Ordering::Release);
                self.pool.slots[i].active.store(true, Ordering::Release);
                keys.slots.insert(source.to_owned(), i);
                i
            }
        };
        let slot = &self.pool.slots[index];
        slot.ring.push(samples);
        if keys.rings.contains_key(source) {
            let rms = crate::room::frame_rms(samples);
            slot.decoded.fetch_max(rms.to_bits(), Ordering::AcqRel);
        }
    }

    /// Whether a new source would get a slot now, as [`push`](Self::push) looks for one: a slot the device callback has
    /// not yet emptied after a [`remove`](Self::remove) is still taken.
    pub fn has_free_slot(&self) -> bool {
        let keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        (0..SLOTS).any(|i| {
            !keys.slots.values().any(|u| *u == i)
                && !self.pool.slots[i].clear.load(Ordering::Acquire)
        })
    }

    /// Whether a new sound may take a slot now: a slot is free ([`has_free_slot`](Self::has_free_slot)) and fewer than
    /// `SLOTS - VOICE_RESERVE` sources hold one, so the last [`VOICE_RESERVE`] stay for voices.
    pub fn has_free_sound_slot(&self) -> bool {
        let keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.slots.len() < SLOTS - VOICE_RESERVE
            && (0..SLOTS).any(|i| {
                !keys.slots.values().any(|u| *u == i)
                    && !self.pool.slots[i].clear.load(Ordering::Acquire)
            })
    }

    /// Forgets a source (its track ended): its slot is emptied by the device callback and then
    /// free again. What it played before is still read by the ring ([`take_played`](Self::take_played)), so its
    /// device's ring keeps its hold.
    pub fn remove(&self, source: &str) {
        self.forget(source, false);
    }

    /// [`remove`](Self::remove) for a source whose device is no longer verified: its device's ring goes dark at the
    /// next reading, held or not.
    pub fn remove_unverified(&self, source: &str) {
        self.forget(source, true);
    }

    fn forget(&self, source: &str, dark: bool) {
        #[cfg(any(test, feature = "testing"))]
        self.record(|| SinkCall::Remove(source.to_owned()));
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.refused.remove(source);
        if let Some(i) = keys.slots.remove(source) {
            let slot = &self.pool.slots[i];
            slot.active.store(false, Ordering::Release);
            slot.clear.store(true, Ordering::Release);
            if let Some(device) = keys.rings.get(source).cloned() {
                if dark {
                    slot.take_level();
                    keys.dark.insert(device);
                } else {
                    keys.draining.insert(i, device);
                }
            }
        }
    }

    /// Puts `source` in the gain group `group` (a person's voice or their stream's sound, any stable
    /// key): it plays at that group's gain from now on.
    pub fn group(&self, source: &str, group: &str) {
        #[cfg(any(test, feature = "testing"))]
        self.record(|| SinkCall::Group {
            source: source.to_owned(),
            group: group.to_owned(),
        });
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.groups.insert(source.to_owned(), group.to_owned());
        let gain = keys.gain_of(source);
        if let Some(i) = keys.slots.get(source) {
            self.pool.slots[*i]
                .gain
                .store(gain.to_bits(), Ordering::Release);
        }
    }

    /// Makes `source` light `device`'s speaking ring whenever it plays over the line ([`take_played`](Self::take_played)).
    pub fn lights(&self, source: &str, device: &str) {
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.rings.insert(source.to_owned(), device.to_owned());
    }

    /// The speaking ring's reading ([`crate::speaking::Played`]): each device with a ringed source
    /// ([`lights`](Self::lights)) in the speaker, or one removed since the last reading, and the loudest 10 ms of any of
    /// them since then: what the callback played after gain, or what was pushed before gain, whichever is louder. So a
    /// verified device's audio lights its ring whether or not it plays here (deafened, at 0 %, no output device).
    /// Soundboard sounds and the theme have no ring and are never read. Every maximum starts over; the devices of
    /// [`remove_unverified`](Self::remove_unverified) are said once in `dark`.
    pub fn take_played(&self, out: &mut crate::speaking::Played) {
        out.levels.clear();
        out.dark.clear();
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        let keys = &mut *keys;
        let mut note = |device: &String, level: f32| {
            let max = out.levels.entry(device.clone()).or_insert(0.0);
            *max = max.max(level);
        };
        for (source, i) in &keys.slots {
            let level = self.pool.slots[*i].take_level();
            if let Some(device) = keys.rings.get(source) {
                note(device, level);
            }
        }
        keys.draining.retain(|i, device| {
            let slot = &self.pool.slots[*i];
            // Once the callback emptied the slot nothing more is measured in it: this is its last reading.
            let emptied = !slot.clear.load(Ordering::Acquire);
            note(device, slot.take_level());
            !emptied
        });
        for (device, level) in keys.carry.drain() {
            note(&device, level);
        }
        std::mem::swap(&mut out.dark, &mut keys.dark);
    }

    /// Plays every source of `group` at `gain` (0 is silence, 1 as received, at most [`MAX_GAIN`]):
    /// the per-person volume (call/volume.ts `gainOf`).
    pub fn set_gain(&self, group: &str, gain: f32) {
        #[cfg(any(test, feature = "testing"))]
        self.record(|| SinkCall::Gain {
            group: group.to_owned(),
            gain,
        });
        let gain = if gain.is_finite() {
            gain.clamp(0.0, MAX_GAIN)
        } else {
            1.0
        };
        let mut keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        if gain == 1.0 {
            keys.gains.remove(group);
        } else {
            keys.gains.insert(group.to_owned(), gain);
        }
        for (source, i) in &keys.slots {
            if keys.groups.get(source).is_some_and(|g| g == group) {
                self.pool.slots[*i]
                    .gain
                    .store(gain.to_bits(), Ordering::Release);
            }
        }
    }

    /// How many samples of `source` are queued and not yet mixed; `None` while it holds no slot. Read-only: what the
    /// device callback has played of a source is what was pushed less this (the About theme's handover, dilla-desktop).
    pub fn queued(&self, source: &str) -> Option<usize> {
        let keys = self.pool.keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.slots
            .get(source)
            .map(|i| self.pool.slots[*i].ring.len())
    }

    /// How many sources hold a slot (tests).
    pub fn sources(&self) -> usize {
        self.pool
            .keys
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .len()
    }

    /// Mutes or unmutes every source (deafen): the callback still drains the rings, so nothing
    /// queues up meanwhile, but plays silence.
    pub fn set_deafened(&self, on: bool) {
        self.pool.deafened.store(on, Ordering::Release);
    }

    /// Drops everything every source has queued (a speaker with no device: nothing plays, so nothing may wait to play
    /// late). Only for a sink nothing mixes meanwhile: it consumes the rings as the device callback would.
    fn discard(&self) {
        for slot in &self.pool.slots {
            slot.ring.skip(usize::MAX);
            if slot.clear.load(Ordering::Acquire) {
                slot.clear.store(false, Ordering::Release);
            }
        }
    }

    /// Mixes the next `out.len()` samples of every source, clamped. Real-time safe: no allocation
    /// and no lock.
    ///
    /// Each source's level of what it played (the RMS of the samples taken, after gain) is kept for the speaking ring
    /// ([`take_played`](Self::take_played)); a device callback asks for 10 ms at a time, so it is a 10 ms frame's.
    /// Nothing is measured while deafened: nothing plays.
    pub fn mix(&self, out: &mut [i16]) {
        let deafened = self.pool.deafened.load(Ordering::Acquire);
        for part in out.chunks_mut(CHUNK) {
            let mut acc = [0i32; CHUNK];
            let mut tmp = [0i16; CHUNK];
            for slot in &self.pool.slots {
                if slot.clear.load(Ordering::Acquire) {
                    slot.ring.skip(usize::MAX);
                    // Reset only once the ring is empty: the slot is free from here.
                    slot.clear.store(false, Ordering::Release);
                }
                if !slot.active.load(Ordering::Acquire) {
                    continue;
                }
                let excess = slot.ring.len().saturating_sub(MAX_QUEUED);
                if excess > 0 {
                    slot.ring.skip(excess);
                }
                let n = slot.ring.pop(&mut tmp[..part.len()]);
                let gain = f32::from_bits(slot.gain.load(Ordering::Acquire));
                if gain == 1.0 {
                    for (a, s) in acc.iter_mut().zip(&tmp[..n]) {
                        *a += i32::from(*s);
                    }
                } else {
                    for (a, s) in acc.iter_mut().zip(&tmp[..n]) {
                        *a += (f32::from(*s) * gain) as i32;
                    }
                }
                // `gain > 0` also keeps a -0.0 gain's sign bit out of the maximum's bits.
                if n > 0 && !deafened && gain > 0.0 {
                    let sum: f32 = tmp[..n]
                        .iter()
                        .map(|s| {
                            let x = f32::from(*s) / 32768.0;
                            x * x
                        })
                        .sum();
                    let rms = (sum / n as f32).sqrt() * gain;
                    slot.played.fetch_max(rms.to_bits(), Ordering::AcqRel);
                }
            }
            if deafened {
                acc = [0; CHUNK];
            }
            for (o, a) in part.iter_mut().zip(acc) {
                *o = a.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            }
        }
    }
}

enum Ctl {
    Lost(u64),
    Switch(Option<DeviceId>, mpsc::SyncSender<Result<(), MediaError>>),
    Stop,
}

pub struct Speaker {
    sink: PlayoutSink,
    ctl: mpsc::Sender<Ctl>,
    worker: Option<JoinHandle<()>>,
    playing: Arc<AtomicBool>,
}

struct Worker {
    host: Arc<dyn AudioHost>,
    sink: PlayoutSink,
    apm: Apm,
    ctl: mpsc::Sender<Ctl>,
    events: Option<UnboundedSender<MediaEvent>>,
    /// The speaker the person picked (`None`: System default), whether or not it is the one open now: after a loss it
    /// is tried first.
    picked: Option<DeviceId>,
    generation: u64,
    stream: Option<Box<dyn Running>>,
    /// When the current stream opened, on the host's clock: a loss after [`SETTLED`](devices::SETTLED) may reopen
    /// silently.
    opened_at: Instant,
    /// What the callback rendered, waiting to become the APM's echo reference.
    reference: Arc<Ring>,
    /// A device stream is open.
    playing: Arc<AtomicBool>,
    /// With no stream: when the system default was last tried, and whether its return is said
    /// ([`MediaEvent::DevicesChanged`], after a loss that said [`MediaEvent::SpeakerLost`]).
    retry: Option<(Instant, bool)>,
}

impl Worker {
    fn open(&mut self, device: Option<&DeviceId>) -> Result<(), MediaError> {
        self.stream = None;
        self.generation += 1;
        let generation = self.generation;
        let sink = self.sink.clone();
        let reference = Arc::new(Ring::new(32 * FRAME_SAMPLES));
        self.reference = reference.clone();
        let source = Box::new(move |out: &mut [i16]| {
            sink.mix(out);
            // Full means the worker is behind; the reference loses the newest samples.
            reference.push(out);
        });
        let ctl = self.ctl.clone();
        let on_lost = Box::new(move || {
            let _ = ctl.send(Ctl::Lost(generation));
        });
        let opened = self.host.open_output(device, source, on_lost);
        self.playing.store(opened.is_ok(), Ordering::Release);
        let stream = self.stream.insert(opened?);
        // The echo canceller reads this device's latency from now on, before the open (or the switch) returns.
        self.apm.set_render_latency_ms(stream.latency_ms());
        self.opened_at = self.host.now();
        Ok(())
    }

    /// A call's speaker on `device`: one that cannot be opened gives way to the system default, which says so
    /// ([`MediaEvent::SpeakerNotOpened`]). Fails only when the default cannot be opened either.
    fn open_or_default(&mut self, device: Option<&DeviceId>) -> Result<(), MediaError> {
        match self.open(device) {
            Err(e) if device.is_some() => {
                log::warn!(
                    "dilla-media: speaker unavailable ({}); using the default",
                    e.code()
                );
                self.open(None)?;
                self.send(MediaEvent::SpeakerNotOpened);
                Ok(())
            }
            other => other,
        }
    }

    /// With no device: the sources are drained as a device would (nothing queues up, nothing is
    /// played), and the system default is tried again every [`RETRY`].
    fn wait_for_device(&mut self) {
        let Some((tried, announce)) = self.retry else {
            return;
        };
        // Everything queued is dropped, not drained a tick's worth at a time: a tick is only as regular as the OS's
        // timers (macOS coalesces them well past 5 ms), and what was not drained would play late once a device opened.
        self.sink.discard();
        if tried.elapsed() < RETRY {
            return;
        }
        match self.open(None) {
            Ok(()) => {
                log::info!("dilla-media: an output device appeared: playing again");
                self.retry = None;
                if announce {
                    self.send(MediaEvent::DevicesChanged(Side::Output));
                }
            }
            Err(_) => self.retry = Some((Instant::now(), announce)),
        }
    }

    fn send(&self, e: MediaEvent) {
        if let Some(events) = &self.events {
            let _ = events.send(e);
        }
    }

    /// Moves what was played into the APM, a frame at a time, and passes the stream's latency on.
    fn feed_reference(&self, frame: &mut [i16; FRAME_SAMPLES]) {
        if let Some(stream) = &self.stream {
            self.apm.set_render_latency_ms(stream.latency_ms());
        }
        while self.reference.len() >= FRAME_SAMPLES {
            self.reference.pop(frame);
            if let Err(e) = self.apm.process_render(frame) {
                log::warn!("dilla-media: echo reference ({})", e.code());
            }
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Ctl>, waits: bool) {
        let mut frame = [0i16; FRAME_SAMPLES];
        loop {
            match rx.recv_timeout(TICK) {
                Ok(Ctl::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Ok(Ctl::Switch(device, reply)) => {
                    self.picked = device.clone();
                    let opened = if waits {
                        self.open_or_default(device.as_ref())
                    } else {
                        self.open(device.as_ref())
                    };
                    if opened.is_ok() {
                        self.retry = None;
                    } else if waits && self.retry.is_none() {
                        self.retry = Some((Instant::now(), false));
                    }
                    let _ = reply.send(opened);
                }
                Ok(Ctl::Lost(g)) if g == self.generation => {
                    // The device is gone, or the default it was on moved (no failure, no notice): the system default
                    // takes over. A restarted sound server fails every stream while every device stays: a picked
                    // speaker that ran `SETTLED` is opened again first, and back on it nothing failed and nothing is
                    // said. One that died sooner is not tried again (final re-review M-A). System default that opens
                    // again on the device it was on is the same return, and says nothing either.
                    let followed = self.stream.as_ref().is_some_and(|s| s.followed());
                    let before = self
                        .stream
                        .as_ref()
                        .and_then(|s| s.opened().map(str::to_owned));
                    let settled = settled(self.host.now(), self.opened_at);
                    let picked = if followed || !settled {
                        None
                    } else {
                        self.picked.clone()
                    };
                    let reopened = picked.is_some_and(|d| self.open(Some(&d)).is_ok());
                    if !reopened {
                        match self.open(None) {
                            Ok(()) if followed => self.send(MediaEvent::DefaultFollowed),
                            Ok(())
                                if self.picked.is_none()
                                    && settled
                                    && same_device(before.as_deref(), self.stream.as_deref()) => {}
                            Ok(()) => self.send(MediaEvent::DevicesChanged(Side::Output)),
                            Err(e) => {
                                log::warn!(
                                    "dilla-media: no speaker after a device loss ({})",
                                    e.code()
                                );
                                self.send(MediaEvent::SpeakerLost);
                                if waits {
                                    self.retry = Some((Instant::now(), true));
                                }
                            }
                        }
                    }
                }
                Ok(Ctl::Lost(_)) => {}
            }
            self.wait_for_device();
            self.feed_reference(&mut frame);
        }
    }
}

impl Speaker {
    /// Opens `device` (`None`: the system default) on the system host with an echo reference of
    /// its own (use [`Speaker::open_with`] to share a call's [`Apm`]).
    pub fn open(device: Option<DeviceId>) -> Result<Speaker, MediaError> {
        Self::open_with(devices::system(), Apm::default(), None, device)
    }

    pub fn open_with(
        host: Arc<dyn AudioHost>,
        apm: Apm,
        events: Option<UnboundedSender<MediaEvent>>,
        device: Option<DeviceId>,
    ) -> Result<Speaker, MediaError> {
        Self::start(host, apm, events, device, false)
    }

    /// As [`open_with`](Speaker::open_with) for a call: no output device (none at all, or none
    /// left after a loss) is not a failure. The speaker then plays nowhere, as beta.5's call did,
    /// with no echo reference, and opens the system default once one appears; until then
    /// [`is_playing`](Speaker::is_playing) is false. Fails only when its thread cannot start.
    pub fn open_waiting(
        host: Arc<dyn AudioHost>,
        apm: Apm,
        events: Option<UnboundedSender<MediaEvent>>,
        device: Option<DeviceId>,
    ) -> Result<Speaker, MediaError> {
        Self::start(host, apm, events, device, true)
    }

    fn start(
        host: Arc<dyn AudioHost>,
        apm: Apm,
        events: Option<UnboundedSender<MediaEvent>>,
        device: Option<DeviceId>,
        waits: bool,
    ) -> Result<Speaker, MediaError> {
        let sink = PlayoutSink::default();
        let playing = Arc::new(AtomicBool::new(false));
        let worker_playing = playing.clone();
        let (ctl, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_sink = sink.clone();
        let worker_ctl = ctl.clone();
        let handle = std::thread::Builder::new()
            .name("dilla-playout".into())
            .spawn(move || {
                // Built here: the stream it will own is not `Send`.
                let mut worker = Worker {
                    host,
                    sink: worker_sink,
                    apm,
                    ctl: worker_ctl,
                    events,
                    picked: device.clone(),
                    generation: 0,
                    stream: None,
                    opened_at: Instant::now(),
                    reference: Arc::new(Ring::new(2)),
                    playing: worker_playing,
                    retry: None,
                };
                let first = if waits {
                    worker.open_or_default(device.as_ref())
                } else {
                    worker.open(device.as_ref())
                };
                let opened = match first {
                    Err(e) if waits => {
                        log::warn!(
                            "dilla-media: no output device ({}): playing nowhere",
                            e.code()
                        );
                        worker.retry = Some((Instant::now(), false));
                        Ok(())
                    }
                    other => other,
                };
                let failed = opened.is_err();
                let _ = ready_tx.send(opened);
                if !failed {
                    worker.run(rx, waits);
                }
            })
            .map_err(|e| MediaError::Audio(e.to_string()))?;
        ready_rx
            .recv()
            .map_err(|_| MediaError::Audio("the playout thread ended".into()))??;
        Ok(Speaker {
            sink,
            ctl,
            worker: Some(handle),
            playing,
        })
    }

    /// An output device is open (false while a waiting speaker has none).
    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }

    /// Where remote audio is pushed.
    pub fn sink(&self) -> PlayoutSink {
        self.sink.clone()
    }

    /// Plays on another output device (`None`: the system default). Blocks until the worker has
    /// switched: call it from a blocking context. A call's speaker ([`open_waiting`](Speaker::open_waiting)) gives
    /// way to the system default when `device` cannot be opened, and says so.
    pub fn switch(&self, device: Option<DeviceId>) -> Result<(), MediaError> {
        self.request_switch(device)?.wait()
    }

    /// Queues a switch with the worker now, without waiting for it: switches apply in the order they were requested,
    /// however late their callers wait. [`SpeakerSwitchReply::wait`] blocks until it is done.
    pub fn request_switch(
        &self,
        device: Option<DeviceId>,
    ) -> Result<SpeakerSwitchReply, MediaError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.ctl
            .send(Ctl::Switch(device, tx))
            .map_err(|_| MediaError::Closed)?;
        Ok(SpeakerSwitchReply(rx))
    }
}

/// A queued switch's answer ([`Speaker::request_switch`]).
pub struct SpeakerSwitchReply(mpsc::Receiver<Result<(), MediaError>>);

impl SpeakerSwitchReply {
    /// Blocks until the worker switched.
    pub fn wait(self) -> Result<(), MediaError> {
        self.0.recv().map_err(|_| MediaError::Closed)?
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Stop);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_sink_logs_every_call_in_order() {
        let (sink, recorder) = PlayoutSink::recording();
        sink.group("sound:ab", "soundboard");
        sink.set_gain("soundboard", 0.8);
        sink.push("sound:ab", &[1000; 480]);
        sink.remove("sound:ab");
        assert_eq!(
            recorder.calls(),
            vec![
                SinkCall::Group {
                    source: "sound:ab".into(),
                    group: "soundboard".into()
                },
                SinkCall::Gain {
                    group: "soundboard".into(),
                    gain: 0.8
                },
                SinkCall::Push {
                    source: "sound:ab".into(),
                    samples: 480
                },
                SinkCall::Remove("sound:ab".into()),
            ]
        );
        // A working sink: what is pushed is mixed, at its group's gain.
        let (sink, _) = PlayoutSink::recording();
        sink.group("a", "g");
        sink.set_gain("g", 0.5);
        sink.push("a", &[1000; 4]);
        let mut out = [0i16; 4];
        sink.mix(&mut out);
        assert_eq!(out, [500; 4]);
        // A plain sink has no recorder.
        assert!(PlayoutSink::default().recorder.is_none());
    }

    /// Every log line of this test binary, kept for the assertions (installed once).
    fn captured() -> &'static Mutex<Vec<String>> {
        struct Capture(&'static Mutex<Vec<String>>);
        impl log::Log for Capture {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }
            fn log(&self, record: &log::Record) {
                self.0
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(record.args().to_string());
            }
            fn flush(&self) {}
        }
        static LINES: std::sync::OnceLock<&'static Mutex<Vec<String>>> = std::sync::OnceLock::new();
        LINES.get_or_init(|| {
            let lines: &'static Mutex<Vec<String>> = Box::leak(Box::new(Mutex::new(Vec::new())));
            if log::set_boxed_logger(Box::new(Capture(lines))).is_ok() {
                log::set_max_level(log::LevelFilter::Trace);
            }
            lines
        })
    }

    /// Fix round 1 (I1): a slot being emptied is not free, as `push` sees it.
    #[test]
    fn a_slot_still_being_emptied_is_not_free() {
        let sink = PlayoutSink::default();
        for i in 0..SLOTS {
            sink.push(&format!("s{i}"), &[0; 4]);
        }
        assert!(!sink.has_free_slot());
        sink.remove("s0");
        assert_eq!(sink.sources(), SLOTS - 1);
        assert!(!sink.has_free_slot(), "the callback has not emptied it yet");
        sink.mix(&mut [0; 4]);
        assert!(sink.has_free_slot());
    }

    /// Final review M3: sounds stop taking slots at `SLOTS - VOICE_RESERVE` sources, and a voice still gets one of the
    /// reserved slots.
    #[test]
    fn sounds_leave_the_reserve_to_voices() {
        let sink = PlayoutSink::default();
        for i in 0..SLOTS - VOICE_RESERVE - 1 {
            sink.push(&format!("s{i}"), &[0; 4]);
        }
        assert!(sink.has_free_sound_slot());
        sink.push("sound:last", &[0; 4]);
        assert!(!sink.has_free_sound_slot(), "the sound share is full");
        assert!(sink.has_free_slot(), "the reserve is still free");
        for i in 0..VOICE_RESERVE {
            sink.push(&format!("voice{i}"), &[0; 4]);
        }
        assert_eq!(sink.sources(), SLOTS, "voices take the reserve");
    }

    /// Fix round 1 (I1): a source refused for want of a slot is said, but never named: a sound's key carries a user
    /// id, a voice's a device id.
    #[test]
    fn a_refused_source_is_never_named_in_the_log() {
        let lines = captured();
        let sink = PlayoutSink::default();
        for i in 0..SLOTS {
            sink.push(&format!("voice{i}"), &[0; 4]);
        }
        sink.push("sound:5ec2e7", &[0; 4]);
        let lines = lines.lock().unwrap_or_else(|p| p.into_inner());
        assert!(
            lines.iter().any(|l| l.contains("remote sources")),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("5ec2e7")), "{lines:?}");
    }

    /// A host with one output device that the test drives: it keeps the callback the speaker opened on it.
    #[derive(Default)]
    struct OneOutput(Mutex<Option<devices::OutputSource>>);

    struct Open;

    impl Running for Open {}

    impl AudioHost for OneOutput {
        fn list(&self) -> devices::DeviceList {
            devices::DeviceList::default()
        }

        fn open_input(
            &self,
            _: Option<&DeviceId>,
            _: devices::InputSink,
            _: devices::OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            Err(MediaError::Audio("no microphone".into()))
        }

        fn open_output(
            &self,
            _: Option<&DeviceId>,
            source: devices::OutputSource,
            _: devices::OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            *self.0.lock().unwrap() = Some(source);
            Ok(Box::new(Open))
        }
    }

    /// How long the callback may take to return before the test calls it stuck. A stall bound, not a budget: the test
    /// is over as soon as the callback returns, and only a callback that waits for the lock ever gets this far. A
    /// callback that returns late (it sleeps, waits a while for another lock, or does too much) fails
    /// `the_playout_callback_never_blocks_and_stays_within_its_cpu_budget` in tests/audio.rs, on Linux.
    const STUCK: Duration = Duration::from_secs(30);

    /// PR #304's CI flake (macOS, job 159642770735). This was a timing test in tests/audio.rs: pushers spun on every
    /// other core while each of 500 callbacks had to return within 5 ms of wall-clock time, and one took 6.5 ms (in PR
    /// #183, 12.8 ms). It timed the scheduler: the pushers, the test and the speaker's worker are more threads than a
    /// 3-core runner has cores. Reproduced on Linux on three shared CPUs, every slow callback had run for under 0.2 ms
    /// and spent the rest runnable, taken off its CPU; none had blocked on anything.
    ///
    /// The property needs no clock. A pusher holds the source map for the whole of its `push`. The test holds it the
    /// same way and runs the callback the speaker opened on the device: one that took that lock could not return
    /// before the test lets go of it, so its return is the proof, however loaded the machine is.
    #[test]
    fn the_playout_callback_never_waits_for_a_pusher() {
        let device = Arc::new(OneOutput::default());
        let speaker = Speaker::open_with(device.clone(), Apm::default(), None, None).unwrap();
        let sink = speaker.sink();
        sink.push("voice", &[1000; FRAME_SAMPLES]);
        let mut callback = device.0.lock().unwrap().take().unwrap();
        // A pusher in the middle of its push: it holds the map until the callback has returned.
        let pushing = sink.pool.keys.lock().unwrap();
        let (returned_tx, returned) = mpsc::channel();
        let device_thread = std::thread::spawn(move || {
            let mut out = [0i16; FRAME_SAMPLES];
            callback(&mut out);
            let _ = returned_tx.send(out);
        });
        let played = returned.recv_timeout(STUCK);
        drop(pushing);
        device_thread.join().unwrap();
        let played = played.expect("the playout callback waited for the lock a pusher holds");
        assert!(
            played.iter().all(|s| *s == 1000),
            "the callback played what was queued"
        );
    }
}
