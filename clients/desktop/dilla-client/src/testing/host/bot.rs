//! Task 28: a test host that runs dilla's real Bot (`dilla-testhost -bot`, Bot v2 task 11), as the retired browser suite's host
//! ran it for the web specs with `botRuntime: true` and `advanceClockWithWall: true`.
//!
//! The host supervises `target/dillabot` (built with `-tags dilla_testhost`) and its helper `dilla-bot-core` (release) as
//! dillad does, a child on `<data-dir>-bot/gateway.sock` in `dev_same_user` mode, with the operator runtime credential
//! the host wrote (`-bot-runtime-secret`). The Bot is started and stopped through `/debug/bot/…` on the host's control
//! listener; a start waits for its "bot service healthy" line. The host's fake clock follows the wall clock (one tick a
//! second), because the Bot signs and checks times against its own wall clock.
//!
//! Needs, beside the host's own binaries: `target/dillabot` (`go build -tags dilla_testhost -o target/dillabot
//! ./cmd/dillabot`, or `DILLABOT`) and `dilla-bot-core` (`cargo build -p dilla-bot-core --release`, at
//! `$CARGO_TARGET_DIR/release` else `target/release`, or `DILLA_BOT_CORE`).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::{Host, repo_root};

/// How long a Bot start may take to log "bot service healthy" (the web specs' `WAIT_MS` on CI).
pub const BOT_START: Duration = Duration::from_secs(90);

/// Capability bits of an installation (internal/api/bot_installations.go `botCap*`).
pub mod cap {
    pub const MUSIC: u64 = 1;
    pub const WELCOME: u64 = 1 << 1;
    pub const ROLES: u64 = 1 << 2;
    pub const ANNOUNCEMENTS: u64 = 1 << 3;
    pub const WARNINGS: u64 = 1 << 4;
    pub const REMOVAL: u64 = 1 << 5;
    pub const KICK: u64 = 1 << 6;
    pub const BAN: u64 = 1 << 7;
    pub const POLLS: u64 = 1 << 8;
    pub const REMINDERS: u64 = 1 << 9;
}

/// The Bot side of a host started with [`super::start_bot_host`].
pub(super) struct BotSide {
    pub(super) state_dir: PathBuf,
    /// "bot service healthy" lines seen in the host's output (the supervised Bot logs there).
    healthy: Arc<AtomicUsize>,
    /// The Bot intake's "bot command refused" lines, for a failing test to print.
    refusals: Arc<Mutex<Vec<String>>>,
    /// The Bot's "bot text group resynced after prune" lines seen (winter follow-ups Task 11).
    resynced: Arc<AtomicUsize>,
    /// The Bot's "bot text group resync refused" lines (each names a fixed code).
    resync_refusals: Arc<Mutex<Vec<String>>>,
    /// The newest [`LINES_KEPT`] lines of the host's output, as [`HostLine`] keeps them.
    lines: Arc<Mutex<VecDeque<HostLine>>>,
    running: AtomicBool,
    /// Stops the wall-clock follower.
    stop_clock: Arc<AtomicBool>,
}

impl Drop for BotSide {
    fn drop(&mut self) {
        self.stop_clock.store(true, Ordering::SeqCst);
    }
}

/// How many of the host's newest lines are kept for [`Host::bot_host_lines`].
const LINES_KEPT: usize = 4096;

