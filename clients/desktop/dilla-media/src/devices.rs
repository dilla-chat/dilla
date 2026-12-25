//! The machine's microphones and speakers, through `cpal` (ALSA/PulseAudio/PipeWire, CoreAudio,
//! WASAPI), behind the small [`AudioHost`] trait so the capture and playout code runs the same on a
//! fake host in tests (a hot-unplug, a loopback with a delay). Everything that crosses this
//! boundary is 48 kHz mono 16-bit: the host adapter converts (channels, sample format, rate).
//!
//! Listing opens no device. [`watch`] polls, because cpal reports no device-change events.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::MediaError;
use crate::noise::{FRAME_SAMPLES, RATE};
use crate::resample::{Linear, SCRATCH};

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

    /// The stream was reported lost because the system default it was opened on moved (see [`DefaultFollower`]):
    /// nothing failed, so the caller re-opens the default without a notice.
    fn followed(&self) -> bool {
        false
    }

    /// The id of the device the stream opened on, as [`DeviceId`] holds it: for "System default", the device the host
    /// resolved the default to when the stream opened. `None` when the host does not say. Never logged.
    fn opened(&self) -> Option<&str> {
        None
    }
}

/// How long a stream must have run before its loss is taken for a restarted sound server rather than a failing device:
/// only then is the device opened again without a word. A stream that dies sooner falls back to System default and the
/// person is told, so a device whose streams keep failing settles there instead of reopening on every loss.
pub const SETTLED: Duration = Duration::from_secs(5);

/// Receives 48 kHz mono samples as the device delivers them (any chunk size). Runs in the device's
/// real-time callback: it must not allocate or take a lock a non-real-time thread takes.
pub type InputSink = Box<dyn FnMut(&[i16]) + Send>;
/// An [`InputSink`] that is also told how long before this delivery its last sample was captured, at least (`None`: the
/// host does not say).
pub type TimedInputSink = Box<dyn FnMut(&[i16], Option<Duration>) + Send>;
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
    /// [`AudioHost::open_input`] for a consumer that has to know how old the samples are (a mute goes by it).
    fn open_input_timed(
        &self,
        device: Option<&DeviceId>,
        mut sink: TimedInputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        self.open_input(
            device,
            Box::new(move |samples| sink(samples, None)),
            on_lost,
        )
    }
    fn open_output(
        &self,
        device: Option<&DeviceId>,
        source: OutputSource,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError>;

    /// The clock the capture and playout workers judge a stream's life by ([`SETTLED`]); a fake host moves it in tests.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// The system's audio host (cpal's default host): one per process, shared by every caller (a call's capture and
/// playout, Settings → Voice and its mic test). They share its connection to the sound server, its fallback backoff and
/// its one poller, which alone counts a picked node's absence. Built on the first call, connecting nothing until the
/// first listing or stream; its sound-server connections then stay open until the process exits.
pub fn system() -> Arc<dyn AudioHost> {
    static SYSTEM: OnceLock<Arc<CpalHost>> = OnceLock::new();
    SYSTEM
        .get_or_init(|| {
            Arc::new_cyclic(|me| CpalHost {
                slot: Mutex::new(Slot {
                    conn: None,
                    backoff: FIRST_RETRY,
                    hung_until: None,
                }),
                follower: DefaultFollower::default(),
                me: me.clone(),
            })
        })
        .clone()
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
        log::warn!("dilla-media: device watcher not started ({})", e.kind());
    }
    DeviceWatch { rx, stop }
}

// ---- cpal ---------------------------------------------------------------------------------------

/// The system host and, on the sound server's host, our own client for listing. Created on first use and again after
/// the connection died (`pipewire-pulse` restarted), so a list never sticks empty.
struct CpalHost {
    slot: Mutex<Slot>,
    /// The streams opened on "System default" through the sound server, moved when the default moves.
    follower: DefaultFollower,
    /// For the follower's poller, which holds the host weakly between ticks. [`system`]'s host is process-wide, so the
    /// upgrade succeeds and the poller ends only when no stream is tracked.
    me: Weak<CpalHost>,
}

struct Slot {
    conn: Option<Conn>,
    /// How long the next fallback connection is kept before pulse is tried again.
    backoff: Duration,
    /// Until then a listing fails at once: the sound server stopped answering, and every wait on it costs the lock.
    hung_until: Option<Instant>,
}

/// How long a sound server that timed out on a listing is left alone before the next try.
const HUNG_BACKOFF: Duration = Duration::from_secs(5);

/// How long opening a stream on the sound server may wait for it: cpal's own bound on a build, which it has no default
/// for, and ours on starting the stream, which cpal does not bound.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// The message of cpal's sound-server build that hit [`OPEN_TIMEOUT`] (its kind is `DeviceNotAvailable`, as an unplug's is).
const BUILD_TIMED_OUT: &str = "Stream creation timed out";

// A started stream on the sound server comes back from a helper thread ([`CpalHost::start`]).
#[cfg(target_os = "linux")]
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<cpal::Stream>();
};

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

/// ALSA while the sound server's socket exists: cpal fell back because the server did not answer. Linux only: other
/// hosts never fall back.
#[cfg(target_os = "linux")]
fn is_fallback(pulse_host: bool, socket_exists: bool) -> bool {
    !pulse_host && socket_exists
}

struct Conn {
    /// Shared so a lookup on the sound server can run on a helper thread that is abandoned if the server never answers.
    host: Arc<cpal::Host>,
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
        host: Arc::new(host),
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
        Self::run(&mut guard, use_)
    }

    /// [`with`](Self::with) that gives up at once when another caller holds the connection (`None`): the poller skips
    /// that tick instead of queueing behind a call that may be waiting on a hung server.
    fn try_with<T>(
        &self,
        use_: impl FnMut(&Conn) -> Result<T, cpal::ErrorKind>,
    ) -> Option<Result<T, MediaError>> {
        let mut guard = match self.slot.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some(Self::run(&mut guard, use_))
    }

    fn run<T>(
        slot: &mut Slot,
        use_: impl FnMut(&Conn) -> Result<T, cpal::ErrorKind>,
    ) -> Result<T, MediaError> {
        let Slot {
            conn,
            backoff,
            hung_until,
        } = slot;
        refresh_unless_hung(
            conn,
            hung_until,
            || connect(backoff),
            |c, now| c.fell_back && now.duration_since(c.made) >= c.retry_after,
            Conn::timed_out,
            Instant::now,
            use_,
        )
    }
}

/// [`refresh`], except that a connection whose server stopped answering (`timed_out`) is dropped at once, with no retry,
/// and starts [`HUNG_BACKOFF`] from `clock()` read after the slow wait: until it ends, calls fail with `HostUnavailable`
/// without connecting or asking the server anything. The next call after it connects again.
fn refresh_unless_hung<H, T>(
    slot: &mut Option<H>,
    hung_until: &mut Option<Instant>,
    make: impl FnMut() -> Result<H, MediaError>,
    stale: impl Fn(&H, Instant) -> bool,
    timed_out: impl Fn(&H) -> bool,
    clock: impl Fn() -> Instant,
    mut use_: impl FnMut(&H) -> Result<T, cpal::ErrorKind>,
) -> Result<T, MediaError> {
    let now = clock();
    if hung_until.is_some_and(|until| now < until) {
        return Err(audio_kind(cpal::ErrorKind::HostUnavailable));
    }
    *hung_until = None;
    let mut hung = false;
    let got = refresh(slot, now, make, stale, |h| {
        let got = use_(h);
        hung = got.is_err() && timed_out(h);
        // `refresh` retries a dead connection only: another kind passes through, and is replaced below.
        if hung {
            return Err(cpal::ErrorKind::DeviceBusy);
        }
        got
    });
    if hung {
        *slot = None;
        *hung_until = Some(clock() + HUNG_BACKOFF);
        return Err(audio_kind(cpal::ErrorKind::HostUnavailable));
    }
    got
}

/// A [`DeviceList`] and, from the sound server, the id of every node it has before the picker's filters (monitors,
/// unplugged ports and virtual nodes included), so a picked node is "gone" only when the server no longer has it.
/// `None` when the listing says nothing about presence (no server, or a failed listing).
pub(crate) struct Listing {
    pub list: DeviceList,
    pub present: Option<std::collections::HashSet<String>>,
}

impl Conn {
    fn listing(&self) -> Result<Listing, cpal::ErrorKind> {
        // Every wait on the sound server is timed: cpal's `default_*_device` is not, so the server names its defaults.
        #[cfg(target_os = "linux")]
        if let Some(server) = &self.server {
            return linux::server_listing(|| server.defaults(), |input| server.nodes(input));
        }
        let host = &self.host;
        let default_input = host.default_input_device().and_then(|d| describe(&d));
        let default_output = host.default_output_device().and_then(|d| describe(&d));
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
        Ok(Listing {
            list: DeviceList {
                inputs,
                outputs,
                default_input,
                default_output,
                fallback: self.fell_back,
            },
            present: None,
        })
    }

