//! m0-seed offline [--small] --out <dir>: a new folder with `store.db` and `store.json` (key, salt, big group, counts)
//! m0-seed measure --store <dir> --json <file>: the store's timings
//! Exit: 0 done, 1 a code on stderr, 2 usage. `open-once` is what `measure` starts for each open.

use m0_core_ffi::LockMode;
use m0_seed::{
    Plan, folds_of, measure, rows_with_status_other_than_shown, seed, shape_of, wrong_count,
    wrong_counts,
};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

/// The size above which the store is no longer worth copying to a phone.
const MOST_BYTES: u64 = 1_500_000_000;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["offline", "--out", dir] => offline(Path::new(dir), &Plan::FULL),
        ["offline", "--small", "--out", dir] => offline(Path::new(dir), &Plan::SMALL),
        ["measure", "--store", dir, "--json", file] => {
            measure::measure(Path::new(dir), Path::new(file))
        }
        ["open-once", "--store", dir] => measure::open_once(Path::new(dir)),
        _ => {
            eprintln!(
                "usage: m0-seed offline [--small] --out <dir> | measure --store <dir> --json <file>"
            );
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => {
            eprintln!("{code}");
            ExitCode::FAILURE
        }
    }
}

fn offline(dir: &Path, plan: &Plan) -> Result<(), &'static str> {
    let start = Instant::now();
    let store = seed(dir, plan);
    let seconds = start.elapsed().as_secs();

    let (core, conn) = (store.open(LockMode::Held), store.connect());
    let shape = shape_of(&core, &conn);
    let wanted = plan.shape();
    let (reactions, edits) = folds_of(&conn);
    let unread = rows_with_status_other_than_shown(&core) as u64;
    drop(conn);
    core.shut().map_err(|_| "E_SHUT")?;

    let mut wrong = wrong_counts(&shape, &wanted);
    wrong.extend(wrong_count("reactions", reactions, wanted.messages / 20));
    wrong.extend(wrong_count("edits", edits, wanted.messages / 50));
    wrong.extend(wrong_count("rows not shown", unread, 0));
    if !wrong.is_empty() {
        eprintln!("{}", wrong.join("\n"));
        return Err("E_SHAPE");
    }
    let bytes = std::fs::metadata(store.path())
        .map_err(|_| "E_NO_STORE")?
        .len();
    println!("{shape:?}, reactions {reactions}, edits {edits}");
    println!("{seconds} s to seed, {bytes} bytes");
    if bytes > MOST_BYTES {
        return Err("E_STORE_TOO_LARGE");
    }
    // Last: a folder with this file holds a store that passed every check.
    store.write_info(&shape);
    Ok(())
}
