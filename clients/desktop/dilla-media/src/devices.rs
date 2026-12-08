//! The machine's microphones and speakers, through `cpal` (ALSA/PulseAudio/PipeWire, CoreAudio,
//! WASAPI), behind the small [`AudioHost`] trait so the capture and playout code runs the same on a
//! fake host in tests (a hot-unplug, a loopback with a delay). Everything that crosses this
//! boundary is 48 kHz mono 16-bit: the host adapter converts (channels, sample format, rate).
//!
//! Listing opens no device. [`watch`] polls, because cpal reports no device-change events.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::MediaError;
use crate::noise::{FRAME_SAMPLES, RATE};

#[cfg(any(test, target_os = "linux"))]
mod linux;

/// A device's stable id as the platform gives it (cpal's `DeviceId`, in its string form).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeviceId(pub String);

impl DeviceId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One audio device: `id` is what [`DeviceId`] holds, `name` what the settings show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

impl Device {
    pub fn device_id(&self) -> DeviceId {
        DeviceId(self.id.clone())
    }
}

/// Every device the host lists, and which ones it defaults to.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DeviceList {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    pub default_input: Option<Device>,
    pub default_output: Option<Device>,
    /// The list came from ALSA while the sound server's socket exists (the server was down or slow when the host was made).
    /// Its ids carry a foreign host tag for that moment only: a caller must not read them as the user's host changing.
    pub fallback: bool,
}

/// A running stream; dropping it stops the stream. Not `Send`: cpal's streams are not on every
/// platform, so the capture and playout workers create, own and drop theirs on their own thread.
pub trait Running {
    /// The stream's own latency in milliseconds as the host last measured it (a capture stream:
    /// the age of a sample when its callback runs; a render stream: from the callback to the
    /// speaker). 0 when the host does not say.
    fn latency_ms(&self) -> u32 {
        0
    }

    /// The stream was lost because access was withdrawn (a privacy toggle): no other device would be allowed
    /// either, so the caller reports the loss without falling back to the default.
    fn denied(&self) -> bool {
        false
    }
}

/// Receives 48 kHz mono samples as the device delivers them (any chunk size). Runs in the device's
/// real-time callback: it must not allocate or take a lock a non-real-time thread takes.
pub type InputSink = Box<dyn FnMut(&[i16]) + Send>;
/// Fills the buffer with the 48 kHz mono samples the device plays next (same rules as
/// [`InputSink`]).
pub type OutputSource = Box<dyn FnMut(&mut [i16]) + Send>;
/// Called once when a stream's device is gone or the stream failed.
pub type OnLost = Box<dyn FnOnce() + Send>;

