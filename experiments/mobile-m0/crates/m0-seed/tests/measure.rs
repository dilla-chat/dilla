//! The method's two promises: each open is a process of its own, and a debug build measures nothing.

use m0_core_ffi::LockMode;
use m0_seed::measure::{OPENS, opens, refuse_debug};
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
