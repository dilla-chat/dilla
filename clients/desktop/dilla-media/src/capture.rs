//! The microphone: a `cpal` input (48 kHz mono, cut into 10 ms frames) through the audio processing
//! module (echo cancellation against what the speaker plays, gain control, high-pass filter and,
//! for `Standard`, the standard noise suppressor) and, for `Enhanced`, DeepFilterNet3 after it.
//! The processed frames go to whoever feeds the call's `NativeAudioSource`
//! ([`Mic::take_frames`]), each with its level ahead of the suppressor and gain control ([`MicFrame::level_db`]) and RNNoise's voice probability for voice activity ([`crate::voice`]): of the processed
//! frame for `Off` and `Standard`, of the frame ahead of DeepFilterNet3 for `Enhanced`: after the audio processing
//! module (echo cancellation, gain control, high-pass filter, no suppressor), as the web client's deepfilter-worker.ts
//! took it on the browser's capture with its echo cancellation and gain control and without noise suppression.
//!
//! The device callback is real-time: it only writes the samples and when they came into a
//! preallocated SPSC [`StampedRing`] (a full ring drops them: a stalled worker never blocks the callback). The worker
//! thread, which also owns the device stream (cpal's streams are not `Send` everywhere), polls the
//! ring every few milliseconds and does all the processing.
//!
//! Visible fallbacks, never silent ones:
//! - `Enhanced` without a loadable model runs `Standard` and sends
//!   [`MediaEvent::EnhancedUnavailable`]; `Off` loads no model;
//! - an enhanced frame that fails is silenced (never passed on un-suppressed) and
//!   [`MediaEvent::EnhancedFailed`] is sent once per mode;
//! - a device that is gone (unplugged, or never there) moves capture to the system default and
//!   sends one [`MediaEvent::DevicesChanged`]; with no default either, [`MediaEvent::MicLost`]. A
//!   stream that failed after it ran [`SETTLED`] while its device is still there (a restarted sound
//!   server) is opened again, and nothing is said: a picked device on itself, System default when it
//!   opens on the device it was on. One that dies sooner falls back to System default with a notice.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{Receiver, UnboundedReceiver, UnboundedSender};

use crate::MediaError;
use crate::apm::{Apm, ApmFlags};
use crate::backlog::{self, Backlog, Producer, StampedRing};
use crate::devices::{self, AudioHost, DeviceId, Running, SETTLED};
use crate::noise::{FRAME_SAMPLES, ModelLoader, NoiseMode, NoiseProcessor, embedded_model};
use crate::voice::{MicFrame, Voice, VoiceDetector};
use crate::{MediaEvent, Side};

/// Capacity of the device-to-worker ring: 1 s. Beyond it new samples are dropped (the worker fell
/// behind) rather than the delay growing.
const RING_SAMPLES: usize = 48_000;
/// Taken off the moment a frame's samples were captured, for what a host leaves out of a delivery's latency. The wavering
/// of that reading needs none (`backlog.rs`, `Arrivals`), nor do the stages' own delays ([`APM_REACH`]).
const CAPTURED_MARGIN: Duration = Duration::from_millis(10);
/// How many frames before the newest one are still heard in what the audio processing gives out: its filters and the
/// standard suppressor's overlap hold up to 20 ms.
const APM_REACH: usize = 2;
/// The same with the enhanced suppressor after it: its overlap and its filter over five frames reach 60 ms back, into
/// frames that hold what the audio processing did.
const ENHANCED_REACH: usize = 6 + APM_REACH;
/// Processed frames waiting for the consumer.
const OUTPUT_FRAMES: usize = 100;
/// How often the worker empties the ring and reads the stream's latency.
const TICK: Duration = Duration::from_millis(5);

/// What a microphone runs on.
#[derive(Clone)]
pub struct CaptureConfig {
    pub host: Arc<dyn AudioHost>,
    /// Shared with the call's [`crate::playout::Speaker`] so the echo canceller has its reference.
    pub apm: Apm,
    pub model: ModelLoader,
    /// Echo cancellation and gain control (Settings -> Voice); both on by default.
    pub flags: ApmFlags,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            host: devices::system(),
            apm: Apm::default(),
            model: Arc::new(embedded_model),
            flags: ApmFlags::default(),
        }
    }
}