/// The platform's audio devices.
pub trait AudioHost: Send + Sync + 'static {
    fn list(&self) -> DeviceList;
    fn open_input(
        &self,
        device: Option<&DeviceId>,
        sink: InputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError>;
    fn open_output(
        &self,
        device: Option<&DeviceId>,
        source: OutputSource,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError>;
}

/// The system's audio host (cpal's default host).
pub fn system() -> Arc<dyn AudioHost> {
    Arc::new(CpalHost {
        slot: Mutex::new(Slot {
            conn: None,
            backoff: FIRST_RETRY,
        }),
    })
}

/// The microphones. Empty on a machine without any (a headless CI runner).
pub fn inputs() -> Result<Vec<Device>, MediaError> {
    Ok(system().list().inputs)
}

/// The speakers and headsets.
pub fn outputs() -> Result<Vec<Device>, MediaError> {
    Ok(system().list().outputs)
}

pub fn default_input() -> Option<Device> {
    system().list().default_input
}

pub fn default_output() -> Option<Device> {
    system().list().default_output
}

/// Sends the current [`DeviceList`] at once and again whenever it changes (a headset plugged in or
/// pulled out, a new default). The poller ends when the receiver is dropped.
pub fn watch() -> DeviceWatch {
    watch_host(system(), Duration::from_secs(1))
}

/// The receiving end of [`watch`]: dereferences to the [`mpsc::Receiver`]. Dropping it stops the
/// poller at once, whether or not the list ever changes again.
pub struct DeviceWatch {
    rx: mpsc::Receiver<DeviceList>,
    stop: mpsc::Sender<()>,
}

impl std::ops::Deref for DeviceWatch {
    type Target = mpsc::Receiver<DeviceList>;
    fn deref(&self) -> &Self::Target {
        &self.rx
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

pub fn watch_host(host: Arc<dyn AudioHost>, every: Duration) -> DeviceWatch {
    let (tx, rx) = mpsc::channel();
    let (stop, stopped) = mpsc::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("dilla-device-watch".into())
        .spawn(move || {
            let mut last: Option<DeviceList> = None;
            loop {
                let now = host.list();
                if last.as_ref() != Some(&now) {
                    if tx.send(now.clone()).is_err() {
                        return;
                    }
                    last = Some(now);
                }
                // A message or a dropped `DeviceWatch` ends the poller; only a timeout polls again.
                if !matches!(
                    stopped.recv_timeout(every),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("dilla-media: device watcher not started: {e}");
    }
    DeviceWatch { rx, stop }
}

// ---- cpal ---------------------------------------------------------------------------------------

/// The system host and, on the sound server's host, our own client for listing. Created on first use and again after
/// the connection died (`pipewire-pulse` restarted), so a list never sticks empty.
struct CpalHost {
    slot: Mutex<Slot>,
}

struct Slot {
    conn: Option<Conn>,
    /// How long the next fallback connection is kept before pulse is tried again.
    backoff: Duration,
}

/// A fallback to ALSA is tried against the sound server again after 10 s, then 20 s, 40 s, up to 60 s: a socket that
/// accepts but never answers costs cpal a 2 s wait and a leaked handshake thread per attempt.
const FIRST_RETRY: Duration = Duration::from_secs(10);
const MAX_RETRY: Duration = Duration::from_secs(60);

/// The time a new connection is kept when it is a fallback (zero otherwise), and the backoff for the one after it.
fn fallback_retry(backoff: &mut Duration, fell_back: bool) -> Duration {
    if !fell_back {
        *backoff = FIRST_RETRY;
        return Duration::ZERO;
    }
    let keep = *backoff;
    *backoff = (keep * 2).min(MAX_RETRY);
    keep
}

/// ALSA while the sound server's socket exists: cpal fell back because the server did not answer.
fn is_fallback(pulse_host: bool, socket_exists: bool) -> bool {
    !pulse_host && socket_exists
}

struct Conn {
    host: cpal::Host,
    /// The sound server's socket exists but this host is not its host: cpal fell back to ALSA while the server was down
    /// or slow. Such a connection is made again on the next call.
    fell_back: bool,
    made: Instant,
    /// A fallback is stale this long after `made`.
    retry_after: Duration,
    #[cfg(target_os = "linux")]
    server: Option<linux::Server>,
}

fn connect(backoff: &mut Duration) -> Result<Conn, MediaError> {
    let host = cpal::default_host();
    #[cfg(target_os = "linux")]
    let server = if host.id() == cpal::HostId::PulseAudio {
        Some(linux::Server::connect().map_err(|e| audio_kind(e.kind()))?)
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    let fell_back = is_fallback(
        host.id() == cpal::HostId::PulseAudio,
        pulseaudio::socket_path_from_env().is_some(),
    );
    #[cfg(not(target_os = "linux"))]
    let fell_back = false;
    Ok(Conn {
        host,
        fell_back,
        made: Instant::now(),
        retry_after: fallback_retry(backoff, fell_back),
        #[cfg(target_os = "linux")]
        server,
    })
}

/// Runs `use_` on the connection in `slot`, making one first when there is none or when `stale` (given `now`) says the one there
/// is a fallback past its backoff. A `HostUnavailable` or `StreamInvalidated` failure empties the slot and runs `use_` once more on a fresh
/// connection (a restarted server); a second one fails the call and leaves the slot empty for the next. The error
/// carries the kind only.
fn refresh<H, T>(
    slot: &mut Option<H>,
    now: Instant,
    mut make: impl FnMut() -> Result<H, MediaError>,
    stale: impl Fn(&H, Instant) -> bool,
    mut use_: impl FnMut(&H) -> Result<T, cpal::ErrorKind>,
) -> Result<T, MediaError> {
    if slot.as_ref().is_some_and(|h| stale(h, now)) {
        *slot = None;
    }
    let mut retried = false;
    loop {
        if slot.is_none() {
            *slot = Some(make()?);
        }
        let conn = slot.as_ref().expect("filled above");
        let kind = match use_(conn) {
            Ok(v) => return Ok(v),
            Err(kind) => kind,
        };
        if !matches!(
            kind,
            cpal::ErrorKind::HostUnavailable | cpal::ErrorKind::StreamInvalidated
        ) {
            return Err(audio_kind(kind));
        }
        *slot = None;
        if retried {
            return Err(audio_kind(kind));
        }
        retried = true;
    }
}

fn audio_kind(kind: cpal::ErrorKind) -> MediaError {
    MediaError::Audio(format!("audio host: {kind:?}"))
}

impl CpalHost {
    fn with<T>(
        &self,
        use_: impl FnMut(&Conn) -> Result<T, cpal::ErrorKind>,
    ) -> Result<T, MediaError> {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let Slot { conn, backoff } = &mut *guard;
        refresh(
            conn,
            Instant::now(),
            || connect(backoff),
            |c, now| c.fell_back && now.duration_since(c.made) >= c.retry_after,
            use_,
        )
    }
}

impl Conn {
    fn list(&self) -> Result<DeviceList, cpal::ErrorKind> {
        let host = &self.host;
        let default_input = host.default_input_device().and_then(|d| describe(&d));
        let default_output = host.default_output_device().and_then(|d| describe(&d));
        #[cfg(target_os = "linux")]
        {
            if let Some(server) = &self.server {
                let nodes = |input| server.nodes(input).map_err(|e| e.kind());
                return Ok(DeviceList {
                    inputs: linux::visible(&nodes(true)?),
                    outputs: linux::visible(&nodes(false)?),
                    default_input,
                    default_output,
                    fallback: false,
                });
            }
        }
        let list = |devices: Result<_, cpal::Error>| -> Vec<Device> {
            let devices: Vec<cpal::Device> = devices.map(Iterator::collect).unwrap_or_default();
            devices.iter().filter_map(describe).collect()
        };
        #[allow(unused_mut)]
        let (mut inputs, mut outputs) = (list(host.input_devices()), list(host.output_devices()));
        #[cfg(target_os = "linux")]
        {
            // No sound server: raw ALSA, one entry per card ("System default" already stands for `default`).
            for devices in [&mut inputs, &mut outputs] {
                devices.retain(|d| {
                    let pcm = d.id.strip_prefix("alsa:").unwrap_or(&d.id);
                    pcm != "default" && linux::keep_alsa_pcm(pcm)
                });
                for d in devices.iter_mut() {
                    d.name = linux::alsa_label(&d.name);
                }
            }
        }
        Ok(DeviceList {
            inputs,
            outputs,
            default_input,
            default_output,
            fallback: self.fell_back,
        })
    }

    /// A dead connection reads as "no device" through cpal's `default_*_device`: list once to see it. Only the sound
    /// server's host can die this way; the others behave as they did before.
    fn probe(&self) -> Result<(), cpal::ErrorKind> {
        #[cfg(target_os = "linux")]
        if self.server.is_some() {
            self.host.devices().map_err(|e| e.kind())?;
        }
        Ok(())
    }
}

fn audio_err(e: impl std::fmt::Display) -> MediaError {
    MediaError::Audio(e.to_string())
}

fn describe(d: &cpal::Device) -> Option<Device> {
    let id = d.id().ok()?.to_string();
    let name = d
        .description()
        .map(|x| x.name().to_owned())
        .unwrap_or_else(|_| id.clone());
    Some(Device { id, name })
}

/// The device whose id is exactly `wanted`. cpal's own `device_by_id` rewrites an ALSA `sysdefault:CARD=X` to
/// `sysdefault:CARD=X,DEV=0`, which no listed device has, so the exact match over the listing comes first.
fn find_exact<I: IntoIterator>(
    devices: I,
    id_of: impl Fn(&I::Item) -> Option<String>,
    wanted: &str,
) -> Option<I::Item> {
    devices
        .into_iter()
        .find(|d| id_of(d).is_some_and(|id| id == wanted))
}

/// The device for `id`; the error is the host's own failure to list (a dead connection), so the caller can reconnect
/// instead of reading "not found".
fn find(host: &cpal::Host, id: &DeviceId) -> Result<Option<cpal::Device>, cpal::ErrorKind> {
    let listed = host.devices().map_err(|e| e.kind())?;
    if let Some(d) = find_exact(listed, |d| d.id().ok().map(|i| i.to_string()), id.as_str()) {
        return Ok(Some(d));
    }
    Ok(id
        .as_str()
        .parse::<cpal::DeviceId>()
        .ok()
        .and_then(|id| host.device_by_id(&id)))
}

/// A failure that means "this device is gone": the device was disconnected, the stream was
/// invalidated or the host went away, access was withdrawn (a privacy toggle mid-call), or the
/// backend reported an unplug it could not classify (ALSA's `ENODEV`, a PipeWire node that went
/// away). A route change keeps the stream alive, and a transient xrun, busy or resource error must
/// not move the user's chosen device to the default.
fn lost(e: &cpal::Error) -> bool {
    lost_kind(e.kind(), &e.to_string())
}

/// [`lost`] by kind and message (tests build no `cpal::Error`).
pub(crate) fn lost_kind(kind: cpal::ErrorKind, message: &str) -> bool {
    match kind {
        cpal::ErrorKind::DeviceNotAvailable
        | cpal::ErrorKind::StreamInvalidated
        | cpal::ErrorKind::HostUnavailable
        | cpal::ErrorKind::PermissionDenied => true,
        cpal::ErrorKind::BackendError | cpal::ErrorKind::Other => {
            let m = message.to_ascii_lowercase();
            [
                "no such device",
                "enodev",
                "device disconnected",
                "device was disconnected",
                "device removed",
                "device not found",
                "no longer available",
                "node removed",
            ]
            .iter()
            .any(|w| m.contains(w))
        }
        _ => false,
    }
}

/// A streaming linear resampler (mono). Voice-grade; the common case (48 kHz devices) bypasses it.
struct Linear {
    step: f64,
    pos: f64,
    last: f32,
    /// Scratch, reserved once: a callback never allocates unless the device delivers more than
    /// [`SCRATCH`] samples at once.
    buf: Vec<f32>,
}

/// Samples reserved per real-time scratch buffer (about 170 ms at 48 kHz).
const SCRATCH: usize = 8192;

impl Linear {
    fn new(from: u32, to: u32) -> Self {
        Self {
            step: f64::from(from) / f64::from(to),
            pos: 0.0,
            last: 0.0,
            buf: Vec::with_capacity(SCRATCH),
        }
    }

    fn run(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.clear();
        self.buf.push(self.last);
        self.buf.extend_from_slice(input);
        let buf = &self.buf;
        loop {
            let i = self.pos as usize;
            if i + 1 >= buf.len() {
                break;
            }
            let frac = (self.pos - i as f64) as f32;
            out.push(buf[i] + (buf[i + 1] - buf[i]) * frac);
            self.pos += self.step;
        }
        self.pos -= (buf.len() - 1) as f64;
        self.last = buf[buf.len() - 1];
    }
}

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0) as i16
}

struct Stream {
    _stream: cpal::Stream,
    latency_ms: Arc<AtomicU32>,
    denied: Arc<std::sync::atomic::AtomicBool>,
}

impl Running for Stream {
    fn latency_ms(&self) -> u32 {
        self.latency_ms.load(Ordering::Relaxed)
    }

    fn denied(&self) -> bool {
        self.denied.load(Ordering::Acquire)
    }
}

fn ms(d: Duration) -> u32 {
    d.as_millis().min(u128::from(u32::MAX)) as u32
}

/// Wraps the one-shot "lost" callback as a cpal error callback; `denied` records a loss by withdrawn access.
fn on_error(
    on_lost: OnLost,
    denied: Arc<std::sync::atomic::AtomicBool>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    let mut on_lost = Some(on_lost);
    move |e| {
        if lost(&e)
            && let Some(f) = on_lost.take()
        {
            if e.kind() == cpal::ErrorKind::PermissionDenied {
                denied.store(true, Ordering::Release);
            }
            f();
        }
    }
}

impl AudioHost for CpalHost {
    fn list(&self) -> DeviceList {
        self.with(Conn::list).unwrap_or_default()
    }

    fn open_input(
        &self,
        device: Option<&DeviceId>,
        mut sink: InputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let dev = self
            .with(|c| match device {
                Some(id) => find(&c.host, id),
                None => {
                    c.probe()?;
                    Ok(c.host.default_input_device())
                }
            })?
            .ok_or_else(|| {
                audio_err(if device.is_some() {
                    "microphone not found"
                } else {
                    "no microphone"
                })
            })?;
        let supported = dev.default_input_config().map_err(audio_err)?;
        let config = supported.config();
        let channels = usize::from(config.channels.max(1));
        let mut resampler =
            (config.sample_rate != RATE).then(|| Linear::new(config.sample_rate, RATE));
        let mut mono: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut resampled: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut out: Vec<i16> = Vec::with_capacity(SCRATCH);
        let denied = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let latency = Arc::new(AtomicU32::new(0));
        let mut deliver = move |samples: &mut dyn Iterator<Item = f32>| {
            mono.clear();
            let (mut acc, mut n) = (0.0f32, 0usize);
            for s in samples {
                acc += s;
                n += 1;
                if n == channels {
                    mono.push(acc / channels as f32);
                    (acc, n) = (0.0, 0);
                }
            }
            out.clear();
            match resampler.as_mut() {
                Some(r) => {
                    resampled.clear();
                    r.run(&mono, &mut resampled);
                    out.extend(resampled.iter().map(|s| to_i16(*s)));
                }
                None => out.extend(mono.iter().map(|s| to_i16(*s))),
            }
            if !out.is_empty() {
                sink(&out);
            }
        };
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => dev.build_input_stream::<f32, _, _>(
                config,
                {
                    let latency = latency.clone();
                    move |data: &[f32], info: &cpal::InputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.callback.duration_since(t.capture)), Ordering::Relaxed);
                        deliver(&mut data.iter().copied());
                    }
                },
                on_error(on_lost, denied.clone()),
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_input_stream::<i16, _, _>(
                config,
                {
                    let latency = latency.clone();
                    move |data: &[i16], info: &cpal::InputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.callback.duration_since(t.capture)), Ordering::Relaxed);
                        deliver(&mut data.iter().map(|s| f32::from(*s) / 32768.0));
                    }
                },
                on_error(on_lost, denied.clone()),
                None,
            ),
            other => return Err(audio_err(format!("microphone sample format {other:?}"))),
        }
        .map_err(audio_err)?;
        stream.play().map_err(audio_err)?;
        Ok(Box::new(Stream {
            _stream: stream,
            latency_ms: latency,
            denied,
        }))
    }

    fn open_output(
        &self,
        device: Option<&DeviceId>,
        mut source: OutputSource,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let dev = self
            .with(|c| match device {
                Some(id) => find(&c.host, id),
                None => {
                    c.probe()?;
                    Ok(c.host.default_output_device())
                }
            })?
            .ok_or_else(|| {
                audio_err(if device.is_some() {
                    "speaker not found"
                } else {
                    "no speaker"
                })
            })?;
        let supported = dev.default_output_config().map_err(audio_err)?;
        let config = supported.config();
        let channels = usize::from(config.channels.max(1));
        let mut resampler =
            (config.sample_rate != RATE).then(|| Linear::new(RATE, config.sample_rate));
        let mut pending: VecDeque<f32> = VecDeque::with_capacity(SCRATCH);
        let mut chunk = vec![0i16; FRAME_SAMPLES];
        let mut tmp: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut resampled: Vec<f32> = Vec::with_capacity(SCRATCH);
        let denied = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let latency = Arc::new(AtomicU32::new(0));
        // Makes sure `pending` holds `frames` device-rate mono samples.
        let mut produce = move |frames: usize, pending: &mut VecDeque<f32>| {
            while pending.len() < frames {
                source(&mut chunk);
                tmp.clear();
                tmp.extend(chunk.iter().map(|s| f32::from(*s) / 32768.0));
                match resampler.as_mut() {
                    Some(r) => {
                        resampled.clear();
                        r.run(&tmp, &mut resampled);
                        pending.extend(resampled.iter().copied());
                    }
                    None => pending.extend(tmp.iter().copied()),
                }
            }
        };
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => dev.build_output_stream::<f32, _, _>(
                config,
                {
                    let latency = latency.clone();
                    move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.playback.duration_since(t.callback)), Ordering::Relaxed);
                        produce(data.len() / channels, &mut pending);
                        for frame in data.chunks_mut(channels) {
                            frame.fill(pending.pop_front().unwrap_or(0.0));
                        }
                    }
                },
                on_error(on_lost, denied.clone()),
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_output_stream::<i16, _, _>(
                config,
                {
                    let latency = latency.clone();
                    move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.playback.duration_since(t.callback)), Ordering::Relaxed);
                        produce(data.len() / channels, &mut pending);
                        for frame in data.chunks_mut(channels) {
                            frame.fill(to_i16(pending.pop_front().unwrap_or(0.0)));
                        }
                    }
                },
                on_error(on_lost, denied.clone()),
                None,
            ),
            other => return Err(audio_err(format!("speaker sample format {other:?}"))),
        }
        .map_err(audio_err)?;
        stream.play().map_err(audio_err)?;
        Ok(Box::new(Stream {
            _stream: stream,
            latency_ms: latency,
            denied,
        }))
    }
}

