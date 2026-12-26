//! Calls, behind the feature `calls`. What `m0-peer --world <file>` can do besides, after `setup`:
//!
//! | Operation | What it does |
//! |---|---|
//! | `call` | joins the call of the server's voice channel, or starts it, and sends speech; with `tone`: hz a sine instead |
//! | `ring` | starts the call of the direct message with the phone's account, which rings it; `tone` as for `call` |
//! | `epoch` | `epoch` and `people` of the call's group, as the desktop has them now |
//! | `third_join`, `third_leave` | a third person, in a process of its own, joins the call or leaves it; answers when the desktop's group has moved |
//! | `share` | shares a test picture that is different in every frame |
//! | `hang_up` | leaves the call, and ends it when nobody else is in it. Without a call it does nothing |
//!
//! In a call it writes a line a second that answers nothing and so has no `op`: `{"t", "level_from_phone_dbfs", "opened",
//! "refused", "longest_gap_ms"}`.
//! - `t`: Unix milliseconds.
//! - `level_from_phone_dbfs`: the RMS of the last second decoded from the phone, -120 when nothing of it was opened.
//! - `opened`, `refused`: frames of everybody since the join. Refused are all but those LiveKit itself puts in (`sif`).
//! - `longest_gap_ms`: the longest time without an opened frame of the phone, once there was one and while the phone is in
//!   the call's group. One that lasts counts.
//!
//! With `--clock wall` the world file needs no `control`: a real server has no `/debug/clock`, which the sign-ups ask, so
//! this program serves one with this machine's time.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dilla_client::Client;
use dilla_client::calls::{CallTarget, Calls};
use dilla_client::http::routes::{Raw, SendAfkActivity, ShareCall};
use dilla_client::seams::Http;
use dilla_client::state::{CommunityId, UserId};
use dilla_client::testing::host::sign_up_at;
use dilla_media::noise::{FRAME_SAMPLES, NoiseMode, RATE};
use dilla_media::{Call, CallOptions, EpochFeed, EpochKeys, LiveKitToken, MediaEpoch, Mic};
use dilla_media::{ShareKind, TestPattern};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::device::{WAIT, called};
use crate::peer::join_server;
use crate::{Answer, code};

/// What `peer` hands on to [`CallOps::run`].
pub const OPS: [&str; 7] = [
    "call",
    "ring",
    "epoch",
    "third_join",
    "third_leave",
    "share",
    "hang_up",
];

/// Of the desktop and its server, for one operation.
pub struct Place<'a> {
    pub desk: &'a Client,
    pub community: CommunityId,
    pub voice: [u8; 16],
    pub phone: UserId,
    /// Into the server.
    pub invite: &'a str,
    /// The world file's content, and its folder.
    pub world: &'a Value,
    pub dir: &'a Path,
}

#[derive(Default)]
pub struct CallOps {
    live: Option<Live>,
    third: Option<Third>,
}

impl CallOps {
    pub async fn run(&mut self, op: &str, line: &Value, at: Place<'_>) -> Answer {
        match op {
            "call" | "ring" if self.live.is_some() => Err("E_IN_A_CALL".to_owned()),
            "call" => {
                let live = Live::join(at.desk, at.voice, Some(at.community), Some(at.phone), line);
                self.live = Some(live.await?);
                self.epoch()
            }
            "ring" => {
                let channel = called!(at.desk.dms().open_dm(at.phone))?;
                let live = Live::join(at.desk, channel.0, None, Some(at.phone), line);
                self.live = Some(live.await?);
                self.epoch()
            }
            "epoch" => self.epoch(),
            "third_join" => {
                let before = self.live()?.epoch()?;
                if self.third.is_none() {
                    self.third = Some(Third::start()?);
                }
                self.third(json!({
                    "op": "join", "world": at.world, "dir": at.dir, "invite": at.invite,
                    "community": hex(&at.community.0), "channel": hex(&at.voice),
                }))
                .await?;
                self.moved(before).await
            }
            "third_leave" => {
                let before = self.live()?.epoch()?;
                self.third(json!({ "op": "leave" })).await?;
                self.moved(before).await
            }
            "share" => {
                self.live()?.share().await?;
                Ok(json!({}))
            }
            "hang_up" => {
                if let Some(live) = self.live.take() {
                    live.leave().await?;
                }
                Ok(json!({}))
            }
            _ => Err("E_BAD_LINE".to_owned()),
        }
    }

    fn live(&self) -> Result<&Live, String> {
        self.live.as_ref().ok_or_else(|| "E_NO_CALL".to_owned())
    }