    /// The sound server did not answer the last listing on this connection.
    fn timed_out(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.server.as_ref().is_some_and(linux::Server::timed_out);
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// This is the sound server's host: its default is resolved when a stream opens, and it takes a fixed buffer.
    fn pulse(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.server.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }
}

// ---- "System default" follows the default -------------------------------------------------------

/// A stream's "lost" callback, shared by its own error callback and the [`DefaultFollower`]: whichever comes first
/// calls it, and the other finds it spent. The lock is taken once, by that first caller only, so the error callback
/// never waits on it.
pub(crate) struct LostOnce {
    spent: AtomicBool,
    f: Mutex<Option<OnLost>>,
}

impl LostOnce {
    fn new(f: OnLost) -> Arc<Self> {
        Arc::new(Self {
            spent: AtomicBool::new(false),
            f: Mutex::new(Some(f)),
        })
    }

    /// Calls the callback unless it was called. `first` runs before it, on the call that calls it only.
    fn fire(&self, first: impl FnOnce()) {
        if self.spent.swap(true, Ordering::AcqRel) {
            return;
        }
        first();
        let f = self.f.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(f) = f {
            f();
        }
    }
}

/// The sound server resolves "the default" to one source or sink when a stream opens, so a stream opened on "System
/// default" stays where it was when the default moves (ALSA's `default` follows it on its own). The follower reports
/// such a stream lost when a listed default no longer has the id it opened on; the worker's "lost → open(None)" path
/// then opens the new default.
///
/// It also watches an explicitly picked node: the sound server moves a stream whose node went away (an unplugged
/// headset) to its fallback node and tells cpal nothing (the `pulseaudio` crate drops "stream moved" and "stream
/// killed"), so the follower reports the stream lost, as a real loss, when the server no longer lists that node. An
/// explicitly picked node never follows the default.
#[derive(Default)]
pub(crate) struct DefaultFollower {
    inner: Mutex<Following>,
}

#[derive(Default)]
struct Following {
    streams: Vec<Followed>,
    /// A poller runs (or is being started) for this follower.
    polling: bool,
    #[cfg(test)]
    tracked: u32,
}

/// What a tracked stream waits for.
enum Watch {
    /// "System default", opened on the node `opened`: the listed default for its direction no longer being it.
    Default { input: bool, opened: String },
    /// An explicitly picked node: the server no longer having it on [`VANISHED_AFTER`] listings in a row (`missed`
    /// counts them; a listing that has the node starts over).
    Picked { id: String, missed: u8 },
}

/// How many successful listings in a row must lack a picked node before its stream is reported lost: a node the server
/// recreates under the same name (WirePlumber restarting) is missing from one listing only, and the stream goes back to
/// it. A real unplug costs one more poll; the server has already moved the audio to its fallback meanwhile.
const VANISHED_AFTER: u8 = 2;

struct Followed {
    watch: Watch,
    /// The stream's generation token: dead once the stream is dropped.
    alive: Weak<()>,
    on_change: OnLost,
}

impl DefaultFollower {
    fn lock(&self) -> std::sync::MutexGuard<'_, Following> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a stream opened on the default whose id was `opened_default`. Returns the token the stream keeps
    /// (dropping it deregisters) and whether a poller must be started because none runs.
    pub(crate) fn track(
        &self,
        input: bool,
        opened_default: String,
        on_change: OnLost,
    ) -> (Arc<()>, bool) {
        #[cfg(test)]
        {
            self.lock().tracked += 1;
        }
        self.register(
            Watch::Default {
                input,
                opened: opened_default,
            },
            on_change,
        )
    }

    /// Registers a stream opened on the explicitly picked node `id`; `on_gone` is called once when the server no longer
    /// has it. Returns the same as [`track`](Self::track).
    pub(crate) fn watch_picked(&self, id: String, on_gone: OnLost) -> (Arc<()>, bool) {
        self.register(Watch::Picked { id, missed: 0 }, on_gone)
    }

    fn register(&self, watch: Watch, on_change: OnLost) -> (Arc<()>, bool) {
        let token = Arc::new(());
        let mut g = self.lock();
        g.streams.push(Followed {
            watch,
            alive: Arc::downgrade(&token),
            on_change,
        });
        let start = !std::mem::replace(&mut g.polling, true);
        (token, start)
    }

    /// [`observe_with`](Self::observe_with) a list that says nothing about presence.
    #[cfg(test)]
    pub(crate) fn observe(&self, list: &DeviceList) {
        self.observe_with(list, None);
    }

    /// Calls, once, every live stream's callback whose default moved, or whose picked node has been missing from
    /// `present` [`VANISHED_AFTER`] times in a row. A list without a default (a failed listing) or from the ALSA
    /// fallback says nothing about the sound server's default and moves nothing; `present: None` says nothing about
    /// which nodes exist, so it neither counts as a miss nor starts the count over. The callbacks run after the lock is
    /// released.
    pub(crate) fn observe_with(
        &self,
        list: &DeviceList,
        present: Option<&std::collections::HashSet<String>>,
    ) {
        if list.fallback {
            return;
        }
        let moved: Vec<Followed> = {
            let mut g = self.lock();
            let (moved, kept) = std::mem::take(&mut g.streams)
                .into_iter()
                .filter(|s| s.alive.strong_count() > 0)
                .map(|mut s| {
                    let fires = match &mut s.watch {
                        Watch::Default { input, opened } => {
                            let now = if *input {
                                &list.default_input
                            } else {
                                &list.default_output
                            };
                            now.as_ref().is_some_and(|d| d.id != *opened)
                        }
                        Watch::Picked { id, missed } => match present {
                            None => false,
                            Some(p) if p.contains(id.as_str()) => {
                                *missed = 0;
                                false
                            }
                            Some(_) => {
                                *missed += 1;
                                *missed >= VANISHED_AFTER
                            }
                        },
                    };
                    (fires, s)
                })
                .partition::<Vec<_>, _>(|(fires, _)| *fires);
            g.streams = kept.into_iter().map(|(_, s)| s).collect();
            moved.into_iter().map(|(_, s)| s).collect()
        };
        for s in moved {
            (s.on_change)();
        }
    }

    /// Whether the poller goes on: some tracked stream is alive. When none is, the poller is marked stopped in the
    /// same step, so the next [`track`](Self::track) starts a new one.
    pub(crate) fn keep_polling(&self) -> bool {
        let mut g = self.lock();
        g.streams.retain(|s| s.alive.strong_count() > 0);
        g.polling = !g.streams.is_empty();
        g.polling
    }

    #[cfg(test)]
    fn tracked(&self) -> u32 {
        self.lock().tracked
    }
}

/// A stream's shared "lost" callback and, when it follows the default, its token and whether to start the poller.
struct Follow {
    once: Arc<LostOnce>,
    /// Set when the follower is the one that reported the stream lost.
    followed: Arc<AtomicBool>,
    token: Option<Arc<()>>,
    poll: bool,
}

/// Wraps `on_lost` for a stream about to open on the sound server, whose node is `opened`: tracks it as following the
/// default when `device` is `None`, and watches the picked node's presence otherwise.
fn follow(
    follower: &DefaultFollower,
    input: bool,
    device: Option<&DeviceId>,
    pulse: bool,
    opened: Option<String>,
    on_lost: OnLost,
) -> Follow {
    let once = LostOnce::new(on_lost);
    let followed = Arc::new(AtomicBool::new(false));
    match (device, pulse, opened) {
        (Some(_), true, Some(opened)) => {
            // A vanished node is a real loss: `followed` stays false, so the person is told.
            let shared = once.clone();
            let (token, poll) = follower.watch_picked(opened, Box::new(move || shared.fire(|| {})));
            Follow {
                once,
                followed,
                token: Some(token),
                poll,
            }
        }
        (None, true, Some(opened)) => {
            let (shared, flag) = (once.clone(), followed.clone());
            let (token, poll) = follower.track(
                input,
                opened,
                Box::new(move || shared.fire(|| flag.store(true, Ordering::Release))),
            );
            Follow {
                once,
                followed,
                token: Some(token),
                poll,
            }
        }
        _ => Follow {
            once,
            followed,
            token: None,
            poll: false,
        },
    }
}

/// How often the poller reads the defaults while a stream follows them: the settings' device list polls as often.
const FOLLOW_EVERY: Duration = Duration::from_secs(1);

/// A host the follower's poller lists: [`CpalHost`], or a scripted one under test.
trait Follows: Send + Sync + 'static {
    fn follower(&self) -> &DefaultFollower;
    /// The host's current listing, without observing it.
    fn list_now(&self) -> Listing;
    /// The poller's listing: `None` skips the tick (the host is busy, and the poller does not wait for it).
    fn poll_now(&self) -> Option<Listing> {
        Some(self.list_now())
    }

    /// A listing outside the poller ([`AudioHost::list`], so Settings → Voice): it moves a System-default stream but
    /// counts no picked node's absence and starts no count over ([`Presence::Ignore`]).
    fn list_observed(&self) -> DeviceList
    where
        Self: Sized,
    {
        list_and_observe(self, Presence::Ignore)
    }
}

/// Whether a listing counts toward a picked node's absence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Presence {
    /// The poller's listing, one [`FOLLOW_EVERY`] apart: a node missing from it is a miss, and one there starts the
    /// count over.
    Count,
    /// Any other listing (Settings → Voice lists every second through the same host): it says nothing about which
    /// nodes exist, so [`VANISHED_AFTER`] still means that many seconds of the poller's listings.
    Ignore,
}

/// Lists and lets the follower see the listing: the one path both [`AudioHost::list`] and the poller take. Every
/// listing moves a System-default stream whose default moved; only one with [`Presence::Count`] (the poller's) counts
/// a picked node's absence.
fn list_and_observe(host: &impl Follows, presence: Presence) -> DeviceList {
    observe_listing(host, host.list_now(), presence)
}

