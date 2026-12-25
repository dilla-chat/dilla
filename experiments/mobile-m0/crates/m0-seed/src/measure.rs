//! How the store's timings are taken. Every device follows this method.
//!
//! `open_ms`: 20 fresh processes; the clock starts before `M0Core::open` and stops when `groups()` has answered.
//! `page_ms`: every page of the big channel from the newest to the oldest, then the newest page of each other group;
//! `timeline` decodes into records inside the clock. The verdict uses the slowest.

use crate::{Plan, Store, sync};
use m0_core_ffi::LockMode;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

pub const OPENS: usize = 20;
const PAGE: u32 = 50;

/// `E_DEBUG_BUILD` for a debug build: its timings say nothing.
pub fn refuse_debug(debug: bool) -> Result<(), &'static str> {
    if debug { Err("E_DEBUG_BUILD") } else { Ok(()) }
}

pub struct Opened {
    pub pid: u64,
    pub ms: f64,
}

/// Opens the store in `n` processes, one after another, each time from the disk. `exe` is the `m0-seed` program.
pub fn opens(exe: &Path, dir: &Path, n: usize) -> Result<Vec<Opened>, &'static str> {
    let (store, _) = Store::read(dir)?;
    (0..n)
        .map(|_| {
            drop_from_page_cache(&store.path());
            let out = Command::new(exe)
                .args(["open-once", "--store"])
                .arg(dir)
                .output()
                .map_err(|_| "E_OPEN_PROCESS")?;
            let line: Value = serde_json::from_slice(&out.stdout).map_err(|_| "E_OPEN_PROCESS")?;
            match (out.status.success(), &line["pid"], line["ms"].as_f64()) {
                (true, Value::Number(pid), Some(ms)) => Ok(Opened {
                    pid: pid.as_u64().ok_or("E_OPEN_PROCESS")?,
                    ms,
                }),
                _ => Err("E_OPEN_PROCESS"),
            }
        })
        .collect()
}

/// What one of the fresh processes does; `opens` reads the line it prints.
pub fn open_once(dir: &Path) -> Result<(), &'static str> {
    let (store, counts) = Store::read(dir)?;
    let start = Instant::now();
    let core = store.open(LockMode::Held);
    let groups = core.groups().map_err(|_| "E_GROUPS")?;
    let ms = ms_since(start);
    if counts["groups"] != groups.len() {
        return Err("E_GROUP_COUNT");
    }
    core.shut().map_err(|_| "E_SHUT")?;
    println!("{}", json!({ "pid": std::process::id(), "ms": ms }));
    Ok(())
}

/// Reads the pages the method names and answers how long each took.
fn pages(store: &Store, big_messages: u64) -> Result<Vec<f64>, &'static str> {
    drop_from_page_cache(&store.path());
    let core = store.open(LockMode::Held);
    let groups = core.groups().map_err(|_| "E_GROUPS")?;
    let mut times = Vec::new();
    let mut page = |group: &[u8], before: u64| {
        let start = Instant::now();
        let rows = core
            .timeline(group.to_vec(), before, PAGE)
            .map_err(|_| "E_TIMELINE")?;
        times.push(ms_since(start));
        if rows.len() != PAGE as usize {
            return Err("E_PAGE_NOT_FULL");
        }
        Ok(rows)
    };
    let mut seen = HashSet::new();
    let mut before = 0;
    for _ in 0..big_messages / u64::from(PAGE) {
        let rows = page(&store.big_group, before)?;
        before = rows[0].seq;
        seen.extend(rows.iter().map(|r| r.seq));
    }
    if seen.len() as u64 != big_messages {
        return Err("E_MESSAGE_MISSING_OR_TWICE");
    }
    for group in groups.iter().filter(|g| g.group_id != store.big_group) {
        page(&group.group_id, 0)?;
    }
    core.shut().map_err(|_| "E_SHUT")?;
    Ok(times)
}

