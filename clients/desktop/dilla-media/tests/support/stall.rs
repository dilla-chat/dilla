//! Evidence for a timing test's window: pressure-stall totals, major faults and the longest scheduling stall.
//!
//! This classifies nothing. A test that fails on a timing assertion appends [`Window::finish`]'s text to its panic
//! message, so the next real failure carries the data to calibrate a rule from (item 1 of the polish-3 design; the
//! first calibration attempt found no signal). Passing runs print nothing.
//!
//! The longest scheduling stall is measured by a sampler thread that sleeps a fixed tick and records its largest
//! oversleep: a whole-process stall (the lead for #214: 112-128 ms) shows as one big oversleep, while a single
//! counter such as schedstat run-delay would only give a sum and no worst case.

#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(5);

/// The `total=` of the `some` line of a PSI file, in µs.
pub fn parse_psi_total(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace()
        .find_map(|f| f.strip_prefix("total="))?
        .parse()
        .ok()
}

/// Field 12 (majflt) of `/proc/<pid>/stat`, counted after the last `)`.
pub fn parse_major_faults(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the `)`, field 3 (state) is the first token, so field 12 is the tenth.
    rest.split_whitespace().nth(9)?.parse().ok()
}

/// The cgroup v2 path of `/proc/self/cgroup` (`0::/user.slice/...`), without the leading slash.
pub fn parse_cgroup_path(text: &str) -> Option<&str> {
    let path = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    Some(path.trim_start_matches('/'))
}

/// One pressure source: its totals and whether they are the test's own cgroup's or the whole host's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pressure {
    pub host: bool,
    pub memory_us: u64,
    pub io_us: u64,
    pub cpu_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    pub pressure: Option<Pressure>,
    pub major_faults: Option<u64>,
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn pressure_pair(memory: &str, io: &str, cpu: &str, host: bool) -> Option<Pressure> {
    Some(Pressure {
        host,
        memory_us: parse_psi_total(&read(memory)?)?,
        io_us: parse_psi_total(&read(io)?)?,
        cpu_us: parse_psi_total(&read(cpu)?)?,
    })
}

pub fn snapshot() -> Snapshot {
    let cgroup = read("/proc/self/cgroup").and_then(|t| {
        let dir = format!("/sys/fs/cgroup/{}", parse_cgroup_path(&t)?);
        pressure_pair(
            &format!("{dir}/memory.pressure"),
            &format!("{dir}/io.pressure"),
            &format!("{dir}/cpu.pressure"),
            false,
        )
    });
    let pressure = cgroup.or_else(|| {
        pressure_pair(
            "/proc/pressure/memory",
            "/proc/pressure/io",
            "/proc/pressure/cpu",
            true,
        )
    });
    Snapshot {
        pressure,
        major_faults: read("/proc/self/stat").and_then(|t| parse_major_faults(&t)),
    }
}

/// The evidence line for a window from its two snapshots and its longest scheduling stall.
pub fn format_evidence(
    before: &Snapshot,
    after: &Snapshot,
    longest_stall: Option<Duration>,
) -> String {
    let pressure = match (before.pressure, after.pressure) {
        (Some(a), Some(b)) if a.host == b.host => {
            let source = if a.host { "host" } else { "cgroup" };
            format!(
                "{source} memory PSI total +{} µs, {source} io PSI total +{} µs, {source} cpu PSI total +{} µs",
                b.memory_us.saturating_sub(a.memory_us),
                b.io_us.saturating_sub(a.io_us),
                b.cpu_us.saturating_sub(a.cpu_us),
            )
        }
        _ => "pressure unavailable".to_string(),
    };
    let faults = match (before.major_faults, after.major_faults) {
        (Some(a), Some(b)) => format!("major faults +{}", b.saturating_sub(a)),
        _ => "major faults unavailable".to_string(),
    };
    let stall = match longest_stall {
        Some(d) => format!("longest scheduling stall {} ms", d.as_millis()),
        None => "scheduling stall unavailable".to_string(),
    };
    format!("window evidence: {pressure}, {faults}, {stall}")
}

/// The panic message of a gap over the limit: the gap, every run's gap, and the evidence of the failing run.
pub fn gap_failure_message(run: usize, gap: f64, gaps: &[f64], evidence: &str) -> String {
    format!("gap between queued tracks {gap:.0} ms in run {run}: {gaps:?}; {evidence}")
}

/// An open measurement window.
pub struct Window {
    before: Snapshot,
    stop: Arc<AtomicBool>,
    worst_us: Arc<AtomicU64>,
    sampler: Option<JoinHandle<()>>,
}