fn observe_listing(host: &impl Follows, listing: Listing, presence: Presence) -> DeviceList {
    let Listing { list, present } = listing;
    let present = match presence {
        Presence::Count => present.as_ref(),
        Presence::Ignore => None,
    };
    // Outside the connection's lock: the callbacks only send to their worker.
    host.follower().observe_with(&list, present);
    list
}

/// Clears `polling` when the poller unwinds (a panicking list or callback), so the next tracked stream starts one. A
/// normal exit leaves it alone: `keep_polling` already cleared it, and a new poller may own it by now.
struct Unpoll<'a>(&'a DefaultFollower);

impl Drop for Unpoll<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.lock().polling = false;
        }
    }
}

/// The poller's loop: after each `wait` that says go on, lists while a tracked stream lives. Holds the host weakly
/// between ticks, so a dropped host ends it.
fn poll_while<H: Follows>(me: Weak<H>, mut wait: impl FnMut() -> bool) {
    while wait() {
        let Some(host) = me.upgrade() else { return };
        let _unpoll = Unpoll(host.follower());
        if !host.follower().keep_polling() {
            return;
        }
        if let Some(listing) = host.poll_now() {
            observe_listing(&*host, listing, Presence::Count);
        }
    }
}

impl Follows for CpalHost {
    fn follower(&self) -> &DefaultFollower {
        &self.follower
    }

    fn list_now(&self) -> Listing {
        self.with(Conn::listing).unwrap_or_else(|_| nothing())
    }

    fn poll_now(&self) -> Option<Listing> {
        Some(self.try_with(Conn::listing)?.unwrap_or_else(|_| nothing()))
    }
}

/// What a failed listing says: no devices, and nothing about presence.
fn nothing() -> Listing {
    Listing {
        list: DeviceList::default(),
        present: None,
    }
}

impl CpalHost {
    /// Lists every [`FOLLOW_EVERY`] while a tracked stream lives (a call runs with no settings screen listing), so the
    /// follower sees the default move and a picked node go.
    fn start_following(&self) {
        let me = self.me.clone();
        let spawned = std::thread::Builder::new()
            .name("dilla-default-follow".into())
            .spawn(move || {
                poll_while(me, || {
                    std::thread::sleep(FOLLOW_EVERY);
                    true
                })
            });
        if let Err(e) = spawned {
            log::warn!(
                "dilla-media: the default follower did not start ({})",
                e.kind()
            );
            self.follower.lock().polling = false;
        }
    }
}

/// Builds a stream with a 10 ms buffer (a hundredth of the node's rate, in device frames) on the sound server, whose own default buffers far
/// more, and once more with the server's default when it refuses that. Other hosts keep their default. No device is
/// named in the log.
///
/// For a microphone the 10 ms are the fragment: how much the server hands over at a time. How much it may keep for us is
/// left to the server by the vendored cpal (core/vendor/README.md, "cpal 0.18.2"). Published cpal capped that at the
/// fragment too, pipewire-pulse made it 40 ms, and of every graph cycle longer than that all but the newest 10 ms were
/// thrown away.
///
/// The other side of it: when this process stalls, the server keeps the microphone's audio (4 MiB at most) and hands it
/// over at once afterwards, where the 40 ms cap skipped it. No more than 200 ms of that stays as delay: the capture worker
/// and a call's feeder each throw a longer queue away but for its newest 20 ms (`backlog.rs`), and the feeder then empties
/// the audio source too. Nor does it get past a mute: a frame is judged by when it was captured (`room.rs`, `Mute`).
fn with_buffer<S>(
    pulse: bool,
    mut config: cpal::StreamConfig,
    mut build: impl FnMut(cpal::StreamConfig) -> Result<S, cpal::Error>,
) -> Result<S, cpal::Error> {
    if pulse {
        config.buffer_size = cpal::BufferSize::Fixed((config.sample_rate / 100).max(1));
        match build(config) {
            Err(e)
                if matches!(
                    e.kind(),
                    cpal::ErrorKind::UnsupportedConfig | cpal::ErrorKind::InvalidInput
                ) =>
            {
                log::info!(
                    "dilla-media: the sound server refused a 10 ms buffer ({:?}); using its default",
                    e.kind()
                );
                config.buffer_size = cpal::BufferSize::Default;
            }
            other => return other,
        }
    }
    build(config)
}

/// A data callback's state, held until the callback of the build that succeeded first runs: a failed build drops its
/// closure but not the state, so the retry gets it.
struct Handoff<T>(Arc<Mutex<Option<T>>>);

impl<T> Handoff<T> {
    fn new(state: T) -> Self {
        Self(Arc::new(Mutex::new(Some(state))))
    }

    fn taker(&self) -> Taker<T> {
        Taker {
            from: self.0.clone(),
            mine: None,
        }
    }
}

/// One build's claim on a [`Handoff`]. `get` takes the state on its first call, with `try_lock` (nothing else holds
/// the lock by then), so the real-time callback never waits.
struct Taker<T> {
    from: Arc<Mutex<Option<T>>>,
    mine: Option<T>,
}

impl<T> Taker<T> {
    fn get(&mut self) -> Option<&mut T> {
        if self.mine.is_none()
            && let Ok(mut g) = self.from.try_lock()
        {
            self.mine = g.take();
        }
        self.mine.as_mut()
    }
}

fn audio_err(e: impl std::fmt::Display) -> MediaError {
    MediaError::Audio(e.to_string())
}

/// A cpal error as its kind only: cpal 0.18's one error struct carries a backend's message, which can name a device.
fn cpal_err(e: cpal::Error) -> MediaError {
    MediaError::Audio(format!("audio device error: {:?}", e.kind()))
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

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0) as i16
}

struct Stream {
    _stream: cpal::Stream,
    latency_ms: Arc<AtomicU32>,
    denied: Arc<AtomicBool>,
    followed: Arc<AtomicBool>,
    /// The [`DefaultFollower`]'s token for a stream that follows the default: dropping it deregisters the stream.
    _follow: Option<Arc<()>>,
    /// The id of the device it opened on ([`Running::opened`]).
    opened: Option<String>,
}

impl Running for Stream {
    fn latency_ms(&self) -> u32 {
        self.latency_ms.load(Ordering::Relaxed)
    }

    fn denied(&self) -> bool {
        self.denied.load(Ordering::Acquire)
    }

    fn followed(&self) -> bool {
        self.followed.load(Ordering::Acquire)
    }

    fn opened(&self) -> Option<&str> {
        self.opened.as_deref()
    }
}

fn ms(d: Duration) -> u32 {
    d.as_millis().min(u128::from(u32::MAX)) as u32
}

/// Wraps the stream's shared "lost" callback as a cpal error callback; `denied` records a loss by withdrawn access,
/// only when this loss is the one reported (a default change reported first is not withdrawn access).
fn on_error(
    once: Arc<LostOnce>,
    denied: Arc<AtomicBool>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    move |e| {
        if lost(&e) {
            once.fire(|| {
                if e.kind() == cpal::ErrorKind::PermissionDenied {
                    denied.store(true, Ordering::Release);
                }
            });
        }
    }
}

/// The format to open a device in. The default config when it is F32 or I16 (the two the adapters convert); else a
/// supported range in F32, then I16, that holds the default's rate, with the default's channel count first and then
/// the fewest channels. With no range holding that rate, the rate nearest 48 kHz. `None` when nothing is F32 or I16.
/// The resampler and the channel mix handle any rate and channel count.
fn stream_config(
    default: cpal::SupportedStreamConfig,
    supported: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
) -> Option<(cpal::StreamConfig, bool)> {
    use cpal::SampleFormat::{F32, I16};
    match default.sample_format() {
        F32 => return Some((default.config(), true)),
        I16 => return Some((default.config(), false)),
        _ => {}
    }
    let want = default.sample_rate();
    supported
        .filter(|r| matches!(r.sample_format(), F32 | I16))
        .map(|r| {
            let held = r.min_sample_rate() <= want && want <= r.max_sample_rate();
            let rate = if held {
                want
            } else {
                RATE.clamp(r.min_sample_rate(), r.max_sample_rate())
            };
            let key = (
                !held,
                u32::from(r.sample_format() == I16),
                u32::from(r.channels() != default.channels()),
                r.channels().max(1),
                rate.abs_diff(RATE),
            );
            (key, r, rate)
        })
        .min_by_key(|(key, ..)| *key)
        .and_then(|(_, r, rate)| {
            let float = r.sample_format() == F32;
            r.try_with_sample_rate(rate).map(|c| (c.config(), float))
        })
}

/// [`stream_config`] for a device, falling back to the default-only check when its ranges cannot be listed. The error
/// names the formats offered, never a device.
fn open_config(
    default: cpal::SupportedStreamConfig,
    ranges: Result<impl Iterator<Item = cpal::SupportedStreamConfigRange>, cpal::Error>,
    what: &str,
) -> Result<(cpal::StreamConfig, bool), MediaError> {
    let ranges: Vec<_> = ranges.map(Iterator::collect).unwrap_or_default();
    let mut offered = vec![default.sample_format()];
    for r in &ranges {
        if !offered.contains(&r.sample_format()) {
            offered.push(r.sample_format());
        }
    }
    stream_config(default, ranges.into_iter()).ok_or_else(|| {
        let names: Vec<String> = offered.iter().map(|f| format!("{f:?}")).collect();
        audio_err(format!(
            "{what} sample format {} (no 16-bit or float alternative)",
            names.join(", ")
        ))
    })
}

