//! Evidence for a timing test's window: pressure-stall totals, major faults and the longest scheduling stall.
//!
//! This classifies nothing. A test that fails on a timing assertion appends [`Window::finish`]'s text to its panic
//! message, so the next real failure carries the data to calibrate a rule from (item 1 of the polish-3 design; the
//! first calibration attempt found no signal). Passing runs print nothing.
//!
//! The longest scheduling stall is measured by a sampler thread that sleeps a fixed tick and records its largest
//! oversleep: a whole-process stall (the lead for #214: 112-128 ms) shows as one big oversleep, while a single
//! counter such as schedstat run-delay would only give a sum and no worst case.
//!
//! The media path runs in other processes than this test (#214 findings: the receiver is a `call-peer`, the SFU is
//! the host, the Bot is the host's child), so a window also watches the processes it is given and their descendants:
//! each one's major faults, and its threads' (`/proc/<pid>/task/<tid>/stat` and `schedstat`), named by `comm`. A major
//! fault blocks only the thread that takes it, so the busiest faulting threads are named.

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

/// The `comm` of a `/proc/<pid>/stat` line: between the first `(` and the last `)`.
pub fn parse_comm(stat: &str) -> Option<&str> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    (open < close).then(|| &stat[open + 1..close])
}

/// The run-queue wait (ns) of a `schedstat` line: its second field.
pub fn parse_schedstat_wait(text: &str) -> Option<u64> {
    text.split_whitespace().nth(1)?.parse().ok()
}

/// One thread of a watched process.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadSample {
    pub tid: u32,
    pub name: String,
    pub major_faults: u64,
    pub wait_ns: u64,
}

/// One watched process: its name, its major faults (all its threads', the exited ones' too) and its live threads.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessSample {
    pub pid: u32,
    pub name: String,
    pub major_faults: u64,
    pub threads: Vec<ThreadSample>,
}

fn sample_thread(pid: u32, tid: u32) -> Option<ThreadSample> {
    let stat = read(&format!("/proc/{pid}/task/{tid}/stat"))?;
    Some(ThreadSample {
        tid,
        name: parse_comm(&stat)?.to_owned(),
        major_faults: parse_major_faults(&stat)?,
        wait_ns: read(&format!("/proc/{pid}/task/{tid}/schedstat"))
            .and_then(|t| parse_schedstat_wait(&t))
            .unwrap_or(0),
    })
}

/// A process now, or `None` once it is gone (or off Linux).
pub fn sample_process(pid: u32) -> Option<ProcessSample> {
    let stat = read(&format!("/proc/{pid}/stat"))?;
    let threads = std::fs::read_dir(format!("/proc/{pid}/task"))
        .map(|dir| {
            dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                .filter_map(|tid| sample_thread(pid, tid))
                .collect()
        })
        .unwrap_or_default();
    Some(ProcessSample {
        pid,
        name: parse_comm(&stat)?.to_owned(),
        major_faults: parse_major_faults(&stat)?,
        threads,
    })
}

/// `pids` and all their descendants (each thread's `children`), each once, parents first.
pub fn with_descendants(pids: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut next: Vec<u32> = pids.to_vec();
    while let Some(pid) = next.pop() {
        if out.contains(&pid) {
            continue;
        }
        out.push(pid);
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            continue;
        };
        for task in tasks.flatten() {
            if let Some(children) = read(&format!("{}/children", task.path().display())) {
                next.extend(
                    children
                        .split_whitespace()
                        .filter_map(|c| c.parse::<u32>().ok()),
                );
            }
        }
    }
    out
}

/// The media path's processes among this test's descendants: the receivers' `call-peer`s, the host (`dilla-testhost`,
/// whose in-process SFU forwards the Bot's stream) and the Bot (`dillabot`, the host's descendant).
pub fn media_path_pids() -> Vec<u32> {
    const NAMES: [&str; 3] = ["call-peer", "dilla-testhost", "dillabot"];
    with_descendants(&[std::process::id()])
        .into_iter()
        .filter(|pid| {
            read(&format!("/proc/{pid}/stat"))
                .is_some_and(|s| parse_comm(&s).is_some_and(|c| NAMES.contains(&c)))
        })
        .collect()
}

