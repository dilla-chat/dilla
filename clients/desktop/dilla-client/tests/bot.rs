//! Task 20's client tests for the bot area (standard procedure S2), against a real dillad.
//!
//! Needs `target/dilla-testhost` and the WASI core, like `tests/sync.rs`; `#[ignore]`d so a plain `cargo test` needs no
//! Go toolchain. The pure logic (the slash parser, private results, reminder times, poll payloads) is unit-tested in
//! `src/features/{bot,utilities}/`.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use dilla_client::Client;
use dilla_client::features::bot::run::{Text, Texts, Zone};
use dilla_client::features::bot::{RunOutcome, not_a_command};
use dilla_client::state::bot::{
    Conversation, PRIVATE_RESULT_TTL_MS, PrivateResult, ReminderStatus, ResultProvider,
    ResultStatus,
};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_client::testing::host::bot::{HostLine, cap, enable_bot};
use dilla_client::testing::host::{
    Host, Person, clear_session, community, sign_up, start, start_bot_host, start_host, wait_for,
};

async fn two_people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "ada", "ada", tag).await;
    let b = sign_up(&host, &invite, "bjorn", "bjorn", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community(&host, &a, "midgard", &[&b]);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap()
}

async fn general(client: &Client, community: [u8; 16]) -> ChannelId {
    let s = wait_for(client, Duration::from_secs(30), "the channel list", |s| {
        s.channel_named(CommunityId(community), "general").is_some()
    })
    .await;
    s.channel_named(CommunityId(community), "general")
        .unwrap()
        .id
}

fn bodies(s: &AppState, channel: ChannelId) -> Vec<String> {
    s.timelines
        .get(&channel)
        .map(|t| t.items.iter().map(|i| i.body.clone()).collect())
        .unwrap_or_default()
}

/// e2e/web/slash-commands.spec.ts "composer keeps private results private, publishes only explicit text, and retains
/// separate channel/thread drafts" (its private-result half; the drafts are the composer's, Task 9): `/help` and an
/// unknown `/xyz` answer with rows only this device holds; nothing reaches the other device's timeline or this one's;
/// `//shrug` posts `/shrug` literally; the rows are gone after a restart and go away by themselves after the TTL.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn private_results_stay_private_and_auto_dismiss() {
    let (_host, pa, pb, c) = two_people("private").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    b.open_channel(channel)
        .await
        .unwrap()
        .expect("b joins general");
    let here = Conversation {
        channel,
        thread: None,
    };
    let community = Some(CommunityId(c));

    let help = a.bot().run(here, community, "/help");
    let unknown = a.bot().run(here, community, "/xyz");
    assert!(matches!(help, RunOutcome::Private(_)), "{help:?}");
    assert!(matches!(unknown, RunOutcome::Private(_)), "{unknown:?}");
    let s = wait_for(&a, Duration::from_secs(5), "a's two private rows", |s| {
        s.bot.results(&here).len() == 2
    })
    .await;
    let rows = s.bot.results(&here);
    assert_eq!(
        (rows[0].status, rows[0].provider),
        (ResultStatus::Success, ResultProvider::Builtin)
    );
    assert!(rows[0].text.starts_with("/help [command]"));
    assert_eq!(rows[1].status, ResultStatus::Failed);
    assert_eq!(rows[1].text, not_a_command("xyz"));
    let settled = rows
        .iter()
        .map(|r| r.settled_at.expect("a finished row is stamped"))
        .max()
        .unwrap();

    // An explicit literal is the only thing that posts.
    let RunOutcome::Post(text) = a.bot().run(here, community, "//shrug") else {
        panic!("a double slash posts its text");
    };
    assert_eq!(text, "/shrug");
    a.send_text(channel, text).await.unwrap().expect("queued");
    let seen = wait_for(&b, Duration::from_secs(10), "b to see the literal", |s| {
        bodies(s, channel).contains(&"/shrug".to_owned())
    })
    .await;
    // The other device holds no private row, and neither timeline carries one.
    assert!(
        seen.bot.private_results.is_empty(),
        "b holds no private result"
    );
    assert_eq!(
        bodies(&seen, channel),
        ["/shrug"],
        "b's timeline holds only the explicit post"
    );
    let mine = a.state().borrow().clone();
    assert!(
        bodies(&mine, channel).iter().all(|b| b == "/shrug"),
        "a's timeline holds no private result: {:?}",
        bodies(&mine, channel)
    );

    // Not yet due: the rows stay; at the TTL they go.
    a.bot().sweep_at(settled + PRIVATE_RESULT_TTL_MS - 1);
    wait_for(
        &a,
        Duration::from_secs(5),
        "the rows to stay before the TTL",
        |s| s.bot.results(&here).len() == 2,
    )
    .await;
    a.bot().sweep_at(settled + PRIVATE_RESULT_TTL_MS);
    wait_for(
        &a,
        Duration::from_secs(5),
        "the rows to go at the TTL",
        |s| s.bot.results(&here).is_empty(),
    )
    .await;

    // A row made now is gone after a restart: nothing about it was stored.
    a.bot().run(here, community, "/help");
    wait_for(&a, Duration::from_secs(5), "a new row", |s| {
        s.bot.results(&here).len() == 1
    })
    .await;
    a.stop();
    let a = start(&pa).await;
    let s = wait_for(&a, Duration::from_secs(30), "a to sync again", |s| {
        s.channel(channel).is_some()
    })
    .await;
    assert!(
        s.bot.private_results.is_empty(),
        "a restart holds no private result"
    );
}