impl CpalHost {
    /// The device to open, whether it is the sound server's, and the id of the node it is.
    fn pick(
        &self,
        device: Option<&DeviceId>,
        input: bool,
    ) -> Result<(Option<cpal::Device>, bool, Option<String>), MediaError> {
        self.with(|c| {
            let (host, wanted, pulse) = (c.host.clone(), device.cloned(), c.pulse());
            let lookup = move || -> Result<Option<cpal::Device>, cpal::ErrorKind> {
                match wanted {
                    Some(id) => find(&host, &id),
                    None => {
                        // On the sound server a dead connection reads as "no device" through `default_*_device`:
                        // list once first to see it.
                        if pulse {
                            host.devices().map_err(|e| e.kind())?;
                        }
                        Ok(if input {
                            host.default_input_device()
                        } else {
                            host.default_output_device()
                        })
                    }
                }
            };
            // cpal waits on the sound server with no timeout: there the lookup is timed, as a listing is.
            #[cfg(target_os = "linux")]
            let dev = match &c.server {
                Some(server) => server.ask(lookup).map_err(|e| e.kind())??,
                None => lookup()?,
            };
            #[cfg(not(target_os = "linux"))]
            let dev = lookup()?;
            let opened = dev
                .as_ref()
                .and_then(|d| d.id().ok())
                .map(|i| i.to_string());
            Ok((dev, c.pulse(), opened))
        })
    }

    /// The sound server stopped answering while a stream opened: drops the connection and starts [`HUNG_BACKOFF`], as
    /// [`refresh_unless_hung`] does for a listing.
    fn mark_hung(&self) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        slot.conn = None;
        slot.hung_until = Some(Instant::now() + HUNG_BACKOFF);
    }

    /// A stream build's result. On the sound server a build that hit cpal's own bound marks the slot hung; an unplug
    /// (the same kind, another message) does not.
    fn built<S>(&self, pulse: bool, got: Result<S, cpal::Error>) -> Result<S, MediaError> {
        got.map_err(|e| {
            if pulse
                && e.kind() == cpal::ErrorKind::DeviceNotAvailable
                && e.message() == Some(BUILD_TIMED_OUT)
            {
                self.mark_hung();
            }
            cpal_err(e)
        })
    }

    /// Starts `stream` with `play`. cpal's play waits on the sound server with no bound, so there it runs on a helper
    /// thread given [`OPEN_TIMEOUT`]: on a timeout the stream and the thread are abandoned (the stream drops if the
    /// play ever returns), the slot is marked hung, and the error is `HostUnavailable`. Other hosts play here.
    #[cfg(target_os = "linux")]
    fn start<S: Send + 'static>(
        &self,
        stream: S,
        pulse: bool,
        play: impl FnOnce(&S) -> Result<(), cpal::Error> + Send + 'static,
    ) -> Result<S, MediaError> {
        if !pulse {
            play(&stream).map_err(cpal_err)?;
            return Ok(stream);
        }
        match linux::off_thread(OPEN_TIMEOUT, move || {
            let played = play(&stream);
            (stream, played)
        }) {
            Some((stream, played)) => played.map(|()| stream).map_err(cpal_err),
            None => {
                self.mark_hung();
                Err(audio_kind(cpal::ErrorKind::HostUnavailable))
            }
        }
    }

    /// Wraps `on_lost` and, for a stream on the sound server, tracks it and starts the poller if none runs.
    fn follow(
        &self,
        input: bool,
        device: Option<&DeviceId>,
        pulse: bool,
        opened: Option<String>,
        on_lost: OnLost,
    ) -> Follow {
        let f = follow(&self.follower, input, device, pulse, opened, on_lost);
        // Started before the build: a build that fails drops the token, and the poller then ends on its next tick.
        if f.poll {
            self.start_following();
        }
        f
    }
}

impl AudioHost for CpalHost {
    /// Lists through the shared connection. Moves a System-default stream whose default moved, but counts no picked
    /// node's absence: that is the poller's alone ([`Presence::Ignore`]).
    fn list(&self) -> DeviceList {
        self.list_observed()
    }

    fn open_input(
        &self,
        device: Option<&DeviceId>,
        mut sink: InputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        self.open_input_timed(device, Box::new(move |samples, _| sink(samples)), on_lost)
    }

    fn open_input_timed(
        &self,
        device: Option<&DeviceId>,
        mut sink: TimedInputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let (dev, pulse, opened) = self.pick(device, true)?;
        let dev = dev.ok_or_else(|| {
            audio_err(if device.is_some() {
                "microphone not found"
            } else {
                "no microphone"
            })
        })?;
        let supported = dev.default_input_config().map_err(cpal_err)?;
        let (config, float) = open_config(supported, dev.supported_input_configs(), "microphone")?;
        let channels = usize::from(config.channels.max(1));
        let mut resampler =
            (config.sample_rate != RATE).then(|| Linear::new(config.sample_rate, RATE));
        let mut mono: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut resampled: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut out: Vec<i16> = Vec::with_capacity(SCRATCH);
        let denied = Arc::new(AtomicBool::new(false));
        let latency = Arc::new(AtomicU32::new(0));
        let of_delivery = latency.clone();
        let deliver = Handoff::new(move |samples: &mut dyn Iterator<Item = f32>| {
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
                // Stored by this callback just before; rounded up from the whole milliseconds it is kept in.
                let ms = of_delivery.load(Ordering::Relaxed).saturating_add(1);
                sink(&out, Some(Duration::from_millis(ms.into())));
            }
        });
        let follow = self.follow(true, device, pulse, opened.clone(), on_lost);
        let stream = with_buffer(pulse, config, |config| {
            let mut deliver = deliver.taker();
            let latency = latency.clone();
            let on_err = on_error(follow.once.clone(), denied.clone());
            if float {
                dev.build_input_stream::<f32, _, _>(
                    config,
                    move |data: &[f32], info: &cpal::InputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.callback.duration_since(t.capture)), Ordering::Relaxed);
                        if let Some(deliver) = deliver.get() {
                            deliver(&mut data.iter().copied());
                        }
                    },
                    on_err,
                    pulse.then_some(OPEN_TIMEOUT),
                )
            } else {
                dev.build_input_stream::<i16, _, _>(
                    config,
                    move |data: &[i16], info: &cpal::InputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.callback.duration_since(t.capture)), Ordering::Relaxed);
                        if let Some(deliver) = deliver.get() {
                            deliver(&mut data.iter().map(|s| f32::from(*s) / 32768.0));
                        }
                    },
                    on_err,
                    pulse.then_some(OPEN_TIMEOUT),
                )
            }
        });
        let stream = self.built(pulse, stream)?;
        #[cfg(target_os = "linux")]
        let stream = self.start(stream, pulse, |s: &cpal::Stream| s.play())?;
        #[cfg(not(target_os = "linux"))]
        stream.play().map_err(cpal_err)?;
        Ok(Box::new(Stream {
            _stream: stream,
            latency_ms: latency,
            denied,
            followed: follow.followed,
            _follow: follow.token,
            opened: reported(pulse, device, opened),
        }))
    }

    fn open_output(
        &self,
        device: Option<&DeviceId>,
        mut source: OutputSource,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let (dev, pulse, opened) = self.pick(device, false)?;
        let dev = dev.ok_or_else(|| {
            audio_err(if device.is_some() {
                "speaker not found"
            } else {
                "no speaker"
            })
        })?;
        let supported = dev.default_output_config().map_err(cpal_err)?;
        let (config, float) = open_config(supported, dev.supported_output_configs(), "speaker")?;
        let channels = usize::from(config.channels.max(1));
        let mut resampler =
            (config.sample_rate != RATE).then(|| Linear::new(RATE, config.sample_rate));
        let mut chunk = vec![0i16; FRAME_SAMPLES];
        let mut tmp: Vec<f32> = Vec::with_capacity(SCRATCH);
        let mut resampled: Vec<f32> = Vec::with_capacity(SCRATCH);
        let denied = Arc::new(AtomicBool::new(false));
        let latency = Arc::new(AtomicU32::new(0));
        // Makes sure `pending` holds `frames` device-rate mono samples.
        let produce = move |frames: usize, pending: &mut VecDeque<f32>| {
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
        let state = Handoff::new((produce, VecDeque::<f32>::with_capacity(SCRATCH)));
        let follow = self.follow(false, device, pulse, opened.clone(), on_lost);
        let stream = with_buffer(pulse, config, |config| {
            let mut state = state.taker();
            let latency = latency.clone();
            let on_err = on_error(follow.once.clone(), denied.clone());
            if float {
                dev.build_output_stream::<f32, _, _>(
                    config,
                    move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.playback.duration_since(t.callback)), Ordering::Relaxed);
                        let Some((produce, pending)) = state.get() else {
                            data.fill(0.0);
                            return;
                        };
                        produce(data.len() / channels, pending);
                        for frame in data.chunks_mut(channels) {
                            frame.fill(pending.pop_front().unwrap_or(0.0));
                        }
                    },
                    on_err,
                    pulse.then_some(OPEN_TIMEOUT),
                )
            } else {
                dev.build_output_stream::<i16, _, _>(
                    config,
                    move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                        let t = info.timestamp();
                        latency.store(ms(t.playback.duration_since(t.callback)), Ordering::Relaxed);
                        let Some((produce, pending)) = state.get() else {
                            data.fill(0);
                            return;
                        };
                        produce(data.len() / channels, pending);
                        for frame in data.chunks_mut(channels) {
                            frame.fill(to_i16(pending.pop_front().unwrap_or(0.0)));
                        }
                    },
                    on_err,
                    pulse.then_some(OPEN_TIMEOUT),
                )
            }
        });
        let stream = self.built(pulse, stream)?;
        #[cfg(target_os = "linux")]
        let stream = self.start(stream, pulse, |s: &cpal::Stream| s.play())?;
        #[cfg(not(target_os = "linux"))]
        stream.play().map_err(cpal_err)?;
        Ok(Box::new(Stream {
            _stream: stream,
            latency_ms: latency,
            denied,
            followed: follow.followed,
            _follow: follow.token,
            opened: reported(pulse, device, opened),
        }))
    }
}