impl Window {
    pub fn begin() -> Window {
        let stop = Arc::new(AtomicBool::new(false));
        let worst_us = Arc::new(AtomicU64::new(0));
        let sampler = {
            let (stop, worst_us) = (stop.clone(), worst_us.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let t = Instant::now();
                    std::thread::sleep(TICK);
                    let over = t.elapsed().saturating_sub(TICK);
                    worst_us.fetch_max(over.as_micros() as u64, Ordering::Relaxed);
                }
            })
        };
        Window {
            before: snapshot(),
            stop,
            worst_us,
            sampler: Some(sampler),
        }
    }

    /// Closes the window and returns its evidence line.
    pub fn finish(mut self) -> String {
        let after = snapshot();
        self.stop.store(true, Ordering::Relaxed);
        let stall = self.sampler.take().and_then(|h| {
            h.join().ok()?;
            Some(Duration::from_micros(self.worst_us.load(Ordering::Relaxed)))
        });
        format_evidence(&self.before, &after, stall)
    }
}

/// A window dropped without `finish` (a panic inside it) still stops and joins its sampler.
impl Drop for Window {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.sampler.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psi_some_line_is_read() {
        let text = "some avg10=1.50 avg60=0.20 avg300=0.00 total=123456\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=99\n";
        assert_eq!(parse_psi_total(text), Some(123456));
        assert_eq!(parse_psi_total("garbage"), None);
    }

    #[test]
    fn major_faults_are_field_12() {
        assert_eq!(
            parse_major_faults("1234 (a b) S 1 2 3 4 5 6 7 8 99 0 0"),
            Some(99)
        );
        assert_eq!(parse_major_faults("garbage"), None);
    }

    #[test]
    fn the_cgroup_path_is_the_v2_line() {
        assert_eq!(
            parse_cgroup_path("0::/user.slice/app-helper_test_fixture.scope\n"),
            Some("user.slice/app-helper_test_fixture.scope")
        );
        assert_eq!(parse_cgroup_path("1:name=x:/a\n"), None);
    }

    fn snap(host: bool, mem: u64, io: u64, cpu: u64, faults: u64) -> Snapshot {
        Snapshot {
            pressure: Some(Pressure {
                host,
                memory_us: mem,
                io_us: io,
                cpu_us: cpu,
            }),
            major_faults: Some(faults),
        }
    }

    #[test]
    fn the_evidence_names_its_deltas_and_its_source() {
        let e = format_evidence(
            &snap(false, 100, 10, 7, 5),
            &snap(false, 1100, 60, 307, 9),
            Some(Duration::from_millis(120)),
        );
        assert_eq!(
            e,
            "window evidence: cgroup memory PSI total +1000 µs, cgroup io PSI total +50 µs, cgroup cpu PSI total +300 µs, major faults +4, longest scheduling stall 120 ms"
        );
        let h = format_evidence(&snap(true, 0, 0, 0, 0), &snap(true, 1, 2, 3, 4), None);
        assert!(h.contains("host memory PSI total +1 µs"), "{h}");
        assert!(h.contains("host cpu PSI total +3 µs"), "{h}");
        assert!(h.ends_with("scheduling stall unavailable"), "{h}");
    }

    #[test]
    fn unreadable_sources_say_unavailable() {
        let none = Snapshot {
            pressure: None,
            major_faults: None,
        };
        assert_eq!(
            format_evidence(&none, &none, None),
            "window evidence: pressure unavailable, major faults unavailable, scheduling stall unavailable"
        );
    }

    #[test]
    fn a_gap_over_the_limit_fails_with_its_evidence() {
        let m = gap_failure_message(1, 160.4, &[0.0, 160.4], "window evidence: x");
        assert!(
            m.starts_with("gap between queued tracks 160 ms in run 1"),
            "{m}"
        );
        assert!(m.ends_with("window evidence: x"), "{m}");
    }

    #[test]
    fn a_dropped_window_stops_its_sampler() {
        let window = Window::begin();
        let stop = window.stop.clone();
        assert_eq!(
            Arc::strong_count(&stop),
            3,
            "the window, the sampler and this test"
        );
        drop(window);
        // The sampler thread was joined, so its clone is gone; the flag is set.
        assert_eq!(Arc::strong_count(&stop), 1);
        assert!(stop.load(Ordering::Relaxed));
    }

    #[test]
    fn a_window_reports_without_panicking() {
        let line = Window::begin().finish();
        assert!(line.starts_with("window evidence: "), "{line}");
    }
}