/// The processes' part of the evidence: each process's major-fault delta, its threads with the most faults, and the
/// thread that waited longest on the run queue, over the window.
pub fn format_processes(before: &[ProcessSample], after: &[Option<ProcessSample>]) -> String {
    let parts: Vec<String> = before
        .iter()
        .zip(after)
        .map(|(b, a)| {
            let Some(a) = a else {
                return format!("{}[{}] exited", b.name, b.pid);
            };
            let mut deltas: Vec<(&str, u64, u64)> = a
                .threads
                .iter()
                .map(|t| {
                    let was = b.threads.iter().find(|w| w.tid == t.tid);
                    let (faults, wait) = was.map_or((t.major_faults, t.wait_ns), |w| {
                        (
                            t.major_faults.saturating_sub(w.major_faults),
                            t.wait_ns.saturating_sub(w.wait_ns),
                        )
                    });
                    (t.name.as_str(), faults, wait)
                })
                .collect();
            deltas.sort_by_key(|d| std::cmp::Reverse(d.1));
            let faulting: Vec<String> = deltas
                .iter()
                .filter(|d| d.1 > 0)
                .take(3)
                .map(|(n, f, _)| format!("{n} +{f}"))
                .collect();
            let waited = deltas
                .iter()
                .max_by_key(|d| d.2)
                .map_or_else(String::new, |(n, _, w)| {
                    format!(", most run-queue wait {n} {} ms", w / 1_000_000)
                });
            format!(
                "{}[{}] major faults +{} (threads: {}{waited})",
                a.name,
                a.pid,
                a.major_faults.saturating_sub(b.major_faults),
                if faulting.is_empty() {
                    "none faulted".to_owned()
                } else {
                    faulting.join(", ")
                },
            )
        })
        .collect();
    if parts.is_empty() {
        "no processes watched".to_owned()
    } else {
        format!("processes: {}", parts.join("; "))
    }
}

/// The panic message of a gap over the limit: the gap, every run's gap, and the evidence of the failing run.
pub fn gap_failure_message(run: usize, gap: f64, gaps: &[f64], evidence: &str) -> String {
    format!("gap between queued tracks {gap:.0} ms in run {run}: {gaps:?}; {evidence}")
}

/// An open measurement window.
pub struct Window {
    before: Snapshot,
    processes: Vec<ProcessSample>,
    stop: Arc<AtomicBool>,
    worst_us: Arc<AtomicU64>,
    sampler: Option<JoinHandle<()>>,
}