    fn epoch(&self) -> Answer {
        let live = self.live()?;
        let now = live
            .calls
            .media_epoch(&live.group)
            .map_err(|e| code(&e.code))?;
        Ok(json!({ "epoch": now.epoch, "people": now.roster.len() }))
    }

    /// Asks the third person's process, away from the async workers.
    async fn third(&mut self, line: Value) -> Answer {
        let mut third = self.third.take().ok_or("E_NOBODY")?;
        let (third, answer) = tokio::task::spawn_blocking(move || {
            let answer = third.ask(&line);
            (third, answer)
        })
        .await
        .map_err(|_| "E_PANICKED")?;
        self.third = Some(third);
        answer
    }

    /// Waits until the desktop's group is past the epoch `before`.
    async fn moved(&self, before: u64) -> Answer {
        let end = Instant::now() + WAIT;
        loop {
            // Just after a commit the gate may refuse the group until the new member's list was read.
            if let Ok(now) = self.epoch()
                && now["epoch"].as_u64() > Some(before)
            {
                return Ok(now);
            }
            if Instant::now() > end {
                return Err("E_EPOCH_STILL".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// A call this process is in. It can be in one: LiveKit's frame hook is the process's.
struct Live {
    media: Arc<Call>,
    calls: Calls,
    group: [u8; 16],
    id: [u8; 16],
    /// The sound it sends, the keys it follows, and the line a second.
    tasks: Vec<JoinHandle<()>>,
}

impl Live {
    /// `community`: none for a direct message. `phone`: whom the line a second is about; none writes no line.
    async fn join(
        client: &Client,
        channel: [u8; 16],
        community: Option<CommunityId>,
        phone: Option<UserId>,
        line: &Value,
    ) -> Result<Self, String> {
        let tone = match &line["tone"] {
            Value::Null => None,
            hz => Some(hz.as_f64().ok_or("E_BAD_LINE")?),
        };
        let calls = client.calls();
        let target = CallTarget {
            channel,
            community: community.map(|c| c.0),
            vdec: String::new(),
        };
        let joined = calls.join(target).outcome().await;
        let joined = joined
            .map_err(|e| code(e.code()))?
            .map_err(|e| code(&e.code))?;
        let (group, id) = (joined.group_id, joined.started.call_id);
        let first = joined.media;
        let alone = first.roster.len() == 1;
        // The server moves whoever is silent out of a voice channel's call. The long form of the report says that this
        // device cannot tell. Without a call it does nothing, so it comes after the start.
        if let Some(c) = community {
            let mut body = dilla_core::cbor::Encoder::new();
            body.array(2).bytes(&channel).uint(1);
            let (community, body) = (hex(&c.0), Raw(body.into_vec()));
            let routes = &calls.routes().0;
            let sent = routes.call::<SendAfkActivity>(&[&community], body).await;
            if sent.is_err() {
                let _ = calls.leave(group, id, alone).await;
                return Err("E_AFK".to_owned());
            }
        }

        let feed = EpochFeed::new();
        let phones = Arc::new(Mutex::new(Vec::new()));
        let mut last = Some(first.epoch);
        note(&phones, phone, &first);
        feed.publish(keys(&first));
        let (sound, frames) = mpsc::channel(50);
        let mut tasks = vec![tokio::spawn(play(tone, sound))];
        let token = LiveKitToken {
            url: joined.started.livekit_url.clone(),
            token: joined.started.token.clone(),
            ice_servers: Vec::new(),
        };
        let options = CallOptions {
            mic: Mic::Pcm {
                frames,
                noise: NoiseMode::Off,
            },
            playout: false,
            key_timeout: Duration::from_secs(30),
            ..CallOptions::default()
        };
        let entered = Call::join_with(token, feed.clone() as Arc<dyn EpochKeys>, options).await;
        let media = match entered {
            Ok(call) => Arc::new(call),
            Err(e) => {
                tasks[0].abort();
                let _ = calls.leave(group, id, alone).await;
                return Err(code(e.code()));
            }
        };

        // As the desktop's screens do it: the core is asked for the group's key again and again, and a refusal takes the old
        // key away until there is a new one.
        let (follow, call, devices) = (calls.clone(), media.clone(), phones.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                match follow.media_epoch(&group) {
                    Ok(now) if Some(now.epoch) != last => {
                        note(&devices, phone, &now);
                        let k = keys(&now);
                        if feed.current() == Some(k.epoch) {
                            let _ = call.media().install_epoch(
                                k.epoch,
                                &k.base_key,
                                &k.roster,
                                k.own_leaf,
                            );
                        } else {
                            feed.publish(k);
                        }
                        last = Some(now.epoch);
                    }
                    Ok(_) => {}
                    Err(_) => {
                        if last.take().is_some() {
                            call.drop_keys();
                        }
                    }
                }
            }
        }));
        if phone.is_some() {
            tasks.push(tokio::spawn(meter(media.clone(), phones)));
        }
        Ok(Self {
            media,
            calls,
            group,
            id,
            tasks,
        })
    }

    fn epoch(&self) -> Result<u64, String> {
        let now = self.calls.media_epoch(&self.group);
        Ok(now.map_err(|e| code(&e.code))?.epoch)
    }

    async fn share(&self) -> Result<(), String> {
        let id = hex(&self.id);
        let routes = &self.calls.routes().0;
        routes
            .call::<ShareCall>(&[&id], Raw(vec![0x80]))
            .await
            .map_err(|_| "E_NO_SHARE_SLOT")?;
        let picture = TestPattern::new(ShareKind::Screen, 1280, 720, 15);
        let published = self.media.publish_video(Box::new(picture)).await;
        published.map_err(|e| code(e.code()))
    }

    /// The sound first, as on the desktop: nobody is heard who is not in the call.
    async fn leave(self) -> Result<(), String> {
        for task in self.tasks {
            task.abort();
            let _ = task.await;
        }
        // Nobody else holds it now.
        if let Some(call) = Arc::into_inner(self.media) {
            call.leave().await;
        }
        let alone = self
            .calls
            .media_epoch(&self.group)
            .is_ok_and(|m| m.roster.len() == 1);
        called!(self.calls.leave(self.group, self.id, alone))?;
        Ok(())
    }
}

fn keys(of: &dilla_client::calls::MediaEpoch) -> MediaEpoch {
    MediaEpoch {
        epoch: of.epoch,
        base_key: of.base_key.clone(),
        roster: of.roster.iter().map(|(leaf, d, _)| (*leaf, *d)).collect(),
        own_leaf: of.own_leaf,
    }
}

/// The devices of the phone's account that are in the call, as the statistics name them.
fn note(devices: &Mutex<Vec<String>>, phone: Option<UserId>, of: &dilla_client::calls::MediaEpoch) {
    let phones = of
        .roster
        .iter()
        .filter(|(_, _, u)| Some(UserId(*u)) == phone);
    if let Ok(mut held) = devices.lock() {
        *held = phones.map(|(_, device, _)| hex(device)).collect();
    }
}

/// Sends a frame of 10 ms every 10 ms: a sine, or the voice again and again with a second of silence after it.
async fn play(tone: Option<f64>, out: mpsc::Sender<Vec<i16>>) {
    let wav = include_bytes!("../../../../../clients/desktop/dilla-media/tests/data/speech.wav");
    let speech = wav[44..].as_chunks::<2>().0; // 48 kHz, one channel, 16 bits, after a plain header.
    let long = speech.len() + RATE as usize;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut n = 0usize;
    loop {
        tick.tick().await;
        let frame = (n..n + FRAME_SAMPLES).map(|i| match tone {
            Some(hz) => {
                let turn = std::f64::consts::TAU * hz * i as f64 / f64::from(RATE);
                (turn.sin() * 0.5 * f64::from(i16::MAX)) as i16
            }
            None => speech.get(i % long).map_or(0, |b| i16::from_le_bytes(*b)),
        });
        if out.send(frame.collect()).await.is_err() {
            return;
        }
        n += FRAME_SAMPLES;
    }
}

/// The line a second.
async fn meter(call: Arc<Call>, phones: Arc<Mutex<Vec<String>>>) {
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let mut heard: Option<Instant> = None; // The phone's last frame.
    let (mut frames, mut longest) = (0u64, Duration::ZERO);
    let (mut looks, mut frames_then) = (0u32, 0);
    loop {
        tick.tick().await;
        let stats = call.stats();
        let devices = phones.lock().map(|d| d.clone()).unwrap_or_default();
        if let Some(at) = heard {
            longest = longest.max(at.elapsed());
        }
        if devices.is_empty() {
            heard = None; // It has left. Its frames so far count on when it comes back.
        } else {
            let now = devices.iter().filter_map(|d| stats.verified.get(d)).sum();
            if now != frames {
                heard = Some(Instant::now());
            }
            frames = now;
        }
        looks += 1;
        if looks < 50 {
            continue;
        }
        let tails = devices.iter().filter_map(|d| call.remote_audio_tail(d));
        let level = tails.map(|t| dbfs(&t)).fold(QUIET, f64::max);
        let level = if frames == frames_then { QUIET } else { level };
        let refused = stats.total_failed() - stats.failed.get("sif").unwrap_or(&0);
        let t = SystemTime::now().duration_since(UNIX_EPOCH);
        println!(
            "{}",
            json!({
                "t": t.map_or(0, |d| d.as_millis() as u64), "level_from_phone_dbfs": (level * 10.0).round() / 10.0,
                "opened": stats.total_opened(), "refused": refused, "longest_gap_ms": longest.as_millis() as u64,
            })
        );
        (looks, frames_then) = (0, frames);
    }
}

const QUIET: f64 = -120.0;

fn dbfs(samples: &[i16]) -> f64 {
    let power: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
    let rms = (power / samples.len().max(1) as f64).sqrt() / 32768.0;
    (20.0 * rms.log10()).max(QUIET)
}

/// The parent's end of the third person's process. That ends with the parent, whose end of the pipe closes.
struct Third {
    child: Child,
    lines: BufReader<ChildStdout>,
}

impl Third {
    fn start() -> Result<Self, String> {
        let program = std::env::current_exe().map_err(|_| "E_FILE")?;
        let mut child = Command::new(program)
            .arg("third")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "E_FILE")?;
        let lines = BufReader::new(child.stdout.take().ok_or("E_FILE")?);
        Ok(Self { child, lines })
    }

    fn ask(&mut self, line: &Value) -> Answer {
        let mut answer = String::new();
        let sent = match &mut self.child.stdin {
            Some(pipe) => writeln!(pipe, "{line}").is_ok(),
            None => false,
        };
        if !sent || self.lines.read_line(&mut answer).is_err() {
            return Err("E_ENDED".to_owned());
        }
        let answer: Value = serde_json::from_str(&answer).map_err(|_| "E_ENDED")?;
        match answer["code"].as_str() {
            Some(refusal) => Err(code(refusal)),
            None => Ok(answer),
        }
    }
}

impl Drop for Third {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The third person: `m0-peer third`, which only [`Third`] starts. `join` takes what that sends, `leave` nothing.
#[derive(Default)]
pub struct ThirdPerson {
    /// In the server from the first `join` on.
    client: Option<Client>,
    live: Option<Live>,
}

impl ThirdPerson {
    pub async fn run(&mut self, op: &str, line: &Value) -> Answer {
        match op {
            "join" if self.live.is_some() => Err("E_IN_A_CALL".to_owned()),
            "join" => {
                let id = |name: &str| line[name].as_str().and_then(unhex).ok_or("E_BAD_LINE");
                let (community, channel) = (CommunityId(id("community")?), id("channel")?);
                if self.client.is_none() {
                    self.client = Some(enter(line).await?);
                }
                let client = self.client.as_ref().ok_or("E_NOBODY")?;
                let tone = json!({ "tone": 330 });
                self.live = Some(Live::join(client, channel, Some(community), None, &tone).await?);
                Ok(json!({}))
            }
            "leave" => {
                self.live.take().ok_or("E_NO_CALL")?.leave().await?;
                Ok(json!({}))
            }
            _ => Err("E_BAD_LINE".to_owned()),
        }
    }
}

/// A new account, in the server.
async fn enter(line: &Value) -> Result<Client, String> {
    let text = |v: &Value| v.as_str().map(str::to_owned).ok_or("E_BAD_LINE");
    let world = &line["world"];
    let (public, control) = (text(&world["public"])?, text(&world["control"])?);
    let invites = world["invites"].as_array().and_then(|all| all.last());
    let account = text(invites.ok_or("E_BAD_LINE")?)?;
    let root = Path::new(&text(&line["dir"])?).join("peer/third");
    let person = sign_up_at(&public, &control, &root, &account, "third", "third").await;
    join_server(&person, &text(&line["invite"])?).await
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 16]> {
    let digits = text.as_bytes().as_chunks::<2>().0;
    let byte = |d: &[u8; 2]| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok();
    let bytes: Option<Vec<u8>> = digits.iter().map(byte).collect();
    bytes?.try_into().ok().filter(|_| text.len() == 32)
}

/// Serves this machine's time as the test host serves its own, on loopback, for as long as the program runs.
pub fn wall_clock() -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}", listener.local_addr()?);
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            let mut connection = connection;
            let _ = connection.set_read_timeout(Some(Duration::from_secs(5)));
            let mut asked = [0; 4096]; // A GET without a body, and in one piece.
            let _ = connection.read(&mut asked);
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let body = json!({ "now": now.map_or(0, |d| d.as_secs()) }).to_string();
            let _ = write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    Ok(address)
}
