//! `m0-peer rounds`: pushes for a phone that `m0-peer seed-host` made, one after another. In three rounds of four the desktop changes
//! the members of the large channel, writes a few messages there and one that names the phone's person. In every fourth
//! somebody writes to the phone directly.
//!
//! The command behind `--` is a phone's part, `m0-wake` in a container or not: each push starts it once more, as iOS starts an
//! extension, with the push on its stdin. Before that the phone's session is made one the server never gave, so each has to be
//! renewed. With `--app <ms>` the app holds the store when the push arrives, for up to so long.
//!
//! One JSON line on stdout for each round, and one for all of them at the end. No line holds a name, an id or a text.

use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::state::{ChannelId, CommunityId, UserId};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use crate::device::{called, online};
use crate::seed_host::{Someone, hex, joined, open, random, settled, until_sent};
use crate::{code, read_json};

const USAGE: &str = "usage: m0-peer rounds --world <file> --phone <dir> --n <rounds> --membership <changes> [--app <ms>] -- <command>";
/// The longest a wake or an app may take, containers and all.
const LIMIT: Duration = Duration::from_secs(120);
/// Changes of the members that are made at once.
const TOGETHER: usize = 5;

struct Options<'a> {
    world: &'a Path,
    phone: &'a str,
    n: usize,
    membership: usize,
    app: Option<u64>,
    command: &'a [&'a str],
}