enum Msg {
    Lost(u64),
    Switch {
        device: Option<DeviceId>,
        mode: NoiseMode,
        reply: mpsc::SyncSender<Result<NoiseMode, MediaError>>,
    },
    Stop,
}

pub struct Mic {
    ctl: mpsc::Sender<Msg>,
    frames: Option<Receiver<MicFrame>>,
    events: Option<UnboundedReceiver<MediaEvent>>,
    mode: Arc<Mutex<NoiseMode>>,
    worker: Option<JoinHandle<()>>,
}

struct Worker {
    config: CaptureConfig,
    ctl: mpsc::Sender<Msg>,
    frames: tokio::sync::mpsc::Sender<MicFrame>,
    events: UnboundedSender<MediaEvent>,
    mode: Arc<Mutex<NoiseMode>>,
    /// The microphone the person picked (`None`: System default), whether or not it is the one open now: after a loss
    /// it is tried first.
    picked: Option<DeviceId>,
    generation: u64,
    stream: Option<Box<dyn Running>>,
    /// When the current stream opened, on the host's clock: a loss after [`SETTLED`] may reopen silently.
    opened_at: Instant,
    /// What the ring's stamps count from: just before the stream opened.
    ring_from: Instant,
    /// The current stream's ring (a new stream gets a new one).
    ring: Arc<StampedRing>,
    /// Samples taken from (or skipped in) the ring: the position of the next one.
    taken: u64,
    backlog: Backlog,
    /// Samples were thrown away since the last frame.
    skipped: bool,
    /// When the last frames the stages took in were captured, the newest last. They outlive a skip and a new stream, as
    /// what the stages hold does.
    fed: VecDeque<Instant>,
    dfn: Option<NoiseProcessor>,
    dfn_failed: bool,
    pending: Vec<i16>,
    voice: VoiceDetector,
}

impl Worker {
    fn event(&self, e: MediaEvent) {
        let _ = self.events.send(e);
    }

