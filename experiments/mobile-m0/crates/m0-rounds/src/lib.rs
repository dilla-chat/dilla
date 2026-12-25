//! Spike d: the app and the notification extension as two processes on one encrypted store, opened, closed and killed at
//! random while messages and key changes arrive. Counts what the store lost, doubled or could not read.
//!
//! The server is dilla-core's test relay, held by the harness. The key is a throwaway constant and the store lives in a
//! folder that is removed. No line carries a body, an id or a key.

mod program;
mod server;
#[path = "../../../../../core/dilla-core/tests/client_support/mod.rs"]
mod support;

pub use program::play;

use dilla_core::client::ClientCore;
use dilla_core::envelope::EnvelopeType;
use m0_core_ffi::{HeaderMode, LockMode, open_connection};
use program::REFUSED;
use server::Server;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use support::{
    Core, GROUP, INSTANCE, INSTANCE_SIGNER_PUB, Instance, NOW, RawPeer, Relay, fold_envelope,
    ingest_list_body,
};

const KEY: [u8; 32] = [0x5a; 32];
const SALT: [u8; 16] = [0xc3; 16];
const STORE: &str = "store.db";
const SOCKET: &str = "server";
/// `STATUS_OK` of dilla-core.
const READABLE: u64 = 0;
const SIGKILL: i32 = 9;
/// A process that does not end within this is counted as `E_HUNG` and killed.
const HUNG: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillPlan {
    Never,
    /// SIGKILL at a random point of every tenth round, to either process. One that had already ended when the signal came
    /// does not count: the next round tries again.
    EveryTenth,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Messages sent that have no row, or a row with another text.
    pub missing: u32,
    /// Rows that show a message again.
    pub doubled: u32,
    /// Rows the store holds and cannot read.
    pub undecryptable: u32,
    /// How often the app got the store open.
    pub app_opens: u32,
    /// How often the extension got the store open.
    pub wakes: u32,
    /// Processes that found the store locked by the other.
    pub lock_refusals: u32,
    /// Codes either process ended with, the final read's included.
    pub other_codes: BTreeMap<String, u32>,
}