impl Window {
    /// Opens a window over this process and `pids` with their descendants (the media path's: the receiver's
    /// `call-peer`, the host with its SFU and its Bot child).
    pub fn begin(pids: &[u32]) -> Window {
        let processes = with_descendants(pids)
            .into_iter()
            .filter_map(sample_process)
            .collect();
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
            processes,
            stop,
            worst_us,
            sampler: Some(sampler),
        }
    }

    /// The major faults `pid` (a watched process) took since the window opened, while it still runs.
    pub fn major_faults_since(&self, pid: u32) -> Option<u64> {
        let before = self.processes.iter().find(|p| p.pid == pid)?;
        Some(
            sample_process(pid)?
                .major_faults
                .saturating_sub(before.major_faults),
        )
    }

    /// Closes the window and returns its evidence line.
    pub fn finish(mut self) -> String {
        let after = snapshot();
        let processes: Vec<Option<ProcessSample>> = self
            .processes
            .iter()
            .map(|p| sample_process(p.pid))
            .collect();
        self.stop.store(true, Ordering::Relaxed);
        let stall = self.sampler.take().and_then(|h| {
            h.join().ok()?;
            Some(Duration::from_micros(self.worst_us.load(Ordering::Relaxed)))
        });
        format!(
            "{}; {}",
            format_evidence(&self.before, &after, stall),
            format_processes(&self.processes, &processes)
        )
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
        let window = Window::begin(&[]);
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
        let line = Window::begin(&[]).finish();
        assert!(line.starts_with("window evidence: "), "{line}");
        assert!(line.ends_with("no processes watched"), "{line}");
    }

    #[test]
    fn comm_and_schedstat_are_read() {
        assert_eq!(parse_comm("12 (tokio-rt (a)) S 1"), Some("tokio-rt (a)"));
        assert_eq!(parse_comm("garbage"), None);
        assert_eq!(parse_schedstat_wait("1000 2500000 7\n"), Some(2_500_000));
        assert_eq!(parse_schedstat_wait(""), None);
    }

    fn thread(tid: u32, name: &str, faults: u64, wait_ms: u64) -> ThreadSample {
        ThreadSample {
            tid,
            name: name.into(),
            major_faults: faults,
            wait_ns: wait_ms * 1_000_000,
        }
    }

    #[test]
    fn the_processes_evidence_names_the_faulting_threads() {
        let before = vec![
            ProcessSample {
                pid: 7,
                name: "call-peer".into(),
                major_faults: 10,
                threads: vec![thread(7, "call-peer", 10, 1), thread(8, "neteq", 0, 0)],
            },
            ProcessSample {
                pid: 9,
                name: "dillabot".into(),
                major_faults: 0,
                threads: vec![],
            },
        ];
        let after = vec![
            Some(ProcessSample {
                pid: 7,
                name: "call-peer".into(),
                major_faults: 14,
                threads: vec![thread(7, "call-peer", 11, 1), thread(8, "neteq", 3, 130)],
            }),
            None,
        ];
        assert_eq!(
            format_processes(&before, &after),
            "processes: call-peer[7] major faults +4 (threads: neteq +3, call-peer +1, most run-queue wait neteq 130 ms); dillabot[9] exited"
        );
    }

    /// The child of [`a_child_process_major_faults_are_counted`]: on "go", it maps the file it is given with its pages
    /// out of the page cache and reads one byte of each page, so the kernel reads them in on major faults; it prints its
    /// done marker and stays until its stdin closes. Without its file it does nothing (the ignored suite runs it too).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "the faulting child of a_child_process_major_faults_are_counted; nothing on its own"]
    #[allow(unsafe_code)]
    fn fault_child() {
        use std::io::{BufRead, Write};
        use std::os::fd::AsRawFd;
        let Some(path) = std::env::var_os(FAULT_FILE) else {
            return;
        };
        let mut stdin = std::io::stdin().lock();
        let mut line = String::new();
        stdin.read_line(&mut line).unwrap();
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len() as usize;
        let page = 4096;
        let mut sum = 0u8;
        let resident;
        // SAFETY: a private read-only mapping of a file this test owns, unmapped below; every read is inside it.
        unsafe {
            let fd = file.as_raw_fd();
            assert_eq!(libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED), 0);
            let map = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                fd,
                0,
            );
            assert_ne!(map, libc::MAP_FAILED);
            assert_eq!(libc::madvise(map, len, libc::MADV_RANDOM), 0);
            // Whether the eviction took: a file system that keeps its pages in memory (tmpfs, some overlays) ignores
            // DONTNEED, and then no read here can fault.
            let mut residency = vec![0u8; len.div_ceil(page)];
            assert_eq!(libc::mincore(map, len, residency.as_mut_ptr()), 0);
            resident = residency.iter().filter(|r| *r & 1 == 1).count();
            for off in (0..len).step_by(page) {
                sum = sum.wrapping_add(std::ptr::read_volatile(map.cast::<u8>().add(off)));
            }
            libc::munmap(map, len);
        }
        let mut out = std::io::stdout().lock();
        writeln!(out, "\nstall-fault-child-done {sum} resident {resident}").unwrap();
        out.flush().unwrap();
        line.clear();
        let _ = stdin.read_line(&mut line);
    }

    #[cfg(target_os = "linux")]
    const FAULT_FILE: &str = "DILLA_STALL_FAULT_FILE";

    /// #214 findings, instrument item 1: a window counts the major faults of a process it watches, not only its own (the
    /// receiver, the SFU and the Bot are other processes). The child reads every page of an 8 MiB file evicted from the
    /// page cache: one major fault per folio the kernel reads in (64 here for 2048 pages), where a window over its own
    /// process only counted +0.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_process_major_faults_are_counted() {
        use std::io::{BufRead, BufReader, Write};
        let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("stall-faults-{}", std::process::id()));
        let pages = 2048usize;
        {
            let mut f = std::fs::File::create(&path).unwrap();
            let chunk: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8 + 1).collect();
            for _ in 0..pages {
                f.write_all(&chunk).unwrap();
            }
            f.sync_all().unwrap();
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "support::stall::tests::fault_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(FAULT_FILE, &path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let window = Window::begin(&[child.id()]);
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "go").unwrap();
        stdin.flush().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let done = stdout
            .lines()
            .map_while(Result::ok)
            .find(|l| l.starts_with("stall-fault-child-done"));
        let Some(done) = done else {
            panic!("the faulting child never finished");
        };
        // Never a silent pass on a file system that cannot evict: say so.
        let resident: usize = done
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse().ok())
            .expect("the child's residency count");
        let faults = window.major_faults_since(child.id());
        let line = window.finish();
        drop(stdin);
        let _ = child.wait();
        let _ = std::fs::remove_file(&path);
        assert!(
            resident < pages / 2,
            "{resident} of {pages} pages stayed in the page cache after POSIX_FADV_DONTNEED: {} is on a file system \
             that does not evict (tmpfs or an overlay?); point CARGO_TARGET_DIR at a disk",
            path.display()
        );
        let faults = faults.expect("the child is watched while it runs");
        assert!(
            faults > 0,
            "the child read {pages} evicted pages, but its window counted +{faults} major faults: {line}"
        );
        assert!(
            line.contains(&format!("[{}] major faults +", child.id())),
            "{line}"
        );
    }
}