    /// Opens the device; one that cannot be opened is replaced by the system default (one
    /// `DevicesChanged`). Only a machine without a working default fails.
    fn open(&mut self, device: Option<&DeviceId>) -> Result<(), MediaError> {
        self.stream = None;
        self.pending.clear();
        match self.try_open(device) {
            Ok(()) => Ok(()),
            Err(e) if device.is_some() => {
                log::warn!(
                    "dilla-media: microphone unavailable ({}); using the default",
                    e.code()
                );
                self.try_open(None)?;
                self.event(MediaEvent::DevicesChanged(Side::Input));
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn try_open(&mut self, device: Option<&DeviceId>) -> Result<(), MediaError> {
        self.generation += 1;
        let generation = self.generation;
        let ring = Arc::new(StampedRing::new(RING_SAMPLES));
        let sink_ring = ring.clone();
        let (clock, opened, mut by) = (
            self.config.host.clone(),
            self.config.host.now(),
            Producer::new(),
        );
        // Real-time: the clock and a ring write, nothing else.
        let sink = Box::new(move |samples: &[i16], latency: Option<Duration>| {
            let now = clock.now().saturating_duration_since(opened);
            sink_ring.push(&mut by, samples, now.as_nanos() as i64, latency);
        });
        let tx = self.ctl.clone();
        let on_lost = Box::new(move || {
            let _ = tx.send(Msg::Lost(generation));
        });
        self.stream = Some(self.config.host.open_input_timed(device, sink, on_lost)?);
        self.opened_at = self.config.host.now();
        self.ring = ring;
        self.ring_from = opened;
        self.taken = 0;
        self.backlog = Backlog::default();
        Ok(())
    }

    /// Builds the chain for `mode`; returns the mode that actually runs.
    fn set_mode(&mut self, mode: NoiseMode) -> NoiseMode {
        self.config.apm.set_flags(self.config.flags);
        self.dfn = None;
        self.dfn_failed = false;
        let mut effective = mode;
        if mode == NoiseMode::Enhanced {
            let loaded = (self.config.model)().and_then(NoiseProcessor::enhanced_from);
            match loaded {
                Ok(p) => self.dfn = Some(p),
                Err(e) => {
                    log::warn!(
                        "dilla-media: enhanced noise suppression unavailable ({})",
                        e.code()
                    );
                    self.event(MediaEvent::EnhancedUnavailable);
                    effective = NoiseMode::Standard;
                }
            }
        }
        self.config
            .apm
            .set_noise_suppression(effective == NoiseMode::Standard);
        *self.mode.lock().unwrap_or_else(|p| p.into_inner()) = effective;
        effective
    }

    /// Processes every whole 10 ms frame of what the ring held when it was called; answers whether more is waiting.
    /// Only that much: a device that delivers faster than the chain processes (ALSA's null device never paces; a slow
    /// machine falls behind real time) never empties the ring, and an unbounded drain then never returned to read the
    /// control messages, so a [`Msg::Stop`] went unread and the microphone's drop waited on this thread for good.
    ///
    /// A stall's backlog ([`Backlog`]) is thrown away here, before any processing, so the frames are of now again: the
    /// newest 20 ms are kept and the partial frame goes. The echo canceller and the suppressors keep what they learnt
    /// (the room did not change); to them the cut is a dropout. What they still hold from before it keeps its time
    /// ([`Worker::captured`]).
    fn drain(&mut self) -> bool {
        if let Some(stream) = &self.stream {
            self.config.apm.set_capture_latency_ms(stream.latency_ms());
        }
        if self.ring.out_of_range() {
            log::warn!("dilla-media: capture_latency_out_of_range");
        }
        let mut chunk = [0i16; FRAME_SAMPLES];
        let mut left = self.ring.samples().len();
        let excess = self.backlog.excess(left);
        if excess > 0 {
            self.pending.clear();
            self.ring.samples().skip(excess);
            self.taken += excess as u64;
            left -= excess;
            if !self.skipped {
                log::debug!("dilla-media: late microphone samples dropped (a stall)");
            }
            self.skipped = true;
        }
        while left > 0 {
            let n = self
                .ring
                .samples()
                .pop(&mut chunk[..left.min(FRAME_SAMPLES)]);
            if n == 0 {
                break;
            }
            left -= n;
            self.taken += n as u64;
            self.pending.extend_from_slice(&chunk[..n]);
            self.frames_out();
        }
        !self.ring.samples().is_empty()
    }

    /// When the oldest sound in the next frame out can have been captured at the latest, the frame's first input sample
    /// being the one at `position`: that one's own time, or an earlier frame's that the stages still hold. Those can be much
    /// older, after a skip, a dropout or a new stream. The oldest decides whether a mute covers the frame.
    fn captured(&mut self, position: u64) -> Instant {
        let own = backlog::instant(
            self.ring_from,
            self.ring.captured(position),
            CAPTURED_MARGIN,
        );
        let reach = if self.dfn.is_some() {
            ENHANCED_REACH
        } else {
            APM_REACH
        };
        let held = self.fed.iter().rev().take(reach).min();
        let oldest = held.map_or(own, |held| own.min(*held));
        self.fed.push_back(own);
        if self.fed.len() > ENHANCED_REACH {
            self.fed.pop_front();
        }
        oldest
    }

    fn frames_out(&mut self) {
        while self.pending.len() >= FRAME_SAMPLES {
            let first = self.taken - self.pending.len() as u64;
            let captured = self.captured(first);
            let mut frame: Vec<i16> = self.pending.drain(..FRAME_SAMPLES).collect();
            // A frame that cannot be processed is silenced: never the raw microphone. Its level is taken before the
            // suppressor and gain control (`Apm::process_capture`), for the input stage's level gate.
            let processed = self.config.apm.process_capture(&mut frame);
            let level_db = match &processed {
                Ok(db) => *db,
                Err(e) => {
                    log::warn!("dilla-media: capture processing ({})", e.code());
                    frame.fill(0);
                    crate::gate::MIN_DB
                }
            };
            // Enhanced: the voice probability of the frame ahead of DeepFilterNet3, whose own delay is the lookahead
            // (lookahead-gate.ts).
            let ahead = self.dfn.is_some().then(|| self.voice.probability(&frame));
            if processed.is_ok()
                && let Some(dfn) = &mut self.dfn
                && let Err(e) = dfn.process(&mut frame)
            {
                // `process` silenced the frame.
                log::warn!("dilla-media: noise processor ({})", e.code());
                if !self.dfn_failed {
                    self.dfn_failed = true;
                    self.event(MediaEvent::EnhancedFailed);
                }
            }
            let voice = match ahead {
                Some(p) => Voice::Ahead(p),
                // Off and Standard: the probability of the frame that is sent (rnnoise-worklet.ts).
                None => Voice::Frame(self.voice.probability(&frame)),
            };
            if self
                .frames
                .try_send(MicFrame {
                    samples: frame,
                    voice,
                    level_db: Some(level_db),
                    captured: Some(captured),
                    skipped: std::mem::take(&mut self.skipped),
                })
                .is_err()
            {
                log::debug!("dilla-media: a microphone frame dropped (consumer behind)");
            }
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>) {
        let mut behind = false;
        loop {
            // Behind (samples left after a drain): the control messages are read without waiting, and the drain goes on.
            let msg = if behind {
                rx.try_recv().map_err(|e| match e {
                    mpsc::TryRecvError::Empty => mpsc::RecvTimeoutError::Timeout,
                    mpsc::TryRecvError::Disconnected => mpsc::RecvTimeoutError::Disconnected,
                })
            } else {
                rx.recv_timeout(TICK)
            };
            match msg {
                Ok(Msg::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Ok(Msg::Lost(g))
                    if g == self.generation && self.stream.as_ref().is_some_and(|s| s.denied()) =>
                {
                    // Access to the microphone was withdrawn: no other device is allowed either, so nothing is
                    // captured and the person is told; the default does not take over.
                    log::warn!("dilla-media: microphone access was withdrawn");
                    self.stream = None;
                    self.event(MediaEvent::MicLost);
                }
                Ok(Msg::Lost(g)) if g == self.generation => {
                    // The device is gone, or the default it was on moved: the system default takes over, once. A move
                    // is no failure, so it says so without a notice. A restarted sound server fails every stream while
                    // every device stays: a picked microphone that ran `SETTLED` is opened again first, and back on
                    // it nothing failed and nothing is said; when it cannot be, `open` falls back to the default and
                    // says so. One that died sooner is not tried again (final re-review M-A). System default that
                    // opens again on the device it was on is the same return, and says nothing either.
                    let followed = self.stream.as_ref().is_some_and(|s| s.followed());
                    let before = self
                        .stream
                        .as_ref()
                        .and_then(|s| s.opened().map(str::to_owned));
                    let settled = settled(self.config.host.now(), self.opened_at);
                    let picked = if followed || !settled {
                        None
                    } else {
                        self.picked.clone()
                    };
                    match self.open(picked.as_ref()) {
                        Ok(()) if followed => self.event(MediaEvent::DefaultFollowed),
                        Ok(()) if picked.is_some() => {}
                        Ok(())
                            if self.picked.is_none()
                                && settled
                                && same_device(before.as_deref(), self.stream.as_deref()) => {}
                        Ok(()) => self.event(MediaEvent::DevicesChanged(Side::Input)),
                        Err(e) => {
                            log::warn!(
                                "dilla-media: no microphone after a device loss ({})",
                                e.code()
                            );
                            self.event(MediaEvent::MicLost);
                        }
                    }
                }
                Ok(Msg::Lost(_)) => {}
                Ok(Msg::Switch {
                    device,
                    mode,
                    reply,
                }) => {
                    self.picked = device.clone();
                    let result = self.open(device.as_ref()).map(|()| self.set_mode(mode));
                    let _ = reply.send(result);
                }
            }
            behind = self.drain();
        }
    }
}

/// The lost stream that opened at `opened_at` ran [`SETTLED`] by `now`.
pub(crate) fn settled(now: Instant, opened_at: Instant) -> bool {
    now.saturating_duration_since(opened_at) >= SETTLED
}

/// The stream opened again is on the device the lost one was on, as far as the host says (`before` is that one's id).
pub(crate) fn same_device(before: Option<&str>, now: Option<&dyn Running>) -> bool {
    before.is_some() && before == now.and_then(|s| s.opened())
}

impl Mic {
    /// Opens `device` (`None`: the system default) on the system host, with an echo reference of
    /// its own.
    pub fn open(device: Option<DeviceId>, mode: NoiseMode) -> Result<Mic, MediaError> {
        Self::open_with(CaptureConfig::default(), device, mode)
    }

    pub fn open_with(
        config: CaptureConfig,
        device: Option<DeviceId>,
        mode: NoiseMode,
    ) -> Result<Mic, MediaError> {
        let (ctl, rx) = mpsc::channel();
        let (frames_tx, frames) = tokio::sync::mpsc::channel(OUTPUT_FRAMES);
        let (events_tx, events) = tokio::sync::mpsc::unbounded_channel();
        let mode_cell = Arc::new(Mutex::new(mode));
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (worker_ctl, worker_mode) = (ctl.clone(), mode_cell.clone());
        let handle = std::thread::Builder::new()
            .name("dilla-capture".into())
            .spawn(move || {
                // Built here: the stream it will own is not `Send`.
                let mut worker = Worker {
                    config,
                    ctl: worker_ctl,
                    frames: frames_tx,
                    events: events_tx,
                    mode: worker_mode,
                    picked: device.clone(),
                    generation: 0,
                    stream: None,
                    opened_at: Instant::now(),
                    ring_from: Instant::now(),
                    ring: Arc::new(StampedRing::new(2)),
                    taken: 0,
                    backlog: Backlog::default(),
                    skipped: false,
                    fed: VecDeque::with_capacity(ENHANCED_REACH + 1),
                    dfn: None,
                    dfn_failed: false,
                    pending: Vec::with_capacity(2 * FRAME_SAMPLES),
                    voice: VoiceDetector::new(),
                };
                let opened = worker.open(device.as_ref()).map(|()| worker.set_mode(mode));
                let failed = opened.is_err();
                let _ = ready_tx.send(opened);
                if !failed {
                    worker.run(rx);
                }
            })
            .map_err(|e| MediaError::Audio(e.to_string()))?;
        ready_rx
            .recv()
            .map_err(|_| MediaError::Audio("the capture thread ended".into()))??;
        Ok(Mic {
            ctl,
            frames: Some(frames),
            events: Some(events),
            mode: mode_cell,
            worker: Some(handle),
        })
    }

    /// The mode that runs: `Standard` after an `Enhanced` that could not load.
    pub fn mode(&self) -> NoiseMode {
        *self.mode.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The processed 10 ms frames (48 kHz mono) with their voice probability, once.
    pub fn take_frames(&mut self) -> Option<Receiver<MicFrame>> {
        self.frames.take()
    }

    /// The fallback and device events, once.
    pub fn take_events(&mut self) -> Option<UnboundedReceiver<MediaEvent>> {
        self.events.take()
    }

    /// Captures from another device and/or in another mode under the same consumer; returns the
    /// mode that runs. Blocks until the worker has switched (loading the enhanced model can take
    /// a while): call it from a blocking context (`Call::set_mic` does).
    pub fn switch(
        &self,
        device: Option<DeviceId>,
        mode: NoiseMode,
    ) -> Result<NoiseMode, MediaError> {
        self.request_switch(device, mode)?.wait()
    }

    /// Tells the worker to close its stream and end, and does not wait for it: for a call that is over, whoever else still
    /// holds the microphone. A switch asked for after it is refused ([`MediaError::Closed`]).
    pub fn stop(&self) {
        let _ = self.ctl.send(Msg::Stop);
    }

    /// Queues a switch with the worker now, without waiting for it: switches apply in the order they were requested
    /// (final fix wave C2), however late their callers wait. [`SwitchReply::wait`] blocks until it is done.
    pub fn request_switch(
        &self,
        device: Option<DeviceId>,
        mode: NoiseMode,
    ) -> Result<SwitchReply, MediaError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.ctl
            .send(Msg::Switch {
                device,
                mode,
                reply: tx,
            })
            .map_err(|_| MediaError::Closed)?;
        Ok(SwitchReply(rx))
    }
}

/// A queued switch's answer ([`Mic::request_switch`]).
pub struct SwitchReply(mpsc::Receiver<Result<NoiseMode, MediaError>>);

impl SwitchReply {
    /// Blocks until the worker switched; answers the mode that runs.
    pub fn wait(self) -> Result<NoiseMode, MediaError> {
        self.0.recv().map_err(|_| MediaError::Closed)?
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