/// The sealed path against a real dillad with no Bot (this host runs none; Task 28's tests below run one): the catalog read
/// leaves nothing to seal to, so a Bot command is refused on this device (`E_BOT_OFFLINE`) before anything is sealed or
/// posted, and Task 21's operations over the same transport are refused the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_bot_command_with_no_verified_key_is_refused_before_anything_is_sent() {
    use dilla_client::features::bot::sealed::{RunEnd, Submit};
    use dilla_client::features::bot_admin::{BotArg, BotOperations, BotRequest, OpError};

    let (_host, pa, _pb, c) = two_people("nobot").await;
    let a = start(&pa).await;
    let channel = general(&a, c).await;
    let community = CommunityId(c);
    // The instance answers for a community without a Bot (a 404, or a catalog with no key); either way no key is held.
    let _ = a.bot().sync_catalog(community).await;
    let sealed = a.bot().sealed();
    let submit = Submit {
        community,
        channel: Some(channel),
        operation: 80,
        args: vec![BotArg::Uint(3600), BotArg::Text("stretch".into())],
        request_id: [5; 16],
    };
    let started = std::time::Instant::now();
    let end = sealed.run(&submit, |_| {}).await;
    let RunEnd::Refused(r) = end else {
        panic!("refused locally, not {end:?}");
    };
    assert_eq!((r.code.as_str(), r.status), ("E_BOT_OFFLINE", 503));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "no wait for an answer that cannot come"
    );
    assert!(
        !sealed.holds([5; 16]),
        "no reply secret is kept for a command that was never sealed"
    );
    let err = BotOperations::new(community, a.bot().transport())
        .request(BotRequest {
            operation: 94,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&err, OpError::Refused { code, .. } if code == "E_BOT_OFFLINE"),
        "{err:?}"
    );
}

// ---- Task 28: against dilla's real Bot (`testing::host::bot`) ----

/// [`two_people`] on a host that runs the Bot.
async fn two_people_with_bot(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_bot_host(&tag, "127.0.0.1:0")
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "ada", "ada", tag).await;
    let b = sign_up(&host, &invite, "bjorn", "bjorn", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community(&host, &a, "midgard", &[&b]);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap()
}

/// The result rows' copy: a test reads the Bot's own answers, so the client's texts are their debug names.
fn texts() -> Texts {
    Arc::new(|t: &Text| format!("{t:?}"))
}

fn utc() -> Zone {
    Zone {
        name: "UTC".into(),
        offset_at: Arc::new(|_| 0),
    }
}

/// Types `draft` in `here` and sends it as the picker does: a Bot command runs sealed; answers its private row's id.
fn run_bot(client: &Client, here: Conversation, community: CommunityId, draft: &str) -> u64 {
    match client.bot().run(here, Some(community), draft) {
        RunOutcome::Bot { definition, args } => client.bot().run_command(
            here,
            community,
            Some(here.channel),
            definition,
            args,
            &utc(),
            texts(),
        ),
        other => panic!("{draft} is a Bot command here, not {other:?}"),
    }
}

/// Waits for the private row `row` in `here` to finish (not pending), and answers it.
async fn settled(client: &Client, here: Conversation, row: u64, within: Duration) -> PrivateResult {
    let s = wait_for(client, within, "the Bot's answer", |s| {
        s.bot
            .results(&here)
            .iter()
            .any(|r| r.id == row && r.status != ResultStatus::Pending)
    })
    .await;
    s.bot
        .results(&here)
        .iter()
        .find(|r| r.id == row)
        .unwrap()
        .clone()
}