/// The id a stream reports as the device it opened on ([`Running::opened`]). Without a sound server, "System default"
/// opens a constant name (ALSA's `default` PCM) whatever card is behind it, which says nothing about the device: then
/// none (review Minor 4), so a loss there is never taken for a return to the same device.
fn reported(pulse: bool, device: Option<&DeviceId>, opened: Option<String>) -> Option<String> {
    opened.filter(|_| pulse || device.is_some())
}

#[cfg(test)]
mod reported_tests {
    use super::{DeviceId, reported};

    #[test]
    fn system_default_without_a_sound_server_reports_no_device() {
        let id = || Some("alsa:default".to_owned());
        assert_eq!(reported(false, None, id()), None);
        assert_eq!(
            reported(false, Some(&DeviceId("alsa:hw:1,0".into())), id()),
            id(),
            "a picked device is its own id"
        );
        assert_eq!(
            reported(true, None, Some("pulseaudio:sink".into())).as_deref(),
            Some("pulseaudio:sink"),
            "the sound server resolves the default to its node"
        );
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
    fn a_hung_server_is_left_alone_for_the_backoff() {
        let mut slot: Option<Fake> = None;
        let mut hung_until = None;
        let (mut make, made) = counter();
        let asked = std::cell::Cell::new(0);
        let t0 = Instant::now();
        // The slow wait ends 2 s after the call began: the backoff runs from there.
        let ended = t0 + Duration::from_secs(2);
        // The clock reads the call's start, then (after the slow wait) 2 s later.
        let reads = std::cell::Cell::new(0);
        let mut call = |now: Instant, slot: &mut Option<Fake>, hung_until: &mut Option<Instant>| {
            reads.set(0);
            refresh_unless_hung(
                slot,
                hung_until,
                &mut make,
                |_, _| false,
                |_| true,
                || {
                    reads.set(reads.get() + 1);
                    if reads.get() == 1 {
                        now
                    } else {
                        now + Duration::from_secs(2)
                    }
                },
                |_| -> Result<u32, _> {
                    asked.set(asked.get() + 1);
                    Err(cpal::ErrorKind::HostUnavailable)
                },
            )
        };
        let err = call(t0, &mut slot, &mut hung_until).unwrap_err();
        assert!(format!("{err:?}").contains("HostUnavailable"), "{err:?}");
        assert_eq!((asked.get(), made.get()), (1, 1), "one ask, no reconnect");
        assert!(slot.is_none(), "the timed-out connection is dropped");
        assert_eq!(hung_until, Some(ended + HUNG_BACKOFF));
        // Within the backoff (measured from the end): no connecting, no asking.
        let err = call(ended + Duration::from_secs(4), &mut slot, &mut hung_until).unwrap_err();
        assert!(format!("{err:?}").contains("HostUnavailable"), "{err:?}");
        assert_eq!((asked.get(), made.get()), (1, 1));
        // After it: connects and asks again.
        assert!(call(ended + Duration::from_secs(6), &mut slot, &mut hung_until).is_err());
        assert_eq!((asked.get(), made.get()), (2, 2));
    }

    /// Review I1: a server that never says what its defaults are fails the whole listing, without listing nodes, and
    /// starts the backoff.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_server_that_never_names_its_defaults_fails_the_listing_and_backs_off() {
        let mut slot: Option<AtomicBool> = None;
        let mut hung_until = None;
        let nodes_asked = std::cell::Cell::new(0);
        let started = Instant::now();
        let got = refresh_unless_hung(
            &mut slot,
            &mut hung_until,
            || Ok(AtomicBool::new(false)),
            |_, _| false,
            |timed_out| timed_out.load(Ordering::Relaxed),
            Instant::now,
            |timed_out| {
                linux::server_listing(
                    || {
                        linux::answered(
                            timed_out,
                            linux::within(
                                Duration::from_millis(50),
                                futures::future::pending::<()>(),
                            ),
                        )
                        .map(|()| (None, None))
                    },
                    |_| {
                        nodes_asked.set(nodes_asked.get() + 1);
                        Ok(Vec::new())
                    },
                )
                .map(|_| ())
            },
        );
        let err = got.unwrap_err();
        assert!(format!("{err:?}").contains("HostUnavailable"), "{err:?}");
        assert_eq!(nodes_asked.get(), 0);
        assert!(slot.is_none(), "the timed-out connection is dropped");
        assert!(hung_until.is_some_and(|until| until >= started + HUNG_BACKOFF));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_failure_without_a_timeout_does_not_start_the_backoff() {
        let mut slot: Option<Fake> = None;
        let mut hung_until = None;
        let (make, _made) = counter();
        let got = refresh_unless_hung(
            &mut slot,
            &mut hung_until,
            make,
            |_, _| false,
            |_| false,
            Instant::now,
            |_| -> Result<u32, _> { Err(cpal::ErrorKind::HostUnavailable) },
        );
        assert!(got.is_err());
        assert!(hung_until.is_none());
    }

    #[test]
    fn the_poller_skips_a_tick_while_the_slot_is_held() {
        let host = CpalHost {
            slot: Mutex::new(Slot {
                conn: None,
                backoff: FIRST_RETRY,
                hung_until: None,
            }),
            follower: DefaultFollower::default(),
            me: Weak::new(),
        };
        let held = host.slot.lock().unwrap();
        assert!(host.poll_now().is_none(), "no wait on a held slot");
        drop(held);
    }

    fn idle_host() -> CpalHost {
        CpalHost {
            slot: Mutex::new(Slot {
                conn: None,
                backoff: FIRST_RETRY,
                hung_until: None,
            }),
            follower: DefaultFollower::default(),
            me: Weak::new(),
        }
    }

    /// The next open fails at once, with no connection made: the slot is in its backoff.
    /// The host is inside its backoff and an open fails at once: the check is on `hung_until`, not on a tight wall-clock
    /// bound that a loaded CI runner can miss. The open still answers well inside an open's own timeout.
    fn assert_backing_off(host: &CpalHost) {
        let until = host.slot.lock().unwrap().hung_until;
        assert!(
            until.is_some_and(|until| until > Instant::now() + Duration::from_secs(1)),
            "the backoff runs: {until:?}"
        );
        let started = Instant::now();
        let got = host.open_input(None, Box::new(|_| {}), Box::new(|| {}));
        assert!(started.elapsed() < OPEN_TIMEOUT / 2);
        assert_eq!(
            host.slot.lock().unwrap().hung_until,
            until,
            "the open did not try the server again"
        );
        let Err(err) = got else {
            panic!("an open during the backoff fails")
        };
        assert!(format!("{err:?}").contains("HostUnavailable"), "{err:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_play_that_never_answers_gives_up_and_backs_off() {
        let host = idle_host();
        // The play waits until the test ends (the sender drops), standing in for a server that never answers.
        let (never, waits) = mpsc::channel::<()>();
        let started = Instant::now();
        let got = host.start((), true, move |_| {
            let _ = waits.recv();
            Ok(())
        });
        assert!(started.elapsed() < OPEN_TIMEOUT + Duration::from_secs(1));
        let Err(err) = got else {
            panic!("a play that never answers fails")
        };
        assert!(format!("{err:?}").contains("HostUnavailable"), "{err:?}");
        assert_backing_off(&host);
        drop(never);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_play_that_answers_returns_its_stream() {
        let host = idle_host();
        assert_eq!(host.start(7, true, |_| Ok(())).unwrap(), 7);
        let refused = host.start(7, true, |_| {
            Err(cpal::Error::with_message(cpal::ErrorKind::DeviceBusy, "x"))
        });
        assert!(format!("{:?}", refused.err()).contains("DeviceBusy"));
        assert!(host.slot.lock().unwrap().hung_until.is_none());
    }

    #[test]
    fn a_build_timeout_backs_off_but_an_unplug_does_not() {
        let timeout = || {
            Err::<(), _>(cpal::Error::with_message(
                cpal::ErrorKind::DeviceNotAvailable,
                "Stream creation timed out",
            ))
        };
        let unplug = || {
            Err::<(), _>(cpal::Error::with_message(
                cpal::ErrorKind::DeviceNotAvailable,
                "the device was unplugged",
            ))
        };
        let host = idle_host();
        assert!(host.built(true, unplug()).is_err());
        assert!(
            host.built(false, timeout()).is_err(),
            "not the sound server"
        );
        assert!(host.slot.lock().unwrap().hung_until.is_none());
        assert!(host.built(true, timeout()).is_err());
        assert!(host.slot.lock().unwrap().hung_until.is_some());
        assert_backing_off(&host);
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

    #[cfg(target_os = "linux")]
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
        // libasound is linked, but the host also needs alsa-lib's config (`alsa.conf`), which a minimal container can
        // lack: such a machine gives nothing to check and says so. CI installs the full package, so there it must
        // build.
        let host = match cpal::host_from_id(cpal::HostId::Alsa) {
            Ok(host) => host,
            Err(e) if std::env::var_os("CI").is_some() => panic!("ALSA host on CI: {e}"),
            Err(_) => {
                eprintln!("skipped: no ALSA host on this machine (alsa-lib's config is missing)");
                return None;
            }
        };
        Some(Conn {
            host: Arc::new(host),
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
        assert!(c.listing().unwrap().list.fallback);
        let Some(c) = alsa_conn(false) else { return };
        assert!(!c.listing().unwrap().list.fallback);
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
        assert!(!ids.is_empty(), "ALSA listed nothing");
        let list = c.listing().unwrap().list;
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

#[cfg(test)]
mod default_follower {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn list(default_input: &str, default_output: &str) -> DeviceList {
        let d = |id: &str| Device {
            id: id.to_owned(),
            name: String::new(),
        };
        DeviceList {
            inputs: vec![d(default_input)],
            outputs: vec![d(default_output)],
            default_input: Some(d(default_input)),
            default_output: Some(d(default_output)),
            fallback: false,
        }
    }

    fn counting() -> (OnLost, Arc<AtomicUsize>) {
        let n = Arc::new(AtomicUsize::new(0));
        let m = n.clone();
        (
            Box::new(move || {
                m.fetch_add(1, Ordering::SeqCst);
            }),
            n,
        )
    }

    #[test]
    fn system_default_follows_a_default_change() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let (_token, _) = f.track(true, "pulseaudio:a".into(), on_lost);
        f.observe(&list("pulseaudio:a", "pulseaudio:x"));
        assert_eq!(fired.load(Ordering::SeqCst), 0, "the default did not move");
        // The output default moving is not the input's business.
        f.observe(&list("pulseaudio:a", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 0);
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 1);
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        f.observe(&list("pulseaudio:c", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 1, "once per stream");
    }

    #[test]
    fn an_output_follows_the_output_default() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let (_token, _) = f.track(false, "pulseaudio:x".into(), on_lost);
        f.observe(&list("pulseaudio:b", "pulseaudio:x"));
        assert_eq!(fired.load(Ordering::SeqCst), 0);
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_explicit_device_ignores_default_changes() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let chosen = DeviceId("pulseaudio:a".into());
        let followed = follow(
            &f,
            true,
            Some(&chosen),
            true,
            Some("pulseaudio:a".into()),
            on_lost,
        );
        assert_eq!(
            f.tracked(),
            0,
            "an explicit choice never follows the default"
        );
        // It is watched for presence (fix round 2), so it holds a token and starts the poller.
        assert!(followed.token.is_some() && followed.poll);
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 0);
        // Another host (ALSA's `default` follows the default on its own) is not tracked either.
        let (on_lost, _) = counting();
        let alsa = follow(&f, true, None, false, Some("alsa:default".into()), on_lost);
        assert_eq!(f.tracked(), 0);
        assert!(alsa.token.is_none());
        // System default on the sound server is, and the first one starts the poller.
        let (on_lost, fired) = counting();
        let default = follow(&f, true, None, true, Some("pulseaudio:a".into()), on_lost);
        assert_eq!(f.tracked(), 1);
        assert!(default.token.is_some() && !default.poll, "one poller runs");
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_dropped_stream_is_not_called() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let (token, poll) = f.track(true, "pulseaudio:a".into(), on_lost);
        assert!(poll, "the first tracked stream starts the poller");
        drop(token);
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 0);
        assert!(!f.keep_polling(), "nothing left to follow: the poller ends");
        let (on_lost, _) = counting();
        let (_token, poll) = f.track(true, "pulseaudio:b".into(), on_lost);
        assert!(poll, "and the next stream starts it again");
    }

    #[test]
    fn a_list_without_a_default_or_from_the_fallback_moves_nothing() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let (_token, _) = f.track(true, "pulseaudio:a".into(), on_lost);
        // A failed listing reads as an empty list; a fallback list carries ALSA ids.
        f.observe(&DeviceList::default());
        let mut alsa = list("alsa:default", "alsa:default");
        alsa.fallback = true;
        f.observe(&alsa);
        assert_eq!(fired.load(Ordering::SeqCst), 0);
        assert!(f.keep_polling());
    }

    #[test]
    fn a_loss_and_a_default_change_fire_once_in_total() {
        let f = DefaultFollower::default();
        let (on_lost, fired) = counting();
        let denied = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let followed = follow(&f, true, None, true, Some("pulseaudio:a".into()), on_lost);
        // The default moves first: the stream's own loss afterwards is not reported again, and is no withdrawn access.
        f.observe(&list("pulseaudio:b", "pulseaudio:y"));
        assert!(
            followed.followed.load(Ordering::Acquire),
            "the worker reads a follow as no failure"
        );
        let mut on_err = on_error(followed.once.clone(), denied.clone());
        on_err(cpal::Error::new(cpal::ErrorKind::PermissionDenied));
        assert_eq!(fired.load(Ordering::SeqCst), 1);
        assert!(
            !denied.load(Ordering::Acquire),
            "a default change is not withdrawn access"
        );

        // The other order: a real loss first, then the default moves.
        let (on_lost, fired) = counting();
        let followed = follow(&f, true, None, true, Some("pulseaudio:a".into()), on_lost);
        let mut on_err = on_error(followed.once.clone(), denied.clone());
        on_err(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        f.observe(&list("pulseaudio:c", "pulseaudio:y"));
        assert_eq!(fired.load(Ordering::SeqCst), 1);
        assert!(!denied.load(Ordering::Acquire));
        assert!(
            !followed.followed.load(Ordering::Acquire),
            "a real loss is not a follow"
        );
    }

    /// A host for the poller: its default input and the server's nodes are whatever the test set, and a list can
    /// panic.
    struct Scripted {
        follower: DefaultFollower,
        default_input: Mutex<&'static str>,
        /// Every node the server has, before the picker's filters (`None`: the listing said nothing about presence).
        present: Mutex<Option<Vec<&'static str>>>,
        panics: bool,
        /// The host is busy: the poller's tick is skipped.
        busy: std::sync::atomic::AtomicBool,
    }

    /// The panic the scripted list raises: the quiet hook swallows this one only.
    const SCRIPTED_PANIC: &str = "a scripted list that panics";

    impl Follows for Scripted {
        fn follower(&self) -> &DefaultFollower {
            &self.follower
        }

        fn poll_now(&self) -> Option<Listing> {
            if self.busy.load(Ordering::SeqCst) {
                return None;
            }
            Some(self.list_now())
        }

        fn list_now(&self) -> Listing {
            assert!(!self.panics, "{SCRIPTED_PANIC}");
            let d = *self.default_input.lock().unwrap();
            Listing {
                list: list(d, "pulseaudio:x"),
                present: self
                    .present
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|ids| ids.iter().map(|i| (*i).to_owned()).collect()),
            }
        }
    }

    fn scripted(panics: bool) -> Arc<Scripted> {
        Arc::new(Scripted {
            follower: DefaultFollower::default(),
            default_input: Mutex::new("pulseaudio:a"),
            present: Mutex::new(Some(vec!["pulseaudio:a", "pulseaudio:x"])),
            panics,
            busy: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Runs the poller tick by tick: `step` sends one tick and returns once the poller waits again, so that tick (and
    /// every callback it fired) has run to its end. Dropping the ticker ends the poller.
    struct Ticker {
        tick: Option<mpsc::Sender<()>>,
        ready: mpsc::Receiver<()>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Ticker {
        fn start(host: &Arc<Scripted>) -> Ticker {
            let (tick, ticks) = mpsc::channel::<()>();
            let (tx_ready, ready) = mpsc::channel::<()>();
            let me = Arc::downgrade(host);
            let thread = std::thread::spawn(move || {
                poll_while(me, move || {
                    let _ = tx_ready.send(());
                    ticks.recv().is_ok()
                })
            });
            ready.recv().unwrap();
            Ticker {
                tick: Some(tick),
                ready,
                thread: Some(thread),
            }
        }

        fn step(&self) {
            self.tick.as_ref().unwrap().send(()).unwrap();
            self.ready.recv().unwrap();
        }

        fn stop(mut self) {
            self.tick = None;
            self.thread.take().unwrap().join().unwrap();
        }

        /// Sends one more tick and expects the poller to end on it by itself (nothing left to follow): it returns
        /// instead of waiting again, so no ready signal comes, and the thread joins.
        fn ends_on_next_tick(mut self) {
            self.tick.as_ref().unwrap().send(()).unwrap();
            assert!(
                self.ready.recv().is_err(),
                "the poller waits again instead of ending"
            );
            self.thread.take().unwrap().join().unwrap();
        }
    }

    impl Drop for Ticker {
        fn drop(&mut self) {
            self.tick = None;
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    fn sending() -> (OnLost, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        (
            Box::new(move || {
                let _ = tx.send(());
            }),
            rx,
        )
    }

    #[test]
    fn a_picked_node_that_vanishes_is_a_loss_once() {
        let host = scripted(false);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a", "pulseaudio:probe"]);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:probe".into());
        let watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_lost,
        );
        assert!(watched.poll);
        let ticker = Ticker::start(&host);
        ticker.step();
        assert!(fired.try_recv().is_err(), "present: nothing fires");
        // The server moved the stream elsewhere when its node went (it reports no error): the poller tells, once the
        // node has been missing from two listings in a row.
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a"]);
        ticker.step();
        assert!(fired.try_recv().is_err(), "absent once: nothing fires yet");
        ticker.step();
        assert!(fired.try_recv().is_ok(), "a vanished picked node is a loss");
        assert!(
            !watched.followed.load(Ordering::Acquire),
            "a vanish is a real loss, not a follow: the notice shows"
        );
        // Spent and dropped from the follower: once the ticker has ended the poller, a later listing calls nothing.
        ticker.stop();
        let gone: std::collections::HashSet<String> = ["pulseaudio:a".to_owned()].into();
        for _ in 0..2 {
            host.follower
                .observe_with(&list("pulseaudio:a", "pulseaudio:x"), Some(&gone));
        }
        assert!(fired.try_recv().is_err(), "once");
    }

    #[test]
    fn a_busy_host_skips_the_polling_tick() {
        let host = scripted(false);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a"]);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:probe".into());
        let _watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_lost,
        );
        let ticker = Ticker::start(&host);
        host.busy.store(true, Ordering::SeqCst);
        for _ in 0..3 {
            ticker.step();
        }
        assert!(fired.try_recv().is_err(), "skipped ticks count no absence");
        host.busy.store(false, Ordering::SeqCst);
        ticker.step();
        assert!(fired.try_recv().is_err(), "absent once");
        ticker.step();
        assert!(fired.try_recv().is_ok(), "two real listings in a row");
        ticker.stop();
    }

    /// Task 2 review N1: a node the server recreates under the same name (WirePlumber restarting) is missing from one
    /// listing only. That is no loss: a listing that has it again starts the count over, and only two listings in a row
    /// without it fire, once.
    #[test]
    fn a_picked_node_missing_from_one_listing_is_no_loss() {
        let host = scripted(false);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a", "pulseaudio:probe"]);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:probe".into());
        let _watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_lost,
        );
        let ticker = Ticker::start(&host);
        let present = |ids: Option<Vec<&'static str>>| *host.present.lock().unwrap() = ids;
        // Absent, back, absent: never two in a row.
        present(Some(vec!["pulseaudio:a"]));
        ticker.step();
        present(Some(vec!["pulseaudio:a", "pulseaudio:probe"]));
        ticker.step();
        present(Some(vec!["pulseaudio:a"]));
        ticker.step();
        assert!(
            fired.try_recv().is_err(),
            "absent once at a time: nothing fires"
        );
        // A listing that says nothing about presence neither counts nor starts over; the next absent one is the second.
        present(None);
        ticker.step();
        assert!(fired.try_recv().is_err());
        present(Some(vec!["pulseaudio:a"]));
        ticker.step();
        assert!(fired.try_recv().is_ok(), "absent twice in a row: one loss");
        assert!(fired.try_recv().is_err(), "one");
        ticker.stop();
    }

    #[test]
    fn a_present_picked_node_never_fires() {
        let host = scripted(false);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:a".into());
        let _watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:a".into()),
            on_lost,
        );
        let ticker = Ticker::start(&host);
        ticker.step();
        // The default moves away from the picked node: an explicit choice stays.
        *host.default_input.lock().unwrap() = "pulseaudio:b";
        ticker.step();
        // A listing that says nothing about presence (failed, or the ALSA fallback) moves nothing either.
        *host.present.lock().unwrap() = None;
        ticker.step();
        assert!(fired.try_recv().is_err());
        ticker.stop();
    }

    #[test]
    fn a_followed_stream_on_a_vanished_node_is_still_a_follow_or_a_loss_not_both() {
        // "System default" on a node that goes: the default moves too, so the follow reports it, silently, once.
        let host = scripted(false);
        let (on_lost, fired) = sending();
        let followed = follow(
            &host.follower,
            true,
            None,
            true,
            Some("pulseaudio:a".into()),
            on_lost,
        );
        let ticker = Ticker::start(&host);
        *host.default_input.lock().unwrap() = "pulseaudio:b";
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:b", "pulseaudio:x"]);
        ticker.step();
        assert!(fired.try_recv().is_ok());
        assert!(followed.followed.load(Ordering::Acquire));
        ticker.stop();
        host.follower.observe(&list("pulseaudio:c", "pulseaudio:x"));
        assert!(fired.try_recv().is_err(), "once");
    }

    /// Serialises the tests that swap the process-wide panic hook.
    static HOOK: Mutex<()> = Mutex::new(());

    /// Runs `f` with a panic hook that swallows the panic whose message is `expected` and hands any other to the hook
    /// that was installed, then puts that hook back. The hook is process-wide, so a panic of a test running in
    /// parallel still reaches the previous hook and prints as before; only `expected` is silenced.
    fn quietly<T>(expected: &'static str, f: impl FnOnce() -> T) -> T {
        let _serial = HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let previous: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send> =
            Arc::from(std::panic::take_hook());
        let forward = previous.clone();
        std::panic::set_hook(Box::new(move |info| {
            let message = info
                .payload()
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| info.payload().downcast_ref::<&str>().copied());
            if message != Some(expected) {
                forward(info);
            }
        }));
        let out = f();
        drop(std::panic::take_hook());
        std::panic::set_hook(Box::new(move |info| previous(info)));
        out
    }

    /// Runs the poller on a thread; each `()` sent is one tick, and dropping the sender ends it.
    fn poller(host: &Arc<Scripted>) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (tick, ticks) = mpsc::channel::<()>();
        let me = Arc::downgrade(host);
        let t = std::thread::spawn(move || poll_while(me, move || ticks.recv().is_ok()));
        (tick, t)
    }

    #[test]
    fn the_poller_lists_and_moves_a_followed_stream() {
        let host = scripted(false);
        let (tx, fired) = mpsc::channel();
        let (_token, start) = host.follower.track(
            true,
            "pulseaudio:a".into(),
            Box::new(move || {
                let _ = tx.send(());
            }),
        );
        assert!(start);
        let ticker = Ticker::start(&host);
        ticker.step();
        assert!(
            fired.try_recv().is_err(),
            "the default did not move: nothing fires"
        );
        *host.default_input.lock().unwrap() = "pulseaudio:b";
        ticker.step();
        // The only way the callback runs is the poller's list reaching `observe`.
        assert!(fired.try_recv().is_ok(), "the default move is followed");
        ticker.stop();
    }

    /// Every caller (a call's capture and playout, Settings → Voice, the mic test) shares one host, so one connection
    /// pair and one poller. Building it connects nothing, so this runs without a sound server.
    #[test]
    fn system_is_one_host_per_process() {
        let (a, b) = (system(), system());
        assert!(std::ptr::addr_eq(Arc::as_ptr(&a), Arc::as_ptr(&b)));
    }

    /// A call on "System default" input and a picked output on one host: one poller serves both, a default move
    /// moves only the System-default stream, and a vanished picked node is a loss for its own stream only.
    #[test]
    fn one_poller_follows_every_stream_of_the_host() {
        let host = scripted(false);
        *host.present.lock().unwrap() =
            Some(vec!["pulseaudio:a", "pulseaudio:x", "pulseaudio:probe"]);
        let (on_in, fired_in) = sending();
        let (on_out, fired_out) = sending();
        let input = follow(
            &host.follower,
            true,
            None,
            true,
            Some("pulseaudio:a".into()),
            on_in,
        );
        assert!(input.poll, "the first stream starts the poller");
        let picked = DeviceId("pulseaudio:probe".into());
        let output = follow(
            &host.follower,
            false,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_out,
        );
        assert!(!output.poll, "the running poller serves the second stream");
        let ticker = Ticker::start(&host);
        *host.default_input.lock().unwrap() = "pulseaudio:b";
        ticker.step();
        assert!(fired_in.try_recv().is_ok(), "the default move is followed");
        assert!(fired_in.try_recv().is_err(), "once");
        assert!(fired_out.try_recv().is_err(), "a picked node stays");
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:b", "pulseaudio:x"]);
        ticker.step();
        ticker.step();
        assert!(fired_out.try_recv().is_ok(), "the vanished node is a loss");
        assert!(fired_out.try_recv().is_err(), "once");
        assert!(fired_in.try_recv().is_err());
        drop((input, output));
        ticker.ends_on_next_tick();
    }

    /// Settings → Voice lists every second through the same host while a call runs. Its listings neither count a
    /// picked node's absence nor start the count over: only the poller's do, one second apart, so a node missing from
    /// one second of listings (WirePlumber restarting) is still no loss.
    #[test]
    fn a_listing_outside_the_poller_counts_no_miss() {
        let host = scripted(false);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a", "pulseaudio:probe"]);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:probe".into());
        let _watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_lost,
        );
        let ticker = Ticker::start(&host);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a"]);
        for _ in 0..5 {
            host.list_observed();
        }
        assert!(fired.try_recv().is_err(), "outside listings count no miss");
        ticker.step();
        assert!(fired.try_recv().is_err(), "the poller's first miss");
        // The node back in Settings' listings only: they start no count over, so the poller's next miss is its second.
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a", "pulseaudio:probe"]);
        for _ in 0..5 {
            host.list_observed();
        }
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a"]);
        assert!(
            fired.try_recv().is_err(),
            "outside listings with the node are no loss"
        );
        ticker.step();
        assert!(fired.try_recv().is_ok(), "the poller's second miss: a loss");
        assert!(fired.try_recv().is_err(), "once");
        ticker.stop();
    }

    /// [`AudioHost::list`] (Settings → Voice's listing) goes through [`Follows::list_observed`], which counts no
    /// picked node's absence however many listings miss it.
    #[test]
    fn the_hosts_own_listing_counts_no_miss() {
        let host = scripted(false);
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a", "pulseaudio:probe"]);
        let (on_lost, fired) = sending();
        let picked = DeviceId("pulseaudio:probe".into());
        let _watched = follow(
            &host.follower,
            true,
            Some(&picked),
            true,
            Some("pulseaudio:probe".into()),
            on_lost,
        );
        *host.present.lock().unwrap() = Some(vec!["pulseaudio:a"]);
        for _ in 0..usize::from(VANISHED_AFTER) * 3 {
            host.list_observed();
        }
        assert!(
            fired.try_recv().is_err(),
            "the host's listings count no miss"
        );
    }

    /// A cpal error logs its kind only: cpal 0.18's one error struct carries a backend's text, which can name a
    /// device.
    #[test]
    fn a_cpal_error_names_its_kind_and_not_its_device() {
        let e = cpal::Error::with_message(cpal::ErrorKind::DeviceNotAvailable, "Jonas's AirPods");
        let text = cpal_err(e).to_string();
        assert!(text.contains("DeviceNotAvailable"), "{text}");
        assert!(!text.contains("AirPods"), "{text}");
    }

    /// A listing outside the poller still moves a System-default stream: the default it reads is current.
    #[test]
    fn a_listing_outside_the_poller_still_follows_the_default() {
        let host = scripted(false);
        let (on_lost, fired) = sending();
        let followed = follow(
            &host.follower,
            true,
            None,
            true,
            Some("pulseaudio:a".into()),
            on_lost,
        );
        *host.default_input.lock().unwrap() = "pulseaudio:b";
        list_and_observe(&*host, Presence::Ignore);
        assert!(fired.try_recv().is_ok(), "the default move is followed");
        assert!(fired.try_recv().is_err(), "once");
        assert!(followed.followed.load(Ordering::Acquire));
    }

    #[test]
    fn a_poller_with_nothing_to_follow_ends_and_the_next_stream_starts_one() {
        let host = scripted(false);
        let (token, _) = host
            .follower
            .track(true, "pulseaudio:a".into(), Box::new(|| {}));
        let (tick, t) = poller(&host);
        drop(token);
        tick.send(()).unwrap();
        t.join().unwrap();
        let (_token, start) = host
            .follower
            .track(true, "pulseaudio:a".into(), Box::new(|| {}));
        assert!(start);
    }

    #[test]
    fn a_poller_that_panics_lets_the_next_stream_start_one() {
        let host = scripted(true);
        let (_token, start) = host
            .follower
            .track(true, "pulseaudio:a".into(), Box::new(|| {}));
        assert!(start);
        let (tick, t) = poller(&host);
        let panicked = quietly(SCRIPTED_PANIC, || {
            tick.send(()).unwrap();
            t.join().is_err()
        });
        assert!(panicked, "the scripted list panicked");
        let (_token2, start) = host
            .follower
            .track(true, "pulseaudio:a".into(), Box::new(|| {}));
        assert!(start, "a panicked poller does not leave `polling` set");
    }

    #[test]
    fn the_sound_server_gets_a_10ms_buffer_and_falls_back_to_its_default() {
        let config = cpal::StreamConfig {
            channels: 1,
            sample_rate: RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let mut asked = Vec::new();
        let built = with_buffer(true, config, |c| {
            asked.push(c.buffer_size);
            Ok::<_, cpal::Error>(())
        });
        assert!(built.is_ok());
        assert_eq!(asked, [cpal::BufferSize::Fixed(FRAME_SAMPLES as u32)]);
        // 10 ms at the node's own rate: the frames are device frames.
        for (rate, frames) in [(44_100, 441), (96_000, 960), (192_000, 1920)] {
            let mut asked = Vec::new();
            with_buffer(
                true,
                cpal::StreamConfig {
                    sample_rate: rate,
                    ..config
                },
                |c| {
                    asked.push(c.buffer_size);
                    Ok::<_, cpal::Error>(())
                },
            )
            .unwrap();
            assert_eq!(asked, [cpal::BufferSize::Fixed(frames)], "{rate} Hz");
        }

        for refused in [
            cpal::ErrorKind::UnsupportedConfig,
            cpal::ErrorKind::InvalidInput,
        ] {
            let mut asked = Vec::new();
            let built = with_buffer(true, config, |c| {
                asked.push(c.buffer_size);
                if c.buffer_size == cpal::BufferSize::Default {
                    Ok(())
                } else {
                    Err(cpal::Error::new(refused))
                }
            });
            assert!(built.is_ok(), "{refused:?}");
            assert_eq!(
                asked,
                [
                    cpal::BufferSize::Fixed(FRAME_SAMPLES as u32),
                    cpal::BufferSize::Default
                ]
            );
        }

        // Any other failure is the failure; a refused default is not retried again.
        let mut tries = 0;
        let busy = with_buffer(true, config, |_| {
            tries += 1;
            Err::<(), _>(cpal::Error::new(cpal::ErrorKind::DeviceBusy))
        });
        assert!(busy.is_err());
        assert_eq!(tries, 1);
        let mut tries = 0;
        let refused = with_buffer(true, config, |_| {
            tries += 1;
            Err::<(), _>(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig))
        });
        assert!(refused.is_err());
        assert_eq!(tries, 2);

        // Other hosts keep their own default.
        let mut asked = Vec::new();
        with_buffer(false, config, |c| {
            asked.push(c.buffer_size);
            Ok::<_, cpal::Error>(())
        })
        .unwrap();
        assert_eq!(asked, [cpal::BufferSize::Default]);
    }

    #[test]
    fn a_handoff_gives_its_state_to_the_build_that_runs() {
        let h = Handoff::new(7u32);
        let mut idle = h.taker();
        drop(h.taker()); // a build that failed never ran its callback
        let mut ran = h.taker();
        assert_eq!(ran.get().copied(), Some(7));
        *ran.get().unwrap() += 1;
        assert_eq!(ran.get().copied(), Some(8));
        assert_eq!(
            idle.get(),
            None,
            "the state went to the first callback that ran"
        );
    }
}

