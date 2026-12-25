//! The method's promises: each open is a process of its own, a debug build measures nothing, and `record.mjs` takes the
//! numbers as they are written.

use m0_core_ffi::LockMode;
use m0_seed::measure::{OPENS, opens, refuse_debug, report, write_report};
use m0_seed::{Plan, seed, shape_of};
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_m0-seed");

#[test]
fn open_is_measured_in_a_fresh_process() {
    let dir = std::env::temp_dir().join(format!("m0-measure-{}", std::process::id()));
    let store = seed(&dir, &Plan::SMALL);
    let (core, conn) = (store.open(LockMode::None), store.connect());
    let shape = shape_of(&core, &conn);
    drop(conn);
    core.shut().unwrap();
    store.write_info(&shape);
    let opened = opens(Path::new(PROGRAM), &dir, OPENS);
    std::fs::remove_dir_all(&dir).unwrap();

    let opened = opened.unwrap();
    let mut processes: HashSet<u64> = opened.iter().map(|o| o.pid).collect();
    assert_eq!((opened.len(), processes.len()), (20, 20));
    assert!(processes.insert(u64::from(std::process::id())));
    assert!(opened.iter().all(|o| o.ms > 0.0));
}

#[test]
fn a_debug_build_refuses_to_measure() {
    assert_eq!(refuse_debug(true), Err("E_DEBUG_BUILD"));
    assert_eq!(refuse_debug(false), Ok(()));
    // The program itself: it refuses before it looks for a store, and a release build looks.
    let out = Command::new(PROGRAM)
        .args([
            "measure",
            "--store",
            "/nonexistent",
            "--json",
            "/nonexistent",
        ])
        .output()
        .unwrap();
    let expected = if cfg!(debug_assertions) {
        "E_DEBUG_BUILD"
    } else {
        "E_NO_STORE"
    };
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8(out.stderr).unwrap().trim(), expected);
}

/// Runs the plan's own `scripts/record.mjs` on a file; answers what it printed, and what it refused or remarked.
fn record(file: &Path) -> (String, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/record.mjs");
    let out = Command::new("node").arg(script).arg(file).output().unwrap();
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "record.mjs refuses a debug build's numbers"
)]
#[cfg_attr(not(target_os = "linux"), ignore = "the report reads /proc")]
fn record_mjs_takes_each_measurement_as_it_is_written() {
    let dir = std::env::temp_dir().join(format!("m0-record-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut open_ms = vec![10.0; 20];
    open_ms[7] = 18.25;
    let mut page_ms = vec![20.0; 249];
    page_ms[0] = 31.5;

    // Linux's own numbers are understood, and do not count for a phone's criterion.
    let mut written = report(&open_ms, &page_ms);
    write_report(&dir.join("linux.json"), &written).unwrap();
    let linux = record(&dir.join("linux.a1.json"));
    // The same from a phone gives rows with the slowest of each.
    for measurement in written["measurements"].as_array_mut().unwrap() {
        measurement["device"] = "iphone".into();
    }
    write_report(&dir.join("phone.json"), &written).unwrap();
    let phone = ["phone.a1.json", "phone.a2.json"].map(|f| record(&dir.join(f)));
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(
        linux
            .0
            .starts_with("| a1 | – | – | – ms | 0 | NOT MEASURED |\n")
    );
    assert!(linux.1.contains("has linux and n = 20"));
    let [open, page] = phone;
    assert!(
        open.0
            .starts_with("| a1 | iphone | release | 18.25 ms | 20 | GO |\n")
    );
    assert!(
        page.0
            .starts_with("| a2 | iphone | release | 31.5 ms | 249 | GO |\n")
    );
    assert_eq!((open.1, page.1), (String::new(), String::new()));
}