/// The log messages a test may repeat when it says what the instance and its Bot were doing ([`HostLine::message`]): the
/// lines on and beside a sealed command's path, each as the Go side writes it (cmd/dillabot, internal/bot,
/// internal/botsupervisor, internal/gateway). Each is a fixed text with no id, name or payload in it. A line with any
/// other message is kept without one, so a message put together at run time is never repeated. A message the Go side
/// rewords loses its name here until this list follows; its time, level and wait are still kept.
const NAMED_LINES: &[&str] = &[
    // A wait on a command's path, logged with how long it was.
    "bot helper gate wait",
    "bot rate limiter wait",
    "bot command waiting for a replacement helper",
    "bot command answer waiting for a replacement helper",
    // A command that was not answered as usual.
    "bot command refused",
    "bot command open failed",
    "bot command answer not sealed",
    "bot command answer not delivered",
    "bot command handler ended without a final answer",
    "bot command relay malformed",
    "bot command relay for no sealed intake",
    "bot command intake queue full; command dropped",
    "bot text command intake deferred",
    // The Bot's feed and its connection.
    "bot feed ready for commands",
    "bot feed not ready within the budget",
    "bot feed event held; applying it again",
    "bot feed event given up after its retries; its user stays held",
    "bot feed event dropped",
    "bot gateway acknowledgement deferred",
    "bot gateway reconnect scheduled",
    "bot gateway requires session reconciliation",
    "gateway: read loop ended",
    "gateway: connection suspended",
    // The Bot's passes, which share the helper with its commands.
    "bot installations changed; reconciling",
    "bot installation or interaction group still joining; reconciling it again",
    "bot installation identity and membership reconciled",
    "bot identity reconciliation healthy",
    "bot moderation evidence retention maintenance complete",
    "bot installation poll degraded",
    "bot installation poll recovered",
    "bot scheduled work deferred",
    "bot limiter cache admission deferred",
    "bot runtime status report deferred",
    // The Bot's process and its helper's.
    "bot service starting",
    "bot service healthy",
    "bot native helper starting",
    "bot native helper closed",
    "the Bot started",
    "the Bot exited",
    "restarting the Bot",
    "stopping the Bot",
];

/// The levels the Go side logs at.
const LEVELS: &[&str] = &["DEBUG", "INFO", "WARN", "ERROR"];

/// A wait line's `priority`, in the order the Bot numbers them (internal/bot/client `RequestPriority`): the helper's
/// gate logs the name, the rate limiter the number.
const PRIORITIES: &[&str] = &["background", "interactive", "immediate"];

/// The fields a line says a wait or a step's length in, each a whole number of ms.
const WAIT_FIELDS: &[&str] = &["duration_ms", "wait_ms", "elapsed_ms"];

/// What is kept of one line of the host's output, which carries the instance's log and its supervised Bot's: when the
/// line was written, and only what a test can repeat in its own output. No text of the line is kept, so an id, a name
/// or a payload in it cannot reach a log through this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostLine {
    /// The line's own `time` (the Go side's wall clock). For a line without one (a panic, the helper's own stderr),
    /// when this process read it.
    pub at: SystemTime,
    /// `DEBUG`, `INFO`, `WARN` or `ERROR`.
    pub level: Option<&'static str>,
    /// The line's message, when it is one of the fixed texts this file lists ([`NAMED_LINES`]).
    pub message: Option<&'static str>,
    /// A wait line's `priority`: `background`, `interactive` or `immediate`.
    pub priority: Option<&'static str>,
    /// How long the line says something waited or took, in ms (`duration_ms`, `wait_ms` or `elapsed_ms`).
    pub waited_ms: Option<u64>,
}

impl HostLine {
    /// What is kept of `line`, read from the host at `read_at`.
    pub fn read(line: &str, read_at: SystemTime) -> HostLine {
        use serde_json::Value;
        let record = serde_json::from_str::<Value>(line).ok();
        let field = |key: &str| record.as_ref().and_then(|r| r.get(key));
        let text = |key: &str| field(key).and_then(Value::as_str);
        let listed = |list: &[&'static str], value: Option<&str>| {
            value.and_then(|v| list.iter().copied().find(|l| *l == v))
        };
        let priority = match field("priority") {
            Some(Value::String(name)) => listed(PRIORITIES, Some(name)),
            Some(Value::Number(n)) => n
                .as_u64()
                .and_then(|n| PRIORITIES.get(usize::try_from(n).ok()?).copied()),
            _ => None,
        };
        HostLine {
            at: text("time").and_then(rfc3339).unwrap_or(read_at),
            level: listed(LEVELS, text("level")),
            message: listed(NAMED_LINES, text("msg")),
            priority,
            waited_ms: WAIT_FIELDS
                .iter()
                .find_map(|key| field(key).and_then(Value::as_u64)),
        }
    }
}