#[cfg(test)]
mod stream_config_tests {
    use super::stream_config;
    use cpal::SampleFormat as F;
    use cpal::{SupportedBufferSize, SupportedStreamConfig, SupportedStreamConfigRange};

    fn default(format: F, rate: u32, channels: u16) -> SupportedStreamConfig {
        SupportedStreamConfig::new(channels, rate, SupportedBufferSize::Unknown, format)
    }

    fn range(format: F, min: u32, max: u32, channels: u16) -> SupportedStreamConfigRange {
        SupportedStreamConfigRange::new(channels, min, max, SupportedBufferSize::Unknown, format)
    }

    #[test]
    fn a_24_bit_default_falls_back_to_float() {
        let ranges = vec![
            range(F::I24, 48_000, 48_000, 2),
            range(F::F32, 48_000, 48_000, 2),
            range(F::I16, 48_000, 48_000, 2),
        ];
        let (config, float) =
            stream_config(default(F::I24, 48_000, 2), ranges.into_iter()).unwrap();
        assert!(float);
        assert_eq!((config.sample_rate, config.channels), (48_000, 2));
    }

    #[test]
    fn a_24_bit_default_falls_back_to_16_bit() {
        let ranges = vec![
            range(F::I24, 48_000, 48_000, 2),
            range(F::I16, 48_000, 48_000, 2),
        ];
        let (config, float) =
            stream_config(default(F::I24, 48_000, 2), ranges.into_iter()).unwrap();
        assert!(!float);
        assert_eq!((config.sample_rate, config.channels), (48_000, 2));
    }