/// Measures the full store, writes the numbers to `json` and prints the summary.
pub fn measure(dir: &Path, json: &Path) -> Result<(), &'static str> {
    refuse_debug(cfg!(debug_assertions))?;
    let (store, counts) = Store::read(dir)?;
    // The method needs a file that is not in memory, and /proc.
    if !cfg!(target_os = "linux") {
        return Err("E_NOT_LINUX");
    }
    let full = Plan::FULL.shape();
    if counts["messages"] != full.messages || counts["big_messages"] != full.big_messages {
        return Err("E_NOT_THE_FULL_STORE");
    }
    let load = first_line("/proc/loadavg");
    let exe = std::env::current_exe().map_err(|_| "E_OPEN_PROCESS")?;
    let open_ms: Vec<f64> = opens(&exe, dir, OPENS)?.iter().map(|o| o.ms).collect();
    let page_ms = pages(&store, full.big_messages)?;

    let measured = report(&open_ms, &page_ms);
    write_report(json, &measured).map_err(|_| "E_JSON_FILE")?;
    println!("load average before: {load}");
    println!("load average after: {}", first_line("/proc/loadavg"));
    for (name, times) in [("open_ms", &open_ms), ("page_ms", &page_ms)] {
        let (max, median, p95) = summary(times);
        println!(
            "{name}: n {}, maximum {max:.2}, median {median:.2}, 95th percentile {p95:.2}",
            times.len()
        );
    }
    println!("rss_mb: {}", measured["rss_mb"]);
    Ok(())
}

/// The numbers and what they were measured on. `measurements` has one entry for each criterion, with every field
/// `scripts/record.mjs` reads: the slowest is the number the verdict uses.
pub fn report(open_ms: &[f64], page_ms: &[f64]) -> Value {
    let mut report = json!({
        "device": "linux",
        "model": proc_value("/proc/cpuinfo", "model name"),
        "system": format!("Linux {}", first_line("/proc/sys/kernel/osrelease")),
        "simulator": false,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "app_build": commit(),
    });
    let measurements = [("a1", open_ms), ("a2", page_ms)].map(|(id, times)| {
        let mut one = report.clone();
        one["id"] = json!(id);
        one["measured"] = json!(summary(times).0);
        one["unit"] = json!("ms");
        one["n"] = json!(times.len());
        one
    });
    report["open_ms"] = json!(open_ms);
    report["page_ms"] = json!(page_ms);
    report["pages"] = json!(page_ms.len());
    report["rss_mb"] = json!(peak_rss_mb());
    report["measurements"] = json!(measurements);
    report
}

/// Writes the report to `path`, and each of its measurements beside it (`x.json`: `x.a1.json`, `x.a2.json`), because
/// `record.mjs` reads one from a file.
pub fn write_report(path: &Path, report: &Value) -> std::io::Result<()> {
    std::fs::write(path, format!("{report:#}\n"))?;
    for one in report["measurements"].as_array().into_iter().flatten() {
        let id = one["id"].as_str().unwrap_or_default();
        std::fs::write(
            path.with_extension(format!("{id}.json")),
            format!("{one:#}\n"),
        )?;
    }
    Ok(())
}

/// The maximum, the median and the 95th percentile (nearest rank).
fn summary(times: &[f64]) -> (f64, f64, f64) {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = |percent: usize| sorted[(sorted.len() * percent).div_ceil(100) - 1];
    (rank(100), rank(50), rank(95))
}

fn ms_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.0
}

/// Makes the next open read the file from the disk. Like `sync`, only while this process has no connection to it.
#[cfg(target_os = "linux")]
fn drop_from_page_cache(path: &Path) {
    use std::os::fd::AsRawFd as _;
    // The kernel drops only pages that are written.
    sync(path);
    let file = std::fs::File::open(path).expect("the store's file");
    // SAFETY: the descriptor is open for the length of the call, which reads and writes no memory of ours.
    let refused = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    assert_eq!(refused, 0, "posix_fadvise");
}

/// macOS has no such call. The seeder builds there for its stores, and `measure` refuses.
#[cfg(not(target_os = "linux"))]
fn drop_from_page_cache(path: &Path) {
    sync(path);
}

fn first_line(path: &str) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().next().unwrap_or("unknown").to_owned()
}

/// The value of `name: value` or `name : value` in one of the kernel's files.
fn proc_value(path: &str, name: &str) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(key, _)| key.trim() == name)
        .map_or_else(
            || "unknown".to_owned(),
            |(_, value)| value.trim().to_owned(),
        )
}

/// The most memory this process, which read the pages, has held.
fn peak_rss_mb() -> f64 {
    let value = proc_value("/proc/self/status", "VmHWM");
    let kib = value.trim_end_matches("kB").trim().parse::<f64>();
    (kib.expect("VmHWM in kB") * 1.024).round() / 1_000.0
}

fn commit() -> String {
    Command::new("git")
        .args([
            "-C",
            env!("CARGO_MANIFEST_DIR"),
            "rev-parse",
            "--short",
            "HEAD",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map_or_else(|| "unknown".to_owned(), |id| id.trim().to_owned())
}