/// An RFC 3339 time as Go's slog writes it (`2026-12-24T16:06:13.382534444Z`, or with an offset such as `+01:00`).
fn rfc3339(text: &str) -> Option<SystemTime> {
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let punctuation = [(4, "-"), (7, "-"), (10, "T"), (13, ":"), (16, ":")];
    if !punctuation
        .iter()
        .all(|(at, mark)| text.get(*at..*at + 1) == Some(*mark))
    {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let rest = text.get(19..)?;
    let (fraction, zone) = match rest.strip_prefix('.') {
        Some(r) => r.split_at(r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())),
        None => ("", rest),
    };
    let nanos = format!("{fraction:0<9}").get(..9)?.parse::<u32>().ok()?;
    let east = match zone.as_bytes() {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let seconds = number(text.len() - 5, text.len() - 3)? * 3600
                + number(text.len() - 2, text.len())? * 60;
            if *sign == b'-' { -seconds } else { seconds }
        }
        _ => return None,
    };
    // The days from 1970-01-01 to the civil date (proleptic Gregorian), counted in years that begin in March.
    let years = if month <= 2 { year - 1 } else { year };
    let (era, year_of_era) = (years.div_euclid(400), years.rem_euclid(400));
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
        + day_of_year
        - 719_468;
    let unix = days * 86_400 + hour * 3600 + minute * 60 + second - east;
    Some(SystemTime::UNIX_EPOCH + Duration::new(u64::try_from(unix).ok()?, nanos))
}

fn env_or(var: &str, default: PathBuf) -> PathBuf {
    std::env::var_os(var).map_or(default, PathBuf::from)
}

/// The Bot's binaries: the dillabot built with `-tags dilla_testhost`, and the release helper.
pub(super) fn binaries() -> (PathBuf, PathBuf) {
    let root = repo_root();
    let bot = env_or("DILLABOT", root.join("target/dillabot"));
    let target = env_or("CARGO_TARGET_DIR", root.join("target"));
    let target = if target.is_relative() {
        root.join(target)
    } else {
        target
    };
    let helper = env_or("DILLA_BOT_CORE", target.join("release/dilla-bot-core"));
    assert!(
        bot.exists(),
        "{} missing: go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot",
        bot.display()
    );
    assert!(
        helper.exists(),
        "{} missing: cargo build -p dilla-bot-core --release --locked",
        helper.display()
    );
    (bot, helper)
}

/// The host flags of a Bot host (host.ts `hostArgs` with `botRuntime`).
pub(super) fn args(
    data: &std::path::Path,
    wasm: &std::path::Path,
) -> (Vec<std::ffi::OsString>, PathBuf) {
    let (bot, helper) = binaries();
    let state = data.join("bot-state");
    let token = state.join("runtime.token");
    let mut a: Vec<std::ffi::OsString> = Vec::new();
    for (flag, value) in [
        ("-bot-runtime-secret", token.as_os_str()),
        ("-bot-executable", bot.as_os_str()),
        ("-bot-helper", helper.as_os_str()),
        ("-bot-wasi", wasm.as_os_str()),
        ("-bot-state-dir", state.as_os_str()),
    ] {
        a.push(flag.into());
        a.push(value.to_owned());
    }
    a.push("-bot".into());
    (a, state)
}