fn options<'a>(args: &'a [&'a str]) -> Option<Options<'a>> {
    let end = args.iter().position(|a| *a == "--")?;
    let value = |name: &str| {
        let at = args[..end].iter().position(|a| *a == name)?;
        args[..end].get(at + 1).copied()
    };
    Some(Options {
        world: Path::new(value("--world")?),
        phone: value("--phone")?,
        n: value("--n")?.parse().ok()?,
        membership: value("--membership")?.parse().ok()?,
        app: match value("--app") {
            Some(ms) => Some(ms.parse().ok()?),
            None => None,
        },
        command: Some(&args[end + 1..]).filter(|c| !c.is_empty())?,
    })
}

/// Exit: 0 every round was run, whatever the wakes said; 1 a code on stderr; 2 usage.
pub async fn main(args: &[&str]) -> ExitCode {
    let Some(options) = options(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match rounds(&options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => {
            eprintln!("{code}");
            ExitCode::FAILURE
        }
    }
}

async fn rounds(options: &Options<'_>) -> Result<(), String> {
    let server = read_json(options.world)?["public"]
        .as_str()
        .ok_or("E_FILE")?
        .to_owned();
    let folder = options.world.parent().ok_or("E_FILE")?;
    let left = read_json(&folder.join("people.json"))?;
    let id = |v: &Value| serde_json::from_value::<[u8; 16]>(v.clone()).map_err(|_| "E_FILE");
    let phone = UserId(id(&left["phone"])?);
    let (community, big) = (
        CommunityId(id(&left["community"])?),
        ChannelId(id(&left["big"])?),
    );
    let members = left["members"].as_array().ok_or("E_FILE")?;
    let members = members.iter().map(|m| id(m).map(UserId));
    let mut members: Vec<UserId> = members.collect::<Result<_, _>>()?;

    let people = folder.join("people");
    let desktop = Someone::read(&people, &left["desktop"])?;
    let friend = Someone::read(&people, &left["friend"])?;
    let desk = desktop.start(&server).await?;
    online(&desk).await?;
    let group = open(&desk, big).await?.group_id;
    let writer = friend.start(&server).await?;
    online(&writer).await?;
    // They stay in the channel, and write there too: a wake stores what others wrote before the mention.
    members.retain(|m| *m != friend.user);
    allow(&desk, community, big, friend.user, true).await?;
    open(&writer, big).await?;
    let dm = called!(writer.dms().open_dm(phone))?;
    called!(writer.dms().open(dm))?;
    // Either may be asked to commit, and has two seconds for it. Building screens nobody looks at took longer than that.
    let _quiet = (desk.hold_publisher(), writer.hold_publisher());

    // Who is out of the channel now. Each round lets the ones of the last round in again and puts as many others out.
    let mut out: Vec<UserId> = Vec::new();
    let (mut next, mut reports, mut sent) = (0, Vec::new(), Vec::new());
    for round in 0..options.n {
        let began = Instant::now();
        let mut line = json!({ "round": round });
        let push = if round % 4 == 3 {
            let group = joined(&writer, dm).await?.group_id;
            let seq = say(&writer, dm, group, true, "see you there").await?;
            push("dm", dm, None, friend.user, seq)
        } else {
            let before = joined(&desk, big).await?.epoch;
            let back = std::mem::take(&mut out);
            let changes = options.membership.saturating_sub(back.len());
            for _ in 0..changes.min(options.membership.div_ceil(2)) {
                out.push(members[next % members.len()]);
                next += 1;
            }
            let all = back.iter().map(|w| (*w, true));
            let all: Vec<_> = all.chain(out.iter().map(|w| (*w, false))).collect();
            // The server takes a device out of the group that lost three such commits, and one is lost when more changes come meanwhile.
            for some in all.chunks(TOGETHER) {
                for (who, may) in some {
                    allow(&desk, community, big, *who, *may).await?;
                }
                settled(&desk, big).await?;
            }
            let plain = usize::from(random::<1>()?[0]) % 6;
            for n in 0..plain {
                let who = if n % 2 == 0 { &writer } else { &desk };
                say(who, big, group, false, "something else").await?;
            }
            // Each says where its own message stands, and the desktop's has to stand behind all of them.
            settled(&desk, big).await?;
            let text = format!("<@{}> are you coming?", hex(&phone.0));
            let seq = say(&desk, big, group, false, &text).await?;
            let epochs = joined(&desk, big).await?.epoch - before;
            line["changes"] = json!(back.len() + out.len());
            line["epochs"] = json!(epochs);
            line["plain"] = json!(plain);
            sent.push(seq);
            push("channel", big, Some(community), desktop.user, seq)
        };

        run(options, &["--kill-session"], None).await?;
        let app = match options.app {
            Some(most) => {
                let ms = u64::from(u16::from_be_bytes(random()?)) * most / u64::from(u16::MAX);
                Some(App::start(options, ms).await?)
            }
            None => None,
        };
        let report = run(options, &[], Some(&push)).await?;
        if let Some(app) = app {
            line["app"] = app.end().await?;
        }
        line["kind"] = push["kind"].clone();
        line["report"] = report.clone();
        line["seconds"] = json!(began.elapsed().as_secs());
        println!("{line}");
        reports.push((push["kind"] == "dm", report));
    }
    println!("{}", summary(&reports, sent.len()));
    desk.stop();
    writer.stop();
    Ok(())
}

/// Sends a text into a group that stands still, and answers its place there.
async fn say(
    client: &Client,
    channel: ChannelId,
    group: [u8; 16],
    is_dm: bool,
    text: &str,
) -> Result<u64, String> {
    let before = joined(client, channel).await?.next_seq;
    // The answer comes when a screen shows it, and there is none.
    if is_dm {
        drop(client.dms().send_text(channel, text.to_owned()));
    } else {
        drop(client.send_text(channel, text.to_owned()));
    }
    let end = Instant::now() + LIMIT;
    loop {
        until_sent(client, group, 0).await?;
        let next = joined(client, channel).await?.next_seq;
        if next > before {
            return Ok(next - 1);
        }
        if Instant::now() > end {
            return Err("E_NOT_SENT".to_owned());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether somebody may see the channel that everybody may see. Either changes the members of its group.
async fn allow(
    desk: &Client,
    server: CommunityId,
    channel: ChannelId,
    who: UserId,
    may: bool,
) -> Result<(), String> {
    const MEMBER: u8 = 1;
    const VIEW_CHANNEL: u32 = 1;
    let deny = if may { 0 } else { VIEW_CHANNEL };
    let done = desk
        .server_admin()
        .set_overwrite(server, channel, MEMBER, who.0, 0, deny)
        .wait();
    done.await.map_err(|e| code(&e.code))
}

fn push(
    kind: &str,
    channel: ChannelId,
    server: Option<CommunityId>,
    sender: UserId,
    position: u64,
) -> Value {
    json!({ "kind": kind, "channel": hex(&channel.0), "server": server.map(|s| hex(&s.0)), "sender": hex(&sender.0), "position": position })
}

fn start(options: &Options<'_>, more: &[&str]) -> Result<Child, String> {
    Command::new(options.command[0])
        .args(&options.command[1..])
        .args(["--data", options.phone])
        .args(more)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "E_COMMAND".to_owned())
}

/// Runs the phone's part once, and answers what it printed.
async fn run(options: &Options<'_>, more: &[&str], push: Option<&Value>) -> Result<Value, String> {
    let mut child = start(options, more)?;
    let mut stdin = child.stdin.take().ok_or("E_COMMAND")?;
    if let Some(push) = push {
        let line = format!("{push}\n");
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| "E_COMMAND")?;
    }
    drop(stdin);
    let done = tokio::time::timeout(LIMIT, child.wait_with_output()).await;
    let done = done.map_err(|_| "E_WAKE_TIMEOUT")?;
    let done = done.map_err(|_| "E_COMMAND")?;
    if !done.status.success() {
        return Err("E_WAKE_FAILED".to_owned());
    }
    if push.is_none() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&done.stdout).map_err(|_| "E_WAKE_ANSWER".to_owned())
}

/// The app, which has the store open while the push arrives.
struct App {
    child: Child,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
}

impl App {
    async fn start(options: &Options<'_>, ms: u64) -> Result<Self, String> {
        let mut child = start(options, &["--app", &ms.to_string()])?;
        let out = child.stdout.take().ok_or("E_COMMAND")?;
        let mut app = Self {
            child,
            lines: BufReader::new(out).lines(),
        };
        app.line().await?;
        Ok(app)
    }

    async fn line(&mut self) -> Result<Value, String> {
        let next = tokio::time::timeout(LIMIT, self.lines.next_line()).await;
        let next = next.map_err(|_| "E_APP_TIMEOUT")?;
        let text = next.ok().flatten().ok_or("E_APP_FAILED")?;
        serde_json::from_str(&text).map_err(|_| "E_APP_ANSWER".to_owned())
    }

    async fn end(mut self) -> Result<Value, String> {
        let line = self.line().await?;
        let _ = self.child.wait().await;
        Ok(line)
    }
}

/// The middle and the largest of each number, over the wakes that found their mention. One whose session was not renewed does not
/// count.
fn summary(reports: &[(bool, Value)], mentions: usize) -> Value {
    let mut outcomes = std::collections::BTreeMap::new();
    for (_, report) in reports {
        let outcome = report["outcome"].as_str().unwrap_or("E_OTHER");
        *outcomes.entry(outcome).or_insert(0) += 1;
    }
    let found = |r: &&Value| r["outcome"] == "mention";
    let found: Vec<&Value> = reports.iter().map(|(_, r)| r).filter(found).collect();
    let renewed = found.iter().filter(|r| r["sessionMs"].as_u64() > Some(0));
    let counted: Vec<&Value> = renewed.copied().collect();
    let all = |of: &[&Value], name: &str| {
        let mut all: Vec<u64> = of.iter().filter_map(|r| r[name].as_u64()).collect();
        all.sort_unstable();
        json!({ "middle": all.get(all.len() / 2), "most": all.last() })
    };
    let mut parts = serde_json::Map::new();
    for name in [
        "totalMs",
        "lockMs",
        "openMs",
        "sessionMs",
        "feedMs",
        "readMs",
        "requests",
        "peakBytes",
        "ownBytes",
    ] {
        parts.insert(name.to_owned(), all(&counted, name));
    }
    let refused = |(_, r): &&(bool, Value)| r["outcome"] == "E_STORE_LOCKED";
    let refused: Vec<&Value> = reports.iter().filter(refused).map(|(_, r)| r).collect();
    let direct: Vec<&Value> = reports
        .iter()
        .filter(|(dm, _)| *dm)
        .map(|(_, r)| r)
        .collect();
    json!({
        "rounds": reports.len(), "outcomes": outcomes, "mentions_sent": mentions, "mentions_counted": counted.len(), "parts": parts,
        "direct": { "totalMs": all(&direct, "totalMs"), "peakBytes": all(&direct, "peakBytes"), "ownBytes": all(&direct, "ownBytes") },
        "refused": { "count": refused.len(), "freeMs": all(&refused, "freeMs") },
    })
}