/// e2e/web/bot-commands.spec.ts "/remind round trip": with the Reminders capability on, `/remind in 1 minute <text>` is
/// one sealed command whose answer ("Saved…") opens on this device in a private row; the host's clock runs with the wall
/// clock, so a minute later the Bot lists the reminder as due (the inbox's Due tab).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
async fn remind_round_trip_through_sealed_commands() {
    let (_host, pa, _pb, c) = two_people_with_bot("t28-remind").await;
    let a = start(&pa).await;
    let channel = general(&a, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    let community = CommunityId(c);
    enable_bot(&a, c, cap::REMINDERS).await;
    let here = Conversation {
        channel,
        thread: None,
    };
    let text = format!("sealed reminder {}", std::process::id());
    let row = run_bot(
        &a,
        here,
        community,
        &format!("/remind when:1m text:\"{text}\""),
    );
    let answer = settled(&a, here, row, Duration::from_secs(90)).await;
    assert_eq!(
        (answer.status, answer.provider),
        (ResultStatus::Success, ResultProvider::Bot),
        "{answer:?}"
    );
    assert!(answer.text.contains("Saved"), "{answer:?}");
    // Nothing of the command reached the channel.
    assert!(bodies(&a.state().borrow(), channel).is_empty());

    let upcoming = a.utilities().refresh_reminders(community).await.unwrap();
    let mine = upcoming
        .iter()
        .find(|r| r.text == text)
        .expect("the reminder is listed");
    assert_eq!(mine.state, ReminderStatus::Scheduled);
    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    loop {
        let all = a.utilities().refresh_reminders(community).await.unwrap();
        if all
            .iter()
            .any(|r| r.text == text && r.state == ReminderStatus::Due)
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the reminder never fell due: {all:?}"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    a.stop();
}

/// G2: Enter to the first answer, at p95, within the connection's RTT plus this (bot-commands.spec.ts).
const G2_HEADROOM_MS: f64 = 100.0;
/// The commands of one G2 measurement. Their p95 ([`g2_figures`]) is the third slowest, so two slow commands are within
/// "at p95" and a third is a miss. The web spec's 20 made the second slowest the p95: two stalled commands failed the run.
const G2_RUNS: usize = 48;
/// A measurement whose p95 misses the budget narrowly ([`G2_STALLS`]) is taken once more, and a second miss fails the
/// test. A slow path is slow each time it is measured; a shared runner's stall is not (desktop-gpui run 51618577604:
/// three of 20 commands took 134 to 333 ms and the other 17 took 34 to 59 ms). The first miss still shows in the run's
/// log, with what is known of each slow command ([`g2_explain`]).
///
/// Each command leaves a scheduled reminder, and the Bot keeps at most 100 for a member (internal/bot/reminders
/// `maxOutstanding`): the warm-up and both measurements make 97.
const G2_MEASUREMENTS: usize = 2;
// Under 100, not up to it: the warm-up's reminder is one more.
const _: () = assert!(G2_RUNS * G2_MEASUREMENTS < 100);
/// The most commands over the budget that a missed measurement may have and still be taken again. The commands run one
/// after the other, so one stall holds one command: the run above had three. More than this many is not what stalls look
/// like but what a slow path does, also one that is slow only at first (a wait in the Bot's first second on a
/// connection, which a second measurement never meets), and fails at once.
const G2_STALLS: usize = 5;

/// One G2 measurement's figures against its budget.
struct G2Figures {
    /// As the web specs take it: the sorted sample at `ceil(n * 0.95) - 1`.
    p95: f64,
    median: f64,
    /// How many samples are over the budget.
    over: usize,
}

fn g2_figures(samples: &[f64], budget: f64) -> G2Figures {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    G2Figures {
        p95: sorted[(sorted.len() as f64 * 0.95).ceil() as usize - 1],
        median: sorted[sorted.len() / 2],
        over: sorted.iter().filter(|s| **s > budget).count(),
    }
}

/// What one G2 measurement decides.
#[derive(Debug, PartialEq)]
enum G2Verdict {
    /// Its p95 is within the budget: the test passes.
    Met,
    /// It missed narrowly and no measurement missed before it: it is taken again.
    Retake,
    /// The test fails, and why.
    Failed(&'static str),
}

/// The verdict on a measurement with `figures` against `budget`, after `missed_before` measurements that missed. A
/// median over the budget fails at once (no stall holds half the commands), and so do more commands over it than
/// [`G2_STALLS`]; a narrow miss fails when it is the last of [`G2_MEASUREMENTS`].
fn g2_verdict(missed_before: usize, figures: &G2Figures, budget: f64) -> G2Verdict {
    if figures.p95 <= budget {
        G2Verdict::Met
    } else if figures.median > budget {
        G2Verdict::Failed("the median command is over the budget")
    } else if figures.over > G2_STALLS {
        G2Verdict::Failed("more commands are over the budget than a runner's stalls explain")
    } else if missed_before + 1 >= G2_MEASUREMENTS {
        G2Verdict::Failed("the p95 is over the budget in every measurement")
    } else {
        G2Verdict::Retake
    }
}

/// Writes `lines` to the process's own stderr in one write. The test harness captures `eprintln!` and drops it when the
/// test passes; it does not capture this, so the lines show in the log of a run that passes too. On GitHub Actions the
/// runner reads a step's stderr for workflow commands as it reads its stdout, so a line that begins `::warning` there
/// becomes an annotation of the job.
fn past_capture(lines: &[String]) {
    use std::io::Write;
    let _ = std::io::stderr().write_all((lines.join("\n") + "\n").as_bytes());
}

/// What makes a line written [`past_capture`] a warning annotation of the job on GitHub Actions; nothing elsewhere.
fn g2_warning() -> &'static str {
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        "::warning title=G2 latency::"
    } else {
        ""
    }
}

/// How long tasks on this machine have waited since it started, in µs: the `some` totals of Linux's /proc/pressure/io
/// and /proc/pressure/cpu, which count every process. `None` where there are none (another system, a kernel built
/// without them).
#[derive(Clone, Copy)]
struct Pressure {
    io: u64,
    cpu: u64,
}

impl Pressure {
    fn now() -> Option<Pressure> {
        let total = |of: &str| {
            std::fs::read_to_string(format!("/proc/pressure/{of}"))
                .ok()?
                .lines()
                .find_map(|l| l.strip_prefix("some "))?
                .split_whitespace()
                .find_map(|f| f.strip_prefix("total="))?
                .parse::<u64>()
                .ok()
        };
        Some(Pressure {
            io: total("io")?,
            cpu: total("cpu")?,
        })
    }

    /// The waits from `earlier` to this.
    fn since(self, earlier: Pressure) -> Waited {
        Waited {
            io_ms: self.io.saturating_sub(earlier.io) as f64 / 1000.0,
            cpu_ms: self.cpu.saturating_sub(earlier.cpu) as f64 / 1000.0,
        }
    }
}

/// How long some task on this machine waited for I/O, and for a CPU, over a stretch of time ([`Pressure`]).
#[derive(Clone, Copy)]
struct Waited {
    io_ms: f64,
    cpu_ms: f64,
}

/// When this process's gateway sockets wrote and read a frame, taken from the websocket library's own trace lines:
/// tungstenite logs one as it writes a frame and one as it has read one. Only the time is kept, and which of the two it
/// was, told by the line's fixed first words: the frame in the line is never formatted. Other log lines are ignored.
///
/// It is the process's logger, at trace level, so it sees every client of the process: G2 runs alone (its own cargo
/// call in the workflow), and then the frames are its one client's. A library that words these lines differently leaves
/// this empty; the G2 test says so in the run's log the first time it measures.
struct SocketTap {
    /// Each frame's time, and whether it was read (not written).
    frames: std::sync::Mutex<Vec<(std::time::Instant, bool)>>,
}

/// The most frames [`SocketTap`] holds between two [`SocketTap::take`]s.
const SOCKET_TAP_HOLDS: usize = 65_536;

static SOCKET_TAP: SocketTap = SocketTap {
    frames: std::sync::Mutex::new(Vec::new()),
};

impl SocketTap {
    /// Starts the tap, unless this process already has a logger.
    fn start() {
        if log::set_logger(&SOCKET_TAP).is_ok() {
            log::set_max_level(log::LevelFilter::Trace);
        }
    }

    /// The frames since the last call, oldest first.
    fn take(&self) -> Vec<(std::time::Instant, bool)> {
        std::mem::take(&mut *self.frames.lock().unwrap())
    }
}

impl log::Log for SocketTap {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.target() == "tungstenite::protocol::frame"
    }

    fn log(&self, r: &log::Record<'_>) {
        /// Takes the line's first fixed words and stops the formatting there, before the frame.
        struct FirstWords(Option<bool>);
        impl std::fmt::Write for FirstWords {
            fn write_str(&mut self, words: &str) -> std::fmt::Result {
                self.0 = match words {
                    w if w.starts_with("writing frame") => Some(false),
                    w if w.starts_with("received frame") => Some(true),
                    _ => None,
                };
                Err(std::fmt::Error)
            }
        }
        if !self.enabled(r.metadata()) {
            return;
        }
        let mut first = FirstWords(None);
        let _ = std::fmt::write(&mut first, *r.args());
        if let Some(read) = first.0 {
            let mut frames = self.frames.lock().unwrap();
            if frames.len() < SOCKET_TAP_HOLDS {
                frames.push((std::time::Instant::now(), read));
            }
        }
    }

    fn flush(&self) {}
}