/// Reads the host's stderr: every line goes on to this process's stderr, the Bot's health and refusal lines are
/// counted, and what a test can repeat of each line is kept ([`HostLine`]).
pub(super) fn watch(stderr: std::process::ChildStderr, state_dir: PathBuf) -> BotSide {
    let healthy = Arc::new(AtomicUsize::new(0));
    let refusals = Arc::new(Mutex::new(Vec::new()));
    let resynced = Arc::new(AtomicUsize::new(0));
    let resync_refusals = Arc::new(Mutex::new(Vec::new()));
    let lines = Arc::new(Mutex::new(VecDeque::new()));
    let (h, r) = (healthy.clone(), refusals.clone());
    let (rs, rr) = (resynced.clone(), resync_refusals.clone());
    let kept = lines.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            {
                let mut kept = kept.lock().unwrap();
                if kept.len() == LINES_KEPT {
                    kept.pop_front();
                }
                kept.push_back(HostLine::read(&line, SystemTime::now()));
            }
            if line.contains("bot service healthy") {
                h.fetch_add(1, Ordering::SeqCst);
            }
            if line.contains("bot command refused") {
                r.lock().unwrap().push(line.clone());
            }
            if line.contains("bot text group resynced after prune") {
                rs.fetch_add(1, Ordering::SeqCst);
            }
            if line.contains("bot text group resync refused") {
                rr.lock().unwrap().push(line.clone());
            }
            eprintln!("{line}");
        }
    });
    BotSide {
        state_dir,
        healthy,
        refusals,
        resynced,
        resync_refusals,
        lines,
        running: AtomicBool::new(false),
        stop_clock: Arc::new(AtomicBool::new(false)),
    }
}

/// The wall-clock follower (wall-clock.ts): each second, the whole wall seconds since the last applied one move the
/// host's fake clock on, so a deliberate lead (`advance_clock`) is kept.
pub(super) fn follow_wall_clock(control: String, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let http = ::reqwest::Client::new();
        let url = format!("{control}/debug/clock");
        let mut through = Instant::now();
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
            let seconds = through.elapsed().as_secs();
            if seconds == 0 {
                continue;
            }
            let ok = rt.block_on(async {
                http.post(&url)
                    .header("content-type", "application/json")
                    .body(format!("{{\"seconds\":{seconds}}}"))
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
            });
            if !ok {
                // The host is gone (or going): nothing more to follow.
                return;
            }
            through += Duration::from_secs(seconds);
        }
    });
}

impl BotSide {
    pub(super) fn stop_clock(&self) -> Arc<AtomicBool> {
        self.stop_clock.clone()
    }

    /// The host is dropped: the clock stops following, and a running Bot is stopped through the control listener.
    pub(super) fn stop_on_drop(&self, control: &str) {
        self.stop_clock.store(true, Ordering::SeqCst);
        if self.running.load(Ordering::SeqCst) {
            let _ = post(&format!("{control}/debug/bot/stop"));
        }
    }
}

/// A fresh data directory for a Bot host: `$DILLA_E2E_HOST_DATA_ROOT/<pid>-<n>` (default root /tmp/dw), short enough for
/// the Bot's socket path; `tag` names it in the host's log line only.
pub(super) fn data_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = env_or("DILLA_E2E_HOST_DATA_ROOT", PathBuf::from("/tmp/dw"));
    private_root(&root);
    let dir = root.join(format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    eprintln!("bot test host {tag}: {}", dir.display());
    dir
}

/// t28-bot-review M4: the predictable root (/tmp/dw) is made 0700, and one that is a symlink or another user's (made
/// first by someone else on a shared machine, who would then own our data and socket dirs) is refused.
fn private_root(root: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        match std::fs::DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("{}: {e}", root.display()),
        }
        let meta = std::fs::symlink_metadata(root).unwrap();
        assert!(
            meta.file_type().is_dir(),
            "{} is not a directory (a symlink?)",
            root.display()
        );
        // Our uid: the owner of a file this process just made. One probe per call: tests of one process run in
        // parallel, and a shared name let one test remove the probe between another's write and its read.
        static PROBE: AtomicUsize = AtomicUsize::new(0);
        let probe = std::env::temp_dir().join(format!(
            "dw-uid-{}-{}",
            std::process::id(),
            PROBE.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::write(&probe, b"").unwrap();
        let me = std::fs::metadata(&probe).unwrap().uid();
        let _ = std::fs::remove_file(&probe);
        assert_eq!(
            meta.uid(),
            me,
            "{} belongs to another user: set DILLA_E2E_HOST_DATA_ROOT",
            root.display()
        );
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(root).unwrap();
}

/// The Bot's socket directory, `<data-dir>-bot` (cmd/dilla-testhost/bot.go `botConfig`).
pub(super) fn socket_dir(data: &std::path::Path) -> PathBuf {
    let mut name = data.file_name().unwrap_or_default().to_owned();
    name.push("-bot");
    data.with_file_name(name)
}

fn post(url: &str) -> u16 {
    let url = url.to_owned();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            ::reqwest::Client::new()
                .post(url)
                .header("content-type", "application/json")
                .body("{}")
                .send()
                .await
                .map_or(0, |r| r.status().as_u16())
        })
    })
    .join()
    .unwrap()
}

