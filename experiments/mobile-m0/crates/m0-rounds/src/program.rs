//! What the app and the extension do, each in a process of its own. Every step is a line on stdout before it is taken, so
//! the harness knows where a SIGKILL landed. Lines carry steps, codes and counts.

use crate::server::fetch;
use crate::{KEY, Random, SALT, SOCKET, STORE, support::GROUP};
use m0_core_ffi::{HeaderMode, LockMode, M0Core, M0Error};
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub(crate) const REFUSED: &str = "E_STORE_LOCKED";
/// How long the app asks again for a store that another program holds.
const APP_WAITS: Duration = Duration::from_secs(10);
/// The app looks for news after a random pause below this, or in 30 of 100 cases below `APP_STILL_MS`: a phone's app is
/// often open and still, with the group in memory, while the extension is woken.
const APP_PAUSE_MS: u64 = 60;
const APP_STILL_MS: u64 = 500;

/// Plays the app (`true`), which stays until its stdin closes, or the extension, which takes in what is there and goes.
pub fn play(app: bool, dir: &Path, lock: LockMode, seed: u64) {
    let run = if app { run_app } else { run_extension };
    if let Err(code) = run(dir, lock, seed) {
        say(&format!("code {code}"));
    }
    say("end");
}

/// The rule under test: refused means that the app is open and will take the message in itself, so the extension leaves.
fn run_extension(dir: &Path, lock: LockMode, _seed: u64) -> Result<(), String> {
    say("opening");
    let core = match open(dir, lock) {
        Err(code) if code == REFUSED => {
            say("refused");
            return Ok(());
        }
        other => other?,
    };
    say("open");
    let done = sync(&core, dir, &say);
    close(&core).and(done)
}

fn run_app(dir: &Path, lock: LockMode, seed: u64) -> Result<(), String> {
    let mut random = Random(seed);
    let (alive, closing) = channel::<()>();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        drop(alive);
    });
    say("opening");
    let since = Instant::now();
    let mut refused = false;
    let core = loop {
        match open(dir, lock) {
            Err(code) if code == REFUSED && since.elapsed() < APP_WAITS => {
                if !refused {
                    say("refused");
                    refused = true;
                }
                if asked_to_close(&closing, 2) {
                    return Ok(());
                }
            }
            other => break other?,
        }
    };
    say("open");
    let mut done = sync(&core, dir, &say);
    while done.is_ok() {
        say("idle");
        let longest = if random.percent(30) {
            APP_STILL_MS
        } else {
            APP_PAUSE_MS
        };
        if asked_to_close(&closing, random.below(longest)) {
            break;
        }
        done = sync(&core, dir, &say);
    }
    close(&core).and(done)
}

fn asked_to_close(closing: &Receiver<()>, wait_ms: u64) -> bool {
    closing.recv_timeout(Duration::from_millis(wait_ms)) == Err(RecvTimeoutError::Disconnected)
}

pub(crate) fn open(dir: &Path, lock: LockMode) -> Result<Arc<M0Core>, String> {
    let path = dir.join(STORE).to_string_lossy().into_owned();
    M0Core::open(
        path,
        KEY.to_vec(),
        Some(SALT.to_vec()),
        HeaderMode::Readable,
        lock,
    )
    .map_err(code)
}

/// Takes in everything the instance has from this store's next seq on, then reads the newest rows as a screen or a
/// notification would.
pub(crate) fn sync(core: &M0Core, dir: &Path, say: &dyn Fn(&str)) -> Result<(), String> {
    let groups = core.groups().map_err(code)?;
    let group = groups
        .iter()
        .find(|g| g.group_id == GROUP)
        .ok_or("E_NO_GROUP")?;
    say(&format!("fetching from {}", group.next_seq));
    let page = fetch(&dir.join(SOCKET), group.next_seq).map_err(|_| "E_FETCH")?;
    if page.through >= group.next_seq {
        say(&format!("applying through {}", page.through));
        core.group_apply(GROUP.to_vec(), page.handshakes, page.messages, page.through)
            .map_err(code)?;
        say("applied");
        core.timeline(GROUP.to_vec(), 0, 20).map_err(code)?;
    }
    Ok(())
}

fn close(core: &M0Core) -> Result<(), String> {
    say("shutting");
    core.shut().map_err(code)?;
    say("shut");
    Ok(())
}

pub(crate) fn code(e: M0Error) -> String {
    let M0Error::Core { code } = e;
    code
}

/// One write for each line, so a kill leaves whole lines. The harness may be gone: that is no fault.
fn say(line: &str) {
    let _ = std::io::stdout().write_all(format!("{line}\n").as_bytes());
}