/// One timed command of a G2 measurement.
struct G2Command {
    /// When it was sent, from the measurement's start.
    sent: Duration,
    /// From the send to its first answer, in ms: the sample.
    ms: f64,
    /// What this machine's tasks waited for in that time.
    waited: Option<Waited>,
    /// When the client's socket wrote a frame in that time, in ms from the send ([`SocketTap`]). One of them is the
    /// command.
    wrote: Vec<f64>,
    /// When it read one. The instance's 202 is the one right after the command, and the answer is the last.
    read: Vec<f64>,
}

/// One G2 measurement ([`g2_measure`]).
struct G2Measurement {
    /// The connection's socket round trip, in ms.
    rtt: f64,
    /// The wall clock at the first command's send: the host's lines carry wall-clock times.
    began: SystemTime,
    /// The commands in the order taken.
    commands: Vec<G2Command>,
    /// From the first command's send to the last one's first answer.
    took: Duration,
    /// What this machine's tasks waited for over `took`.
    waited: Option<Waited>,
}

/// One G2 measurement on `client`. The RTT is this connection's socket round trip: the client keeps no heartbeat ping
/// (the web's `pingMs`), so it is the median of ten socket reads of the installation on the same connection. Then
/// [`G2_RUNS`] `/remind` runs, one after the other and numbered from `first`, each timed from the send (the picker's Enter
/// calls `run_command`) to the moment its private row first shows the Bot's answer (no longer the pending copy). The
/// machine's waits are read before a send and after its answer, outside the timed stretch, and the socket's frames are
/// sorted into the commands afterwards.
async fn g2_measure(
    client: &Client,
    here: Conversation,
    community: CommunityId,
    first: usize,
) -> G2Measurement {
    let mut rtts = Vec::new();
    for _ in 0..10 {
        let t = std::time::Instant::now();
        client
            .bot_admin()
            .refresh_installation(community)
            .await
            .unwrap()
            .unwrap();
        rtts.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    rtts.sort_by(f64::total_cmp);
    let rtt = rtts[rtts.len() / 2];

    let pending = format!("{:?}", Text::Pending("remind".into()));
    let (began, began_at, pressure) = (
        SystemTime::now(),
        std::time::Instant::now(),
        Pressure::now(),
    );
    let mut commands = Vec::with_capacity(G2_RUNS);
    let mut starts = Vec::with_capacity(G2_RUNS);
    // The frames from before the measurement are not its own.
    SOCKET_TAP.take();
    for run in first..first + G2_RUNS {
        let mut rx = client.state();
        rx.borrow_and_update();
        let before = Pressure::now();
        let start = std::time::Instant::now();
        starts.push(start);
        let row = run_bot(
            client,
            here,
            community,
            &format!("/remind when:10m text:\"G2 probe {run}\""),
        );
        let first_answer = loop {
            let answered =
                rx.borrow_and_update().bot.results(&here).iter().any(|r| {
                    r.id == row && (r.status != ResultStatus::Pending || r.text != pending)
                });
            if answered {
                break start.elapsed();
            }
            tokio::time::timeout(Duration::from_secs(90), rx.changed())
                .await
                .expect("an answer within 90 s")
                .unwrap();
        };
        commands.push(G2Command {
            sent: start.duration_since(began_at),
            ms: first_answer.as_secs_f64() * 1000.0,
            waited: before.zip(Pressure::now()).map(|(b, a)| a.since(b)),
            wrote: Vec::new(),
            read: Vec::new(),
        });
        let r = settled(client, here, row, Duration::from_secs(90)).await;
        // A refusal here can be the Bot's reminder quota, should it drop under what this test leaves ([`G2_MEASUREMENTS`]).
        assert_eq!(r.status, ResultStatus::Success, "{r:?}");
    }
    for (at, read) in SOCKET_TAP.take() {
        // The command that was running at `at`, if one was: the last one sent by then, until its first answer.
        let Some(i) = starts.iter().rposition(|start| *start <= at) else {
            continue;
        };
        let after = at.duration_since(starts[i]).as_secs_f64() * 1000.0;
        if after <= commands[i].ms {
            let command = &mut commands[i];
            if read {
                &mut command.read
            } else {
                &mut command.wrote
            }
            .push(after);
        }
    }
    let last = commands.last().expect("G2_RUNS commands");
    G2Measurement {
        rtt,
        began,
        took: last.sent + Duration::from_secs_f64(last.ms / 1000.0),
        waited: pressure.zip(Pressure::now()).map(|(b, a)| a.since(b)),
        commands,
    }
}

/// The most of the host's lines [`g2_explain`] repeats.
const G2_LINES_SHOWN: usize = 60;
/// The most frame times it gives for one command, written or read.
const G2_FRAMES_SHOWN: usize = 24;

/// What measurement `number`, which missed `budget`, says of itself for the run's log: each command over the budget with
/// when it ran, the frames on the client's socket and what the machine waited for meanwhile, then each line the instance
/// and its Bot logged during the measurement (`said`), placed by the line's own time. Durations and the fixed names of
/// stages only ([`HostLine`], [`SocketTap`]): never an id, a name or content.
///
/// What the test host can time of a command is what its own process sees: Enter, the frames on the client's socket and
/// the row. The command is one of the frames written (the client seals it first), the instance's 202 is the frame read
/// right after it (sent once the Bot's connection has the command), and the answer is the last frame read. The frames do
/// not say which they are: the Bot's hint and the client's reads of the catalog after it (at most four a second) are
/// among them, so the commands with one frame written are given to compare with. That splits the client's share and the
/// instance's accept from the rest. The rest is one leg: the instance and the Bot log a command only when it waits or
/// fails, so nothing says when the Bot got the command or when it answered. That leg is read by what stands beside it:
/// - a helper wait or a rate-limit wait logged during the command is time in the Bot (`interactive`: the command waited
///   behind other work; `background`: other work waited that long behind a helper call, this command's if no other ran);
/// - a wait for I/O as long as the overrun is a stalled disk: for a `/remind` the Bot's helper commits to disk twice. The
///   waits count every process on the machine, so they say that a disk stalled, not whose write it held;
/// - a wait for a CPU as long as the overrun is a starved machine, on any leg;
/// - none of these leaves a wait in the path itself, which is what a regression looks like.
fn g2_explain(number: usize, m: &G2Measurement, budget: f64, said: &[HostLine]) -> Vec<String> {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let waits = |w: Option<Waited>| {
        w.map(|w| {
            format!(
                "; in that time some process on this machine waited {:.0} ms for I/O and {:.0} ms for a CPU",
                w.io_ms, w.cpu_ms
            )
        })
        .unwrap_or_default()
    };
    let slow: Vec<(usize, &G2Command)> = m
        .commands
        .iter()
        .enumerate()
        .filter(|(_, c)| c.ms > budget)
        .collect();
    let frames = |verb: &str, at: &[f64]| {
        let mut shown: Vec<String> = at
            .iter()
            .take(G2_FRAMES_SHOWN)
            .map(|t| format!("{t:.0}"))
            .collect();
        if at.len() > G2_FRAMES_SHOWN {
            shown.push(format!("{} more", at.len() - G2_FRAMES_SHOWN));
        }
        match shown.split_last() {
            None => format!("none {verb}"),
            Some((only, [])) => format!("{verb} at {only}"),
            Some((last, rest)) => format!("{verb} at {} and {last}", rest.join(", ")),
        }
    };
    let mut out = Vec::new();
    for (i, c) in &slow {
        out.push(format!(
            "G2 measurement {number}: command {} of {G2_RUNS} took {:.0} ms from Enter to its first answer, from {:.0} to \
             {:.0} ms of the measurement; frames on the client's socket, in ms from Enter: {}, {}{}",
            i + 1,
            c.ms,
            ms(c.sent),
            ms(c.sent) + c.ms,
            frames("written", &c.wrote),
            frames("read", &c.read),
            waits(c.waited)
        ));
    }
    // The commands whose one frame written can only be the command itself.
    let median = |mut of: Vec<f64>| {
        of.sort_by(f64::total_cmp);
        of.get(of.len() / 2).copied()
    };
    let alone: Vec<&G2Command> = m.commands.iter().filter(|c| c.wrote.len() == 1).collect();
    let written = median(alone.iter().map(|c| c.wrote[0]).collect());
    let accepted = median(
        alone
            .iter()
            .filter_map(|c| {
                c.read
                    .iter()
                    .find(|r| **r >= c.wrote[0])
                    .map(|r| r - c.wrote[0])
            })
            .collect(),
    );
    out.push(match (written, accepted) {
        (Some(written), Some(accepted)) => format!(
            "G2 measurement {number}: to compare, the {} commands with one frame written wrote it {written:.0} ms after \
             Enter and read the next frame {accepted:.1} ms later (medians)",
            alone.len()
        ),
        _ if m.commands.iter().all(|c| c.wrote.is_empty() && c.read.is_empty()) => format!(
            "G2 measurement {number}: no frame of the client's socket was seen: the websocket library's trace lines did \
             not reach this test's SocketTap"
        ),
        _ => format!("G2 measurement {number}: no command has one frame written to compare with"),
    });
    out.push(format!(
        "G2 measurement {number}: its {G2_RUNS} commands took {:.0} ms in all{}",
        ms(m.took),
        waits(m.waited)
    ));
    out.push(format!(
        "G2 measurement {number}: the instance and its Bot logged {} in that time{}",
        match said.len() {
            0 => "nothing".to_owned(),
            1 => "1 line".to_owned(),
            n => format!("{n} lines"),
        },
        if said.is_empty() { "" } else { ":" }
    ));
    for line in said.iter().take(G2_LINES_SHOWN) {
        let at = line.at.duration_since(m.began).map(ms).unwrap_or(0.0);
        let what = match (line.level, line.message) {
            (Some(level), Some(message)) => format!("{level} {message}"),
            (Some(level), None) => format!(
                "{level} with a message the test host does not list (testing/host/bot.rs NAMED_LINES)"
            ),
            (None, Some(message)) => message.to_owned(),
            (None, None) => "a line that is not a log record".to_owned(),
        };
        let mut text = format!("G2 measurement {number}:   at {at:.0} ms: {what}");
        if let Some(priority) = line.priority {
            text += &format!(", priority {priority}");
        }
        if let Some(waited) = line.waited_ms {
            text += &format!(", {waited} ms");
        }
        if let Some((i, _)) = slow
            .iter()
            .find(|(_, c)| at >= ms(c.sent) && at <= ms(c.sent) + c.ms)
        {
            text += &format!(", during command {}", i + 1);
        }
        out.push(text);
    }
    if said.len() > G2_LINES_SHOWN {
        out.push(format!(
            "G2 measurement {number}:   and {} more",
            said.len() - G2_LINES_SHOWN
        ));
    }
    out.push(format!(
        "G2 measurement {number}: of the frames, the command is one of those written, the instance's 202 is read right \
         after it and the answer is the last one read; the others are the Bot's hint and the client's reads of the catalog \
         after it. From the 202 to the answer is one leg: nothing the test host reads says when the Bot got a command or \
         when it answered"
    ));
    out
}

/// e2e/web/bot-commands.spec.ts "Enter to first answer is within RTT + 100 ms at p95", measured so that a shared runner's
/// stalls do not decide it: [`G2_RUNS`] `/remind` runs a measurement ([`g2_measure`]), and a narrow tail miss measured
/// once more ([`g2_verdict`]).
///
/// What fails it: a wait that most commands meet (150 ms added to every command puts the median over the budget); a wait
/// that six or more of a measurement's 48 meet (150 ms added to every eighth command), also when only the first
/// measurement would have met it; and a wait that three or more of 48 meet both times (150 ms added to every sixteenth
/// command). What it leaves out by design: the first sealed command after the Bot is enabled (the warm-up below, which
/// only has to be answered); two slow commands of 48, which is what "at p95" allows; and three to five slow commands that
/// are gone when measured again, which is what a runner's stalls look like. That last miss is a warning in the run's log
/// and explains itself there ([`g2_explain`]).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
async fn enter_to_first_answer_is_within_rtt_plus_100ms_at_p95() {
    SocketTap::start();
    let (host, pa, _pb, c) = two_people_with_bot("t28-g2").await;
    let a = start(&pa).await;
    let channel = general(&a, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    let community = CommunityId(c);
    enable_bot(&a, c, cap::REMINDERS).await;
    let here = Conversation {
        channel,
        thread: None,
    };
    // A warm-up run, not measured: the first sealed command sets up what later ones reuse, as the spec's first list
    // opening does.
    let row = run_bot(&a, here, community, "/remind when:10m text:warm");
    settled(&a, here, row, Duration::from_secs(90)).await;

    let mut missed: Vec<String> = Vec::new();
    loop {
        let number = missed.len() + 1;
        let m = g2_measure(&a, here, community, missed.len() * G2_RUNS).await;
        let budget = m.rtt + G2_HEADROOM_MS;
        let samples: Vec<f64> = m.commands.iter().map(|c| c.ms).collect();
        let figures = g2_figures(&samples, budget);
        let shown: Vec<String> = samples.iter().map(|s| format!("{s:.0}")).collect();
        let line = format!(
            "p95 {:.1} ms, median {:.1} ms, rtt {:.1} ms, {} of {G2_RUNS} over rtt + {G2_HEADROOM_MS} ms, samples {}",
            figures.p95,
            figures.median,
            m.rtt,
            figures.over,
            shown.join(" ")
        );
        let verdict = g2_verdict(missed.len(), &figures, budget);
        if number == 1 && m.commands.iter().all(|c| c.wrote.is_empty()) {
            // Not a failure: the budget is measured without them. Said in every run until it is mended, because the
            // next miss would explain itself without its frames.
            past_capture(&[format!(
                "{}G2: no frame of the client's socket was seen in {G2_RUNS} commands: tests/bot.rs SocketTap reads the \
                 websocket library's trace lines, which may be worded differently now",
                g2_warning()
            )]);
        }
        if verdict == G2Verdict::Met {
            eprintln!("G2 {line}");
            break;
        }
        // The host's lines are read by a thread of this process: it gets a moment for the last ones of the measurement.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let said = host.bot_host_lines(m.began, m.began + m.took);
        let (annotation, then) = match verdict {
            G2Verdict::Retake => (g2_warning(), "is taken again"),
            _ => ("", "fails the test"),
        };
        let mut lines = vec![format!(
            "{annotation}G2: measurement {number} of {G2_MEASUREMENTS} missed the budget and {then} (the lines after this \
             one say what is known of each slow command): {line}"
        )];
        lines.extend(g2_explain(number, &m, budget, &said));
        past_capture(&lines);
        missed.push(line);
        if let G2Verdict::Failed(why) = verdict {
            panic!("G2: {why}: {}", missed.join("; "));
        }
    }
    a.stop();
}

/// Flakes review I3.1, in its own numbers: a missed G2 measurement is taken again only when it missed narrowly. Two slow
/// commands of 48 are within "at p95"; three to five earn one more measurement; six or more fail at once, as a median
/// over the budget does; and a second miss fails whatever its size.
#[test]
fn a_g2_measurement_is_taken_again_only_after_a_narrow_miss() {
    let budget = 100.5;
    let verdict = |missed_before, slow: usize| {
        let samples: Vec<f64> = (0..48)
            .map(|i| if i < slow { 300.0 } else { 30.0 })
            .collect();
        g2_verdict(missed_before, &g2_figures(&samples, budget), budget)
    };
    for slow in 0..=2 {
        assert_eq!(verdict(0, slow), G2Verdict::Met, "{slow} slow");
        assert_eq!(verdict(1, slow), G2Verdict::Met, "{slow} slow, taken again");
    }
    for slow in 3..=5 {
        assert_eq!(verdict(0, slow), G2Verdict::Retake, "{slow} slow");
        assert!(
            matches!(verdict(1, slow), G2Verdict::Failed(_)),
            "{slow} slow, taken again"
        );
    }
    for slow in 6..=48 {
        assert!(
            matches!(verdict(0, slow), G2Verdict::Failed(_)),
            "{slow} slow"
        );
    }
    // The median is the 25th of 48 sorted: from 24 slow commands on it is over the budget, and that is the reason given.
    assert_eq!(
        verdict(0, 23),
        G2Verdict::Failed("more commands are over the budget than a runner's stalls explain")
    );
    assert_eq!(
        verdict(0, 24),
        G2Verdict::Failed("the median command is over the budget")
    );
}

/// The socket tap keeps a time for each frame the websocket library says it wrote or read, and never formats the frame.
#[test]
fn the_socket_tap_times_a_frame_and_never_formats_it() {
    struct Frame;
    impl std::fmt::Display for Frame {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            panic!("the frame was formatted");
        }
    }
    let tap = SocketTap {
        frames: std::sync::Mutex::new(Vec::new()),
    };
    let say = |target: &str, args: std::fmt::Arguments<'_>| {
        let record = log::Record::builder()
            .target(target)
            .level(log::Level::Trace)
            .args(args)
            .build();
        log::Log::log(&tap, &record);
    };
    say(
        "tungstenite::protocol::frame",
        format_args!("writing frame {Frame}"),
    );
    say(
        "tungstenite::protocol::frame",
        format_args!("received frame {Frame}"),
    );
    say(
        "tungstenite::protocol::frame",
        format_args!("no frame received"),
    );
    // Another module's line is not looked at, whatever it says.
    say(
        "tungstenite::protocol",
        format_args!("received frame {Frame}"),
    );
    let read: Vec<bool> = tap.take().into_iter().map(|(_, read)| read).collect();
    assert_eq!(read, [false, true]);
}