impl Host {
    /// Moves the host's frozen fake clock to the wall clock and keeps it there (one tick a second), as a real instance's
    /// clock runs: for tests that compare the instance's times with the time that passed (a Bot host does this itself).
    /// The follower ends with the host.
    pub fn follow_wall_clock(&self) {
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let behind = wall.saturating_sub(super::clock_now(self));
        if behind > 0 {
            super::advance_clock(self, behind);
        }
        follow_wall_clock(self.control.clone(), Arc::new(AtomicBool::new(false)));
    }

    fn bot_side(&self) -> &BotSide {
        self.bot
            .as_ref()
            .expect("a host started with start_bot_host")
    }

    /// Starts the supervised Bot (POST /debug/bot/start) and waits for its "bot service healthy" line. Blocking.
    pub fn start_bot(&self) {
        let b = self.bot_side();
        assert!(
            !b.running.load(Ordering::SeqCst),
            "the host's Bot is already running"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let token = b.state_dir.join("runtime.token");
            let mode = |p: &std::path::Path, m: u32| {
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
            };
            mode(&b.state_dir, 0o700);
            mode(&self.data, 0o700);
            mode(&token, 0o600);
        }
        let before = b.healthy.load(Ordering::SeqCst);
        assert_eq!(post(&format!("{}/debug/bot/start", self.control)), 204);
        let deadline = Instant::now() + BOT_START;
        while b.healthy.load(Ordering::SeqCst) <= before {
            if Instant::now() > deadline {
                let _ = post(&format!("{}/debug/bot/stop", self.control));
                panic!(
                    "the supervised Bot did not become healthy within {BOT_START:?}; see the host's output"
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        b.running.store(true, Ordering::SeqCst);
    }

    /// Stops the supervised Bot (SIGTERM, then SIGKILL after the supervisor's grace) and waits for it. Blocking.
    pub fn stop_bot(&self) {
        let b = self.bot_side();
        assert_eq!(post(&format!("{}/debug/bot/stop", self.control)), 204);
        b.running.store(false, Ordering::SeqCst);
    }

    /// [`Host::stop_bot`], then [`Host::start_bot`] (host.ts `restartBotRuntime`).
    pub fn restart_bot(&self) {
        self.stop_bot();
        self.start_bot();
    }

    /// The Bot intake's "bot command refused" lines so far (a failing first command names the gate that refused it).
    pub fn bot_refusals(&self) -> Vec<String> {
        self.bot_side().refusals.lock().unwrap().clone()
    }

    /// The Bot's own-leaf text resyncs so far (winter follow-ups Task 11), read off its log: how many landed ("bot text
    /// group resynced after prune"), and the line of each one refused ("bot text group resync refused", with its code).
    pub fn bot_text_resyncs(&self) -> (usize, Vec<String>) {
        let b = self.bot_side();
        (
            b.resynced.load(Ordering::SeqCst),
            b.resync_refusals.lock().unwrap().clone(),
        )
    }

    /// What the host's output said from `from` to `to`, by each line's own time: the instance's log (warnings and
    /// errors) and its Bot's, as [`HostLine`] keeps them, in the order read. The newest [`LINES_KEPT`] lines are held.
    /// A line reaches this a moment after it is written (a thread of this process reads the host's pipe).
    pub fn bot_host_lines(&self, from: SystemTime, to: SystemTime) -> Vec<HostLine> {
        let kept = self.bot_side().lines.lock().unwrap();
        kept.iter()
            .filter(|l| l.at >= from && l.at <= to)
            .cloned()
            .collect()
    }

    /// The operator runtime credential's installation list (GET /debug/bot/installations): each row's community id and
    /// state (3 ready).
    pub fn bot_installations(&self) -> Vec<([u8; 16], u64)> {
        use crate::gateway::frames::Value;
        let token = std::fs::read_to_string(self.bot_side().state_dir.join("runtime.token"))
            .expect("the runtime credential");
        let url = format!("{}/debug/bot/installations", self.control);
        let body = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let r = ::reqwest::Client::new()
                    .get(url)
                    .bearer_auth(token.trim())
                    .header("accept", "application/cbor")
                    .send()
                    .await
                    .unwrap();
                assert!(r.status().is_success(), "installations: {}", r.status());
                r.bytes().await.unwrap().to_vec()
            })
        })
        .join()
        .unwrap();
        let Ok(Value::Array(rows)) = Value::decode(&body) else {
            panic!("installations: not a CBOR array");
        };
        rows.into_iter()
            .map(|row| {
                let Value::Array(f) = row else {
                    panic!("installation row: not an array")
                };
                let community = match &f[1] {
                    Value::Bytes(b) => <[u8; 16]>::try_from(b.as_slice()).unwrap(),
                    other => panic!("installation community: {other:?}"),
                };
                let state = match &f[2] {
                    Value::Uint(s) => *s,
                    other => panic!("installation state: {other:?}"),
                };
                (community, state)
            })
            .collect()
    }
}