#[cfg(test)]
mod lost_tests {
    use super::lost_kind;
    use cpal::ErrorKind as K;

    #[test]
    fn an_unplug_of_any_kind_is_a_loss_and_a_glitch_is_not() {
        for k in [
            K::DeviceNotAvailable,
            K::StreamInvalidated,
            K::HostUnavailable,
            K::PermissionDenied,
        ] {
            assert!(lost_kind(k, ""), "{k:?}");
        }
        assert!(lost_kind(
            K::BackendError,
            "snd_pcm_recover: No such device (19)"
        ));
        assert!(lost_kind(K::Other, "the device was disconnected"));
        assert!(!lost_kind(
            K::BackendError,
            "the server disconnected the client"
        ));
        for k in [
            K::Xrun,
            K::DeviceBusy,
            K::DeviceChanged,
            K::ResourceExhausted,
            K::RealtimeDenied,
        ] {
            assert!(!lost_kind(k, "No such device"), "{k:?}");
        }
        assert!(!lost_kind(K::BackendError, "underrun occurred"));
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;
    use std::time::Instant;

    #[derive(Debug)]
    struct Fake(u32);

    /// A `make` that numbers its connections, and a never-stale predicate.
    fn counter() -> (
        impl FnMut() -> Result<Fake, MediaError>,
        std::rc::Rc<std::cell::Cell<u32>>,
    ) {
        let made = std::rc::Rc::new(std::cell::Cell::new(0));
        let m = made.clone();
        (
            move || {
                m.set(m.get() + 1);
                Ok(Fake(m.get()))
            },
            made,
        )
    }

    #[test]
    fn a_dead_connection_is_replaced() {
        let mut slot: Option<Fake> = None;
        let (mut make, made) = counter();
        // The server answers "gone" to the first connection only: the same call reconnects and succeeds.
        let got = refresh(
            &mut slot,
            Instant::now(),
            &mut make,
            |_, _| false,
            |h| {
                if h.0 == 1 {
                    Err(cpal::ErrorKind::StreamInvalidated)
                } else {
                    Ok(h.0)
                }
            },
        );
        assert_eq!(got.unwrap(), 2);
        assert_eq!(made.get(), 2);
        // A server that stays down fails after one retry, and the slot is empty for the next call.
        let down = refresh(
            &mut slot,
            Instant::now(),
            &mut make,
            |_, _| false,
            |_| -> Result<u32, _> { Err(cpal::ErrorKind::HostUnavailable) },
        );
        assert!(down.is_err());
        assert_eq!(made.get(), 3, "one retry, not a loop");
        assert!(slot.is_none());
        // The next call reconnects.
        assert_eq!(
            refresh(
                &mut slot,
                Instant::now(),
                &mut make,
                |_, _| false,
                |h| Ok(h.0)
            )
            .unwrap(),
            4
        );
    }

    #[test]
    fn a_failure_that_is_not_the_connection_keeps_it() {
        let mut slot: Option<Fake> = None;
        let (mut make, made) = counter();
        let busy = refresh(
            &mut slot,
            Instant::now(),
            &mut make,
            |_, _| false,
            |_| -> Result<u32, _> { Err(cpal::ErrorKind::DeviceBusy) },
        );
        assert!(busy.is_err());
        assert_eq!(made.get(), 1);
        assert_eq!(
            refresh(
                &mut slot,
                Instant::now(),
                &mut make,
                |_, _| false,
                |h| Ok(h.0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn a_fallback_connection_is_retried() {
        // Connection 1 is the ALSA fallback made while the server was down; connection 2 is the real one. The fallback
        // is stale only 10 s after it was made: the clock is passed in, nothing sleeps.
        let t0 = Instant::now();
        let mut slot: Option<Fake> = None;
        let (mut make, made) = counter();
        let stale =
            |h: &Fake, now: Instant| h.0 == 1 && now.duration_since(t0) >= Duration::from_secs(10);
        assert_eq!(
            refresh(&mut slot, t0, &mut make, stale, |h| Ok(h.0)).unwrap(),
            1
        );
        let early = t0 + Duration::from_secs(9);
        assert_eq!(
            refresh(&mut slot, early, &mut make, stale, |h| Ok(h.0)).unwrap(),
            1
        );
        assert_eq!(made.get(), 1, "not before the backoff");
        let due = t0 + Duration::from_secs(10);
        assert_eq!(
            refresh(&mut slot, due, &mut make, stale, |h| Ok(h.0)).unwrap(),
            2
        );
        // A sound connection stays.
        assert_eq!(
            refresh(
                &mut slot,
                due + Duration::from_secs(600),
                &mut make,
                stale,
                |h| Ok(h.0)
            )
            .unwrap(),
            2
        );
        assert_eq!(made.get(), 2);
    }

    #[test]
    fn the_fallback_backoff_doubles_to_a_cap_and_resets() {
        let mut backoff = FIRST_RETRY;
        let mut seen = Vec::new();
        for _ in 0..5 {
            seen.push(fallback_retry(&mut backoff, true).as_secs());
        }
        assert_eq!(seen, [10, 20, 40, 60, 60]);
        assert_eq!(
            fallback_retry(&mut backoff, false),
            Duration::ZERO,
            "the server answered"
        );
        assert_eq!(
            fallback_retry(&mut backoff, true),
            FIRST_RETRY,
            "and the backoff starts over"
        );
    }

    #[test]
    fn a_fallback_is_only_an_alsa_host_while_the_socket_exists() {
        assert!(is_fallback(false, true));
        assert!(!is_fallback(true, true));
        assert!(
            !is_fallback(false, false),
            "no server: ALSA is the real host"
        );
    }

    #[cfg(target_os = "linux")]
    fn alsa_conn(fell_back: bool) -> Option<Conn> {
        // libasound is linked, so the host builds on any Linux runner; a machine without ALSA gives nothing to check.
        let host = cpal::host_from_id(cpal::HostId::Alsa).ok()?;
        Some(Conn {
            host,
            fell_back,
            made: Instant::now(),
            retry_after: FIRST_RETRY,
            server: None,
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_list_from_a_fallback_says_so() {
        let Some(c) = alsa_conn(true) else { return };
        assert!(c.list().unwrap().fallback);
        let Some(c) = alsa_conn(false) else { return };
        assert!(!c.list().unwrap().fallback);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn every_listed_alsa_id_is_found() {
        let Some(c) = alsa_conn(false) else { return };
        // Every hint the host enumerates (`null` and `default` exist with no card) and everything our list offers.
        let mut ids: Vec<String> = c
            .host
            .devices()
            .map(|d| {
                d.filter_map(|d| d.id().ok().map(|i| i.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let list = c.list().unwrap();
        ids.extend(
            list.inputs
                .iter()
                .chain(&list.outputs)
                .map(|d| d.id.clone()),
        );
        for id in ids {
            let found = find(&c.host, &DeviceId(id)).expect("listing works");
            assert!(found.is_some(), "a listed id that find cannot open");
        }
    }

    #[test]
    fn an_exact_id_beats_cpals_canonical_form() {
        // cpal's own lookup would rewrite `sysdefault:CARD=CardA` to `...,DEV=0`, which no listed device has.
        let listed = [
            "alsa:default",
            "alsa:sysdefault:CARD=CardA",
            "alsa:sysdefault:CARD=CardB",
        ];
        let found = find_exact(
            listed.iter(),
            |d| Some((**d).to_owned()),
            "alsa:sysdefault:CARD=CardA",
        );
        assert_eq!(found, Some(&"alsa:sysdefault:CARD=CardA"));
        assert_eq!(
            find_exact(
                listed.iter(),
                |d| Some((**d).to_owned()),
                "alsa:hw:CARD=CardA"
            ),
            None
        );
    }
}