    #[test]
    fn a_float_default_is_kept() {
        let d = default(F::F32, 44_100, 1);
        let (config, float) = stream_config(d, std::iter::empty()).unwrap();
        assert!(float);
        assert_eq!(config, d.config());
    }

    #[test]
    fn a_device_with_only_24_bit_is_refused() {
        let ranges = vec![range(F::I24, 44_100, 48_000, 2)];
        assert!(stream_config(default(F::I24, 48_000, 2), ranges.into_iter()).is_none());
    }

    #[test]
    fn the_default_rate_is_kept_when_offered() {
        let ranges = vec![
            range(F::F32, 48_000, 48_000, 2),
            range(F::F32, 44_100, 44_100, 2),
        ];
        let (config, _) = stream_config(default(F::I24, 44_100, 2), ranges.into_iter()).unwrap();
        assert_eq!(config.sample_rate, 44_100);
    }

    #[test]
    fn the_nearest_rate_to_48k_is_taken_when_the_default_is_not_offered() {
        let ranges = vec![
            range(F::I16, 8_000, 44_100, 1),
            range(F::I16, 8_000, 96_000, 2),
        ];
        let (config, _) = stream_config(default(F::I24, 192_000, 2), ranges.into_iter()).unwrap();
        assert_eq!((config.sample_rate, config.channels), (48_000, 2));
    }
}
