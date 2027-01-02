//! A silent audio host for the phones' walks (feature `testing`, never in a shipped library): the iPhone's walk on the simulator
//! runs a real call against the walk host (WALK.md) without the Mac's microphone or its speakers. Capture hands over silence and
//! playout takes the mix and drops it, both at the device's pace (48 kHz, 10 ms), so the call, its levels and its speaking run as
//! on a phone. Picked by the environment: `DILLA_SILENT_AUDIO=1` (the walk's launch environment).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dilla_media::MediaError;
use dilla_media::devices::{
    AudioHost, Device, DeviceId, DeviceList, InputSink, OnLost, OutputSource, Running,
};

/// The variable that picks it, and the value it must have.
pub const SWITCH: &str = "DILLA_SILENT_AUDIO";

/// A build with the silent host says so: scripts/check-engine-so.sh and the iPhone's check-release.sh refuse a library or app
/// that holds it. Called each time the host is picked, so a linker keeps it wherever the host is.
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn dilla_testing_build_silent_audio() {}

/// The silent host, where the environment asks for it.
pub fn from_env() -> Option<Arc<dyn AudioHost>> {
    (std::env::var_os(SWITCH).is_some_and(|v| v == "1")).then(|| {
        dilla_testing_build_silent_audio();
        Arc::new(Silent) as Arc<dyn AudioHost>
    })
}

const RATE: usize = 48_000;
/// One 10 ms period, as a phone's audio unit hands them over.
const PERIOD: usize = RATE / 100;

/// Silence in, nothing out, at a device's pace.
pub struct Silent;

fn device(name: &str) -> Device {
    Device {
        id: format!("silent-{name}"),
        name: format!("Silent {name}"),
    }
}

impl AudioHost for Silent {
    fn list(&self) -> DeviceList {
        DeviceList {
            inputs: vec![device("input")],
            outputs: vec![device("output")],
            default_input: Some(device("input")),
            default_output: Some(device("output")),
            fallback: false,
        }
    }

    fn open_input(
        &self,
        _: Option<&DeviceId>,
        mut sink: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let silence = [0i16; PERIOD];
        Ok(paced(move || sink(&silence)))
    }

    fn open_output(
        &self,
        _: Option<&DeviceId>,
        mut source: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let mut out = [0i16; PERIOD];
        Ok(paced(move || source(&mut out)))
    }
}

/// A stream: `tick` once a period on a thread of its own, until the stream is dropped.
struct Stream(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Running for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
        if let Some(thread) = self.1.take() {
            let _ = thread.join();
        }
    }
}

fn paced(mut tick: impl FnMut() + Send + 'static) -> Box<dyn Running> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let thread = std::thread::spawn(move || {
        let start = Instant::now();
        let mut n: u32 = 0;
        while !stopped.load(Ordering::Acquire) {
            tick();
            n = n.wrapping_add(1);
            // The device's clock: the next period is due 10 ms after this one began, late ones catch up.
            let due = start + Duration::from_millis(10) * n;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
    });
    Box::new(Stream(stop, Some(thread)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn capture_is_silence_at_the_devices_pace() {
        let (tx, rx) = mpsc::channel();
        let stream = Silent
            .open_input(
                None,
                Box::new(move |s: &[i16]| {
                    let _ = tx.send((s.len(), s.iter().all(|&x| x == 0)));
                }),
                Box::new(|| {}),
            )
            .expect("opens");
        let started = Instant::now();
        for _ in 0..10 {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(5)).expect("a period"),
                (PERIOD, true)
            );
        }
        // Ten periods are 100 ms of sound: not handed over faster than a device would.
        assert!(
            started.elapsed() >= Duration::from_millis(80),
            "{:?}",
            started.elapsed()
        );
        drop(stream);
    }

    #[test]
    fn playout_takes_the_mix_and_a_dropped_stream_stops() {
        let (tx, rx) = mpsc::channel();
        let stream = Silent
            .open_output(
                None,
                Box::new(move |out: &mut [i16]| {
                    let _ = tx.send(out.len());
                }),
                Box::new(|| {}),
            )
            .expect("opens");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).expect("a period"),
            PERIOD
        );
        drop(stream);
        // The thread is joined on drop: its sender is gone, so the channel ends once what it sent is read.
        while rx.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn it_is_picked_only_by_its_switch() {
        // The variable is the process's: read here as it is, never set (tests run side by side).
        assert_eq!(
            from_env().is_some(),
            std::env::var_os(SWITCH).is_some_and(|v| v == "1")
        );
        let list = Silent.list();
        assert_eq!((list.inputs.len(), list.outputs.len()), (1, 1));
    }
}
