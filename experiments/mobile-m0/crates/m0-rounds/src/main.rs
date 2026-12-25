//! `m0-rounds app|extension <dir> held|none <seed>` plays one of the two programs on the store in `<dir>`;
//! `m0-rounds run <rounds> held|none tenth|never` is the harness by hand and prints its counts.

use m0_core_ffi::LockMode;
use m0_rounds::{KillPlan, play, rounds};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [who @ ("app" | "extension"), dir, lock, seed] => {
            if let (Some(lock), Ok(seed)) = (lock_mode(lock), seed.parse()) {
                play(who == "app", Path::new(dir), lock, seed);
                return ExitCode::SUCCESS;
            }
        }
        ["run", n, lock, kill @ ("tenth" | "never")] => {
            if let (Ok(n), Some(lock)) = (n.parse(), lock_mode(lock)) {
                let kill = match kill {
                    "tenth" => KillPlan::EveryTenth,
                    _ => KillPlan::Never,
                };
                rounds(n, lock, kill);
                return ExitCode::SUCCESS;
            }
        }
        _ => {}
    }
    eprintln!(
        "m0-rounds app|extension <dir> held|none <seed>\nm0-rounds run <rounds> held|none tenth|never"
    );
    ExitCode::from(2)
}

fn lock_mode(name: &str) -> Option<LockMode> {
    match name {
        "held" => Some(LockMode::Held),
        "none" => Some(LockMode::None),
        _ => None,
    }
}