/// Flakes review I3.2: a missed measurement says when each slow command ran, its legs, and what the instance and its Bot
/// logged meanwhile, in durations and fixed stage names. Nothing else of a host line is repeated: not an id, a name, an address
/// or a message the test host does not list.
#[test]
fn a_missed_g2_measurement_explains_itself_without_repeating_a_host_line() {
    // 2027-01-15T08:00:00Z.
    let began = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let command = |sent_ms: u64, ms: f64| G2Command {
        sent: Duration::from_millis(sent_ms),
        ms,
        waited: Some(Waited {
            io_ms: 180.4,
            cpu_ms: 2.0,
        }),
        // The command and its 202, then the answer.
        wrote: vec![24.6],
        read: vec![25.1, ms - 1.0],
    };
    let m = G2Measurement {
        rtt: 0.5,
        began,
        commands: vec![
            command(0, 30.0),
            // The Bot's hint and two reads of the catalog fell into the slow one.
            G2Command {
                wrote: vec![24.2, 169.0, 169.4],
                read: vec![25.0, 168.8, 169.3, 170.1, 276.0],
                ..command(40, 277.0)
            },
            command(330, 31.0),
        ],
        took: Duration::from_millis(361),
        waited: None,
    };
    let said: Vec<HostLine> = [
        // The Bot's wait line, timed as a machine east of UTC writes it: 250 ms into the measurement.
        r#"{"time":"2027-01-15T09:00:00.25+01:00","level":"INFO","msg":"bot helper gate wait","priority":"background","duration_ms":66}"#,
        r#"{"time":"2027-01-15T08:00:00.3Z","level":"INFO","msg":"bot rate limiter wait","class":"read","route":"/v1/groups/{group}/messages","priority":1,"wait_ms":125}"#,
        r#"{"time":"2027-01-15T08:00:00.34Z","level":"WARN","msg":"bot runtime status report deferred","installation_id":"7d2a22deae759fec4680833183f56a9c"}"#,
        r#"{"time":"2027-01-15T08:00:00.35Z","level":"WARN","msg":"ada said hello in midgard","err":"read tcp 127.0.0.1:32891"}"#,
        "panic: runtime error in /home/ada/secret.go",
    ]
    .iter()
    .map(|line| HostLine::read(line, began + Duration::from_millis(360)))
    .collect();
    let text = g2_explain(1, &m, 100.5, &said).join("\n") + "\n";
    for expected in [
        "command 2 of 48 took 277 ms from Enter to its first answer, from 40 to 317 ms of the measurement; frames on the \
         client's socket, in ms from Enter: written at 24, 169 and 169, read at 25, 169, 169, 170 and 276; in that time \
         some process on this machine waited 180 ms for I/O and 2 ms for a CPU\n",
        "to compare, the 2 commands with one frame written wrote it 25 ms after Enter and read the next frame 0.5 ms later \
         (medians)\n",
        "its 48 commands took 361 ms in all\n",
        "logged 5 lines in that time:\n",
        "at 250 ms: INFO bot helper gate wait, priority background, 66 ms, during command 2\n",
        "at 300 ms: INFO bot rate limiter wait, priority interactive, 125 ms, during command 2\n",
        "at 340 ms: WARN bot runtime status report deferred\n",
        "at 350 ms: WARN with a message the test host does not list (testing/host/bot.rs NAMED_LINES)\n",
        "at 360 ms: a line that is not a log record\n",
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    for kept_out in [
        "command 1 of",
        "command 3 of",
        "7d2a22",
        "installation",
        "ada",
        "hello",
        "midgard",
        "127.0.0.1",
        "32891",
        "panic",
        "secret",
        "tcp",
        "class",
        "groups",
    ] {
        assert!(!text.contains(kept_out), "{kept_out:?} in:\n{text}");
    }
}

/// e2e/web/bot-runtime.spec.ts "literal music command text never executes through the native runtime": with the Music
/// capability on and a member in the channel, `//music` and `//play northern lights` post their text literally; the Bot
/// runs neither (no Bot post on either device, no private row).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
async fn literal_music_command_text_never_executes() {
    let (_host, pa, pb, c) = two_people_with_bot("t28-literal").await;
    let a = start(&pa).await;
    let channel = general(&a, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    enable_bot(&a, c, cap::MUSIC).await;
    let b = start(&pb).await;
    general(&b, c).await;
    b.open_channel(channel)
        .await
        .unwrap()
        .expect("b joins general");
    let here = Conversation {
        channel,
        thread: None,
    };
    let community = Some(CommunityId(c));
    for draft in ["//music", "//play northern lights"] {
        let RunOutcome::Post(text) = a.bot().run(here, community, draft) else {
            panic!("{draft} posts its text");
        };
        assert_eq!(text, &draft[1..]);
        a.send_text(channel, text).await.unwrap().expect("queued");
    }
    let want = vec!["/music".to_owned(), "/play northern lights".to_owned()];
    wait_for(&b, Duration::from_secs(30), "b to see both literals", |s| {
        bodies(s, channel) == want
    })
    .await;
    // Long enough for a Bot that had taken either as a command to answer in the channel.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for (who, client) in [("a", &a), ("b", &b)] {
        let s = client.state().borrow().clone();
        let items = &s.timelines[&channel].items;
        assert!(
            items.iter().all(|i| !i.bot),
            "{who}: no Bot post: {:?}",
            bodies(&s, channel)
        );
        assert_eq!(bodies(&s, channel), want, "{who}");
        assert!(s.bot.private_results.is_empty(), "{who}: no private row");
    }
    a.stop();
    b.stop();
}

/// e2e/web/slash-commands.spec.ts "reminders sync across devices and remain due after Bot restart and reload": a
/// reminder set on one device is listed on the account's second device; across a Bot restart, and with the first device
/// gone, it falls due; the first device restarted lists it due; dismissed on the second, the first no longer lists it.
/// With the Bot stopped, a restarted device holds no answer of the sealed command and runs nothing again (the reminder
/// lives in the Bot alone).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
async fn reminders_sync_across_devices_and_stay_due_after_a_bot_restart() {
    use dilla_client::testing::host::bot::wait_for_catalog;
    use dilla_client::testing::host::second_device;
    let (host, mut pa, _pb, c) = two_people_with_bot("t28-remind2").await;
    let a = start(&pa).await;
    let channel = general(&a, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    let community = CommunityId(c);
    enable_bot(&a, c, cap::REMINDERS).await;
    let here = Conversation {
        channel,
        thread: None,
    };
    let text = format!("cross-device reminder {}", std::process::id());
    let row = run_bot(
        &a,
        here,
        community,
        &format!("/remind when:1m text:\"{text}\""),
    );
    let answer = settled(&a, here, row, Duration::from_secs(90)).await;
    assert_eq!(answer.status, ResultStatus::Success, "{answer:?}");
    assert!(
        answer.text.starts_with("Saved. I’ll remind you ")
            && answer.text.ends_with(&format!(": {text}")),
        "{answer:?}"
    );

    let (a2, root2) = second_device(&host, &mut pa, "t28-remind2").await;
    wait_for_catalog(&a2, c, Duration::from_secs(90)).await;
    let listed = a2.utilities().refresh_reminders(community).await.unwrap();
    assert!(
        listed.iter().any(|r| r.text == text),
        "the second device lists it: {listed:?}"
    );

    let host = tokio::task::spawn_blocking(move || {
        host.restart_bot();
        host
    })
    .await
    .unwrap();
    a.stop();

    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    let due = loop {
        let all = a2
            .utilities()
            .refresh_reminders(community)
            .await
            .unwrap_or_default();
        if let Some(r) = all
            .iter()
            .find(|r| r.text == text && r.state == ReminderStatus::Due)
        {
            break r.clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the reminder never fell due: {all:?}"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    };

    let a = start(&pa).await;
    wait_for_catalog(&a, c, Duration::from_secs(90)).await;
    let first = a.utilities().refresh_reminders(community).await.unwrap();
    assert!(
        first
            .iter()
            .any(|r| r.text == text && r.state == ReminderStatus::Due),
        "the restarted first device lists it due: {first:?}"
    );
    a2.utilities()
        .settle_reminder(community, due.id, true)
        .await
        .unwrap();
    let first = a.utilities().refresh_reminders(community).await.unwrap();
    assert!(
        first.iter().all(|r| r.text != text),
        "dismissed on the second device, gone on the first: {first:?}"
    );

    // With the Bot stopped, a restarted device holds no answer of the sealed command and runs nothing again.
    let host = tokio::task::spawn_blocking(move || {
        host.stop_bot();
        host
    })
    .await
    .unwrap();
    a.stop();
    let a = start(&pa).await;
    wait_for(&a, Duration::from_secs(30), "a to sync again", |s| {
        s.channel(channel).is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let s = a.state().borrow().clone();
    assert!(
        s.bot.private_results.is_empty(),
        "no answer is kept across a restart"
    );
    assert!(
        bodies(&s, channel).is_empty(),
        "nothing of the command reached the channel"
    );
    a.stop();
    a2.stop();
    drop(host);
    let _ = std::fs::remove_dir_all(root2);
}

/// Whether `user` holds `role` in `community`, as `client` lists the members.
fn holds(
    s: &AppState,
    community: CommunityId,
    user: dilla_client::state::UserId,
    role: [u8; 16],
) -> bool {
    s.members
        .get(&community)
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .is_some_and(|m| m.role_ids.contains(&role))
}

/// e2e/web/bot-runtime.spec.ts "a human publishes a bot-authored self-service role panel and its reaction grant keeps
/// its own source": ada approves Readers for self service, marks #general a Bot channel and has the Bot post a panel there
/// (sealed operation 31, then `register_role_panel`). bjorn sees the Bot's post and reacts 👍: his confirmed reaction is
/// applied (`apply_role_panel_reaction`) and he holds Readers. He also picks Readers himself; taking the reaction back
/// leaves the role (its self-service grant is a source of its own), and dropping the self-service pick then takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
async fn a_bot_authored_role_panel_reaction_grant_keeps_its_own_source() {
    use dilla_client::features::role_panels::PanelOption;
    let (_host, pa, pb, c) = two_people_with_bot("t28-panel").await;
    let community = CommunityId(c);
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens general");
    b.open_channel(channel)
        .await
        .unwrap()
        .expect("b opens general");
    enable_bot(&a, c, cap::ROLES).await;

    let roles = a.roles();
    let readers = roles
        .create_role(community, "Readers", 0, true, false, 0)
        .await
        .expect("ada makes Readers");
    roles
        .configure_self_roles(community, &[readers])
        .await
        .expect("Readers is a self-service role");
    a.bot_admin()
        .mark_bot_channel(community, channel)
        .await
        .unwrap()
        .expect("general is a Bot channel");

    let options = [PanelOption {
        emoji: "👍".into(),
        role: readers,
        name: "Readers".into(),
    }];
    let panels = a.role_panels();
    let request = dilla_client::features::bot_admin::new_request_id();
    panels
        .publish(community, channel, &options, request)
        .await
        .expect("the Bot posts and the panel is registered");

    let s = wait_for(
        &b,
        Duration::from_secs(60),
        "the Bot's panel at bjorn",
        |s| {
            s.timelines.get(&channel).is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.bot && i.body.contains("👍 Readers") && i.seq.is_some())
            })
        },
    )
    .await;
    let panel = s.timelines[&channel]
        .items
        .iter()
        .find(|i| i.bot && i.body.contains("👍 Readers"))
        .unwrap();
    assert!(
        panel
            .body
            .contains("React with the matching emoji to choose a role:"),
        "{}",
        panel.body
    );
    let panel_msg = panel.msg_id.expect("the panel has a message id");
    let bjorn = s.account.user_id.unwrap();

    // The reaction grants Readers.
    b.reactions()
        .react(channel, panel_msg, "👍", true)
        .await
        .unwrap()
        .expect("bjorn reacts");
    wait_for(&b, Duration::from_secs(60), "the panel's grant", |s| {
        holds(s, community, bjorn, readers)
    })
    .await;

    // His own self-service pick is a second source.
    b.roles()
        .select_self_role(
            community,
            readers,
            true,
            dilla_client::features::roles::request_id(),
        )
        .await
        .expect("bjorn picks Readers");
    b.reactions()
        .react(channel, panel_msg, "👍", false)
        .await
        .unwrap()
        .expect("bjorn takes the reaction back");
    wait_for(&b, Duration::from_secs(30), "the reaction gone", |s| {
        s.timelines.get(&channel).is_some_and(|t| {
            t.items
                .iter()
                .find(|i| i.msg_id == Some(panel_msg))
                .is_some_and(|i| !i.reactions.iter().any(|r| r.mine))
        })
    })
    .await;
    // The removal is applied (or refused) within its retries; the role stays either way.
    tokio::time::sleep(Duration::from_secs(3)).await;
    b.members()
        .reload(community)
        .await
        .expect("bjorn reads the members");
    assert!(
        holds(&b.state().borrow(), community, bjorn, readers),
        "the self-service pick keeps Readers"
    );
    let picked = b.roles().load_self_roles(community).await.unwrap();
    assert!(picked.iter().any(|r| r.id == readers && r.self_selected));

    // Dropping the pick takes it: the panel's grant went with the reaction.
    b.roles()
        .select_self_role(
            community,
            readers,
            false,
            dilla_client::features::roles::request_id(),
        )
        .await
        .expect("bjorn drops Readers");
    wait_for(&b, Duration::from_secs(30), "Readers gone", |s| {
        !holds(s, community, bjorn, readers)
    })
    .await;
    a.stop();
    b.stop();
}