/// SplitMix64.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// 0 for a `limit` of 0.
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit.max(1)
    }

    fn percent(&mut self, p: u64) -> bool {
        self.below(100) < p
    }

    fn pause(&mut self, max_us: u64) {
        std::thread::sleep(Duration::from_micros(self.below(max_us)));
    }
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folder of one run, removed with it.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("m0-rounds-{}-{n}", std::process::id()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a folder for the run");
        Self(dir)
    }

    /// The store's files and their sizes: a WAL or a journal left behind says what the next open must repair.
    fn files(&self) -> String {
        ["", "-wal", "-shm", "-journal"]
            .iter()
            .filter_map(|end| {
                let file = std::fs::metadata(self.0.join(format!("{STORE}{end}"))).ok()?;
                Some(format!("db{end}={}", file.len()))
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The other member: sends messages and changes the group's keys, and keeps the list of what was sent.
struct Sender {
    peer: RawPeer,
    relay: Arc<Mutex<Relay>>,
    /// Text by seq.
    sent: BTreeMap<u64, String>,
}

impl Sender {
    /// One to five messages, half the time after a commit: a new epoch, which a process with an older copy of the group in
    /// memory cannot read.
    fn act(&mut self, random: &mut Random) {
        let mut relay = locked(&self.relay);
        if random.percent(50) {
            self.peer.self_update(&mut relay);
        }
        for _ in 0..=random.below(5) {
            let n = self.sent.len() as u64 + 1;
            let mut id = [0x5a; 16];
            id[..8].copy_from_slice(&n.to_be_bytes());
            let text = format!("message {n}");
            let envelope = fold_envelope(id, EnvelopeType::Message, None, &text);
            let seq = self.peer.send_envelope(&mut relay, &envelope);
            self.sent.insert(seq, text);
        }
    }
}

/// A store whose owner is in a group with the sender, closed; and the server both programs ask.
fn set_up(dir: &Path) -> (Sender, Server) {
    let path = dir.join(STORE).to_string_lossy().into_owned();
    let conn = open_connection(&path, &KEY, Some(&SALT), HeaderMode::Readable).expect("a store");
    let mut core = ClientCore::open(Arc::clone(&conn)).expect("a client");
    core.signup_begin(&INSTANCE).expect("signup_begin");
    core.signup_complete(&[1; 16], "alice", NOW, &INSTANCE_SIGNER_PUB)
        .expect("signup_complete");
    let mut own = Core {
        core,
        probe: conn,
        user: [1; 16],
        // Only sending reads it, and this device sends nothing.
        device: [2; 16],
    };
    let mut relay = Relay::new(GROUP);
    own.create_and_register(&mut relay, &Instance::generate());
    let mut peer = RawPeer::new(7, 8);
    peer.join_external(&mut relay);
    own.sync(&relay);
    ingest_list_body(
        &mut own,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    drop(own);
    let relay = Arc::new(Mutex::new(relay));
    let server = Server::start(&dir.join(SOCKET), Arc::clone(&relay)).expect("a server");
    let sender = Sender {
        peer,
        relay,
        sent: BTreeMap::new(),
    };
    (sender, server)
}

/// What both processes said and what was done to them, in the order the harness learnt it.
struct Log {
    start: Instant,
    round: AtomicU32,
    lines: Mutex<Vec<String>>,
}

impl Log {
    fn add(&self, who: &str, pid: u32, what: &str) {
        let ms = self.start.elapsed().as_secs_f64() * 1000.0;
        let round = self.round.load(Ordering::Relaxed);
        locked(&self.lines).push(format!("{ms:.3} ms round {round} {who} {pid}: {what}"));
    }
}

/// What the lines of the ended processes add up to.
#[derive(Default)]
struct Tally {
    opens: BTreeMap<&'static str, u32>,
    refusals: u32,
    codes: BTreeMap<String, u32>,
    first_code_round: Option<u32>,
}

/// One of the two programs, killed if it is dropped while it runs.
struct Program {
    who: &'static str,
    child: Child,
    started: Instant,
    stdin: Option<ChildStdin>,
    reader: Option<JoinHandle<Vec<String>>>,
}

impl Program {
    fn start(who: &'static str, dir: &Path, lock: LockMode, seed: u64, log: &Arc<Log>) -> Self {
        let mut child = Command::new(binary())
            .arg(who)
            .arg(dir)
            .arg(if lock == LockMode::Held {
                "held"
            } else {
                "none"
            })
            .arg(seed.to_string())
            // Closing it closes the app, also when the harness itself dies.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program m0-rounds");
        let (stdin, stdout, pid) = (child.stdin.take(), child.stdout.take(), child.id());
        let log = Arc::clone(log);
        let reader = stdout.map(|out| {
            std::thread::spawn(move || {
                let lines = BufReader::new(out).lines().map_while(Result::ok);
                lines.inspect(|line| log.add(who, pid, line)).collect()
            })
        });
        Self {
            who,
            child,
            started: Instant::now(),
            stdin,
            reader,
        }
    }

    /// Waits for the end and returns every line and whether SIGKILL was that end.
    fn end(mut self, tally: &mut Tally, log: &Log) -> (Vec<String>, bool) {
        let since = Instant::now();
        let status = loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                break status;
            }
            if since.elapsed() > HUNG {
                tally.add_code("E_HUNG", log);
                let _ = self.child.kill();
                break self.child.wait().expect("the end of a killed process");
            }
            std::thread::sleep(Duration::from_micros(200));
        };
        let reader = self.reader.take().expect("read once");
        let lines = reader.join().expect("the program's lines");
        let killed = status.signal() == Some(SIGKILL);
        for line in &lines {
            match line.split_once(' ') {
                None if line == "open" => *tally.opens.entry(self.who).or_default() += 1,
                None if line == "refused" => tally.refusals += 1,
                Some(("code", code)) => tally.add_code(code, log),
                _ => {}
            }
        }
        if !killed && lines.last().is_none_or(|l| l != "end") {
            tally.add_code("E_DIED", log);
        }
        (lines, killed)
    }

    fn ended(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Does nothing to a process that was waited for.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Tally {
    fn add_code(&mut self, code: &str, log: &Log) {
        *self.codes.entry(code.to_owned()).or_default() += 1;
        self.first_code_round
            .get_or_insert(log.round.load(Ordering::Relaxed));
    }
}

/// This crate's binary: cargo names it to a test when it runs; by hand it is the running program.
fn binary() -> PathBuf {
    std::env::var_os("CARGO_BIN_EXE_m0-rounds").map_or_else(
        || std::env::current_exe().expect("this program's path"),
        PathBuf::from,
    )
}

/// Plays `n` rounds and reads the store at the end. In each, messages arrive, the extension is woken, and the app may
/// open or close, in random order. Prints the counts; with the lock held and anything wrong it keeps the log of codes.
pub fn rounds(n: u32, lock: LockMode, kill: KillPlan) -> Report {
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    let mut random = Random(seed);
    let folder = Folder::new();
    let dir = folder.0.as_path();
    let (mut sender, server) = set_up(dir);
    let log = Arc::new(Log {
        start: Instant::now(),
        round: AtomicU32::new(0),
        lines: Mutex::default(),
    });
    let mut tally = Tally::default();
    let mut app: Option<Program> = None;
    let mut kill_due = false;
    let mut kills: BTreeMap<String, u32> = BTreeMap::new();
    let mut kills_missed = 0;
    // How long an extension lives, for the point of the next kill.
    let mut lifetime = Duration::from_millis(50);

    for round in 1..=n {
        log.round.store(round, Ordering::Relaxed);
        if let Some(gone) = app.take_if(Program::ended) {
            gone.end(&mut tally, &log);
        }
        kill_due |= kill == KillPlan::EveryTenth && round % 10 == 0;
        let kill_app = kill_due && random.percent(50);
        // The app lives for a few rounds, so that it has an older copy of the group in memory when an extension without the
        // lock takes in a commit; with one or two rounds, 2 of 19 control runs lost nothing.
        let start_app = app.is_none() && (kill_app || random.percent(90));
        let close_app = app.is_some() && !kill_app && random.percent(60);

        if random.percent(50) {
            sender.act(&mut random);
        }
        let app_first = random.percent(50);
        let mut extension = None;
        for step in 0..2 {
            if (step == 0) == app_first {
                if start_app {
                    app = Some(Program::start("app", dir, lock, random.next(), &log));
                } else if close_app && let Some(app) = &mut app {
                    app.stdin = None;
                }
            } else {
                let program = Program::start("extension", dir, lock, random.next(), &log);
                extension = Some(program);
            }
            random.pause(8_000);
        }
        let mut extension = extension.expect("started above");
        sender.act(&mut random);

        if kill_due {
            let victim = match &mut app {
                Some(app) if kill_app => app,
                _ => &mut extension,
            };
            random.pause(lifetime.as_micros() as u64);
            let _ = victim.child.kill();
            if kill_app {
                let app = app.take().expect("started above if it was not there");
                kill_due = !note_kill(app, &folder, &mut tally, &log, &mut kills);
            }
        }
        let started = extension.started;
        if kill_due && !kill_app {
            kill_due = !note_kill(extension, &folder, &mut tally, &log, &mut kills);
        } else {
            let (lines, _) = extension.end(&mut tally, &log);
            if lines.iter().any(|l| l == "open") {
                lifetime = (lifetime * 7 + started.elapsed()) / 8;
            }
        }
        kills_missed += u32::from(kill_due);
        if close_app && let Some(app) = app.take() {
            app.end(&mut tally, &log);
        }
    }
    if let Some(mut app) = app.take() {
        app.stdin = None;
        app.end(&mut tally, &log);
    }

    // Both processes are gone. One more open takes in what neither did, as the app does when it is next opened.
    let shown = last_read(dir, lock, &mut tally, &log);
    drop(server);
    let (missing, doubled, undecryptable) = count(&sender.sent, &shown);
    let report = Report {
        missing,
        doubled,
        undecryptable,
        app_opens: tally.opens.get("app").copied().unwrap_or(0),
        wakes: tally.opens.get("extension").copied().unwrap_or(0),
        lock_refusals: tally.refusals,
        other_codes: tally.codes,
    };
    println!(
        "{n} rounds, lock {lock:?}, kills {kill:?}, seed {seed}, {} messages, {:.0} s: {report:?}",
        sender.sent.len(),
        log.start.elapsed().as_secs_f64()
    );
    println!(
        "  processes killed: {}, tries that came after the end: {kills_missed}, last step before the kill: {kills:?}",
        kills.values().sum::<u32>()
    );
    if let Some(round) = tally.first_code_round {
        println!("  first code in round {round}");
    }
    let clean = missing + doubled + undecryptable == 0 && report.other_codes.is_empty();
    if std::env::var_os("M0_ROUNDS_LOG").is_some() || (lock == LockMode::Held && !clean) {
        let path = dir.with_extension("log");
        match keep(&path, &locked(&log.lines)) {
            Ok(()) => println!("  log of codes: {}", path.display()),
            Err(e) => println!("  the log of codes could not be kept: {}", e.kind()),
        }
    }
    report
}

/// Ends a process that SIGKILL was sent to. False when it had ended before.
fn note_kill(
    victim: Program,
    folder: &Folder,
    tally: &mut Tally,
    log: &Log,
    kills: &mut BTreeMap<String, u32>,
) -> bool {
    let (who, pid) = (victim.who, victim.child.id());
    let (lines, killed) = victim.end(tally, log);
    if killed {
        let step = lines.last().map_or("starting", |line| {
            line.split_once(' ').map_or(line.as_str(), |(step, _)| step)
        });
        log.add(
            who,
            pid,
            &format!("KILLED while {step}; {}", folder.files()),
        );
        *kills.entry(format!("{who} {step}")).or_default() += 1;
    }
    killed
}

/// A row of the finished store: its seq, and its text if the store could read it.
type Shown = (u64, Option<String>);

fn last_read(dir: &Path, lock: LockMode, tally: &mut Tally, log: &Log) -> Vec<Shown> {
    let mut rows = Vec::new();
    let mut read = || -> Result<(), String> {
        let core = program::open(dir, lock)?;
        let synced = program::sync(&core, dir, &|_| ());
        let mut before = 0;
        loop {
            let page = core
                .timeline(GROUP.to_vec(), before, 200)
                .map_err(program::code)?;
            let Some(first) = page.first() else { break };
            before = first.seq;
            rows.extend(
                page.into_iter()
                    .map(|r| (r.seq, (r.status == READABLE).then_some(r.body))),
            );
        }
        core.shut().map_err(program::code)?;
        synced
    };
    if let Err(code) = read() {
        tally.add_code(&code, log);
    }
    rows
}

/// Missing, doubled and undecryptable, from what was sent and what the store shows.
fn count(sent: &BTreeMap<u64, String>, shown: &[Shown]) -> (u32, u32, u32) {
    let (mut texts, mut unread) = (BTreeSet::new(), BTreeSet::new());
    let mut doubled = 0;
    for (seq, text) in shown {
        match text {
            Some(text) => doubled += u32::from(!texts.insert(text)),
            None => {
                unread.insert(seq);
            }
        }
    }
    let missing = sent
        .iter()
        .filter(|(seq, text)| !texts.contains(text) && !unread.contains(seq))
        .count();
    (missing as u32, doubled, unread.len() as u32)
}

fn keep(path: &Path, lines: &[String]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    lines.iter().try_for_each(|line| writeln!(file, "{line}"))
}

/// What became of the lock of processes that were killed while they held it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Freed {
    pub refused_while_alive: u32,
    /// Refusals after the killed process had been waited for.
    pub refused_after_reaping: u32,
    /// The longest time from the signal to the start of an open that got the lock.
    pub longest: Duration,
}

/// `n` times: the app holds the store, another open is refused, the app is killed, and the store is opened at once.
pub fn freed_after_kill(n: u32) -> Freed {
    let folder = Folder::new();
    let dir = folder.0.as_path();
    let (_sender, _server) = set_up(dir);
    let log = Arc::new(Log {
        start: Instant::now(),
        round: AtomicU32::new(0),
        lines: Mutex::default(),
    });
    let mut tally = Tally::default();
    let mut freed = Freed {
        refused_while_alive: 0,
        refused_after_reaping: 0,
        longest: Duration::ZERO,
    };
    let refused = || matches!(program::open(dir, LockMode::Held), Err(code) if code == REFUSED);
    for _ in 0..n {
        let mut app = Program::start("app", dir, LockMode::Held, 1, &log);
        let since = Instant::now();
        // "idle" is said with the store open.
        while !locked(&log.lines)
            .iter()
            .any(|l| l.contains(&format!(" {}: idle", app.child.id())))
            && since.elapsed() < HUNG
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        freed.refused_while_alive += u32::from(refused());
        let _ = app.child.kill();
        let killed = Instant::now();
        // Not waited for yet: the kernel frees the lock while the process ends, not when its parent looks.
        let took = loop {
            let at = killed.elapsed();
            if !refused() || at > HUNG {
                break at;
            }
        };
        freed.longest = freed.longest.max(took);
        app.end(&mut tally, &log);
        freed.refused_after_reaping += u32::from(refused());
    }
    println!("{n} holders killed: {freed:?}");
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_sees_a_dropped_a_doubled_and_an_unread_message() {
        let sent = BTreeMap::from([1, 2, 3, 4].map(|n| (n, format!("message {n}"))));
        let row = |seq: u64, text: u64| (seq, Some(format!("message {text}")));
        let all = vec![row(1, 1), row(2, 2), row(3, 3), row(4, 4)];
        assert_eq!(count(&sent, &all), (0, 0, 0));
        assert_eq!(count(&sent, &all[1..]), (1, 0, 0));
        assert_eq!(
            count(&sent, &[all.clone(), vec![row(5, 4)]].concat()),
            (0, 1, 0)
        );
        assert_eq!(
            count(&sent, &[all[1..].to_vec(), vec![(1, None)]].concat()),
            (0, 0, 1)
        );
    }
}