/// The owner enables the community's Bot with `capabilities` as Server settings → Bot does (a password step-up, then the
/// configure route), and waits until the instance reads the installation ready (state 3, "admin.bot.status.ready") and
/// this device holds the Bot's catalog with its command key verified against the pinned Bot user. Answers the
/// installation.
pub async fn enable_bot(
    client: &crate::Client,
    community: [u8; 16],
    capabilities: u64,
) -> crate::state::bot_admin::Installation {
    use crate::features::factors::StepUpMethod;
    use crate::state::CommunityId;
    let community = CommunityId(community);
    super::wait_for(client, Duration::from_secs(30), "the community", |s| {
        s.members.contains_key(&community)
    })
    .await;
    let token = client
        .factors()
        .step_up(
            StepUpMethod::Password,
            zeroize::Zeroizing::new(super::PASSWORD.to_owned()),
        )
        .await
        .expect("the password steps up");
    let admin = client.bot_admin();
    admin
        .configure_installation(
            community,
            crate::features::bot_admin::new_request_id(),
            None,
            capabilities,
            token.0,
        )
        .await
        .expect("an answer")
        .expect("the Bot is enabled");
    let deadline = Instant::now() + BOT_START;
    let installation = loop {
        let row = admin
            .refresh_installation(community)
            .await
            .expect("an answer")
            .expect("the installation reads");
        if let Some(i) = row.filter(|i| i.state == 3) {
            break i;
        }
        assert!(
            Instant::now() < deadline,
            "the Bot never became ready: {:?}",
            client
                .state()
                .borrow()
                .bot_admin
                .installation
                .get(&community)
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    wait_for_catalog(client, community.0, Duration::from_secs(90)).await;
    installation
}

/// Waits until this device holds `community`'s Bot catalog with commands and a verified key, reading it again each second
/// (op 61 pushes it too).
pub async fn wait_for_catalog(client: &crate::Client, community: [u8; 16], within: Duration) {
    let community = crate::state::CommunityId(community);
    let deadline = Instant::now() + within;
    loop {
        let ok = client
            .state()
            .borrow()
            .bot
            .catalogs
            .get(&community)
            .is_some_and(|v| !v.commands.is_empty() && v.fingerprint.is_some());
        if ok {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no verified Bot catalog: {:?}",
            client.state().borrow().bot.catalogs.get(&community)
        );
        let _ = client.bot().sync_catalog(community).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
