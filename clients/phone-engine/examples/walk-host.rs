//! The phones' walk host (WALK.md): a real test host with its in-process LiveKit, two throwaway accounts, ada and bob, a
//! server "Walk" with #general and the voice channel "lounge", a DM between them, and bob's desktop client running, for a
//! phone that signs in as ada. bob is in "lounge": the client holds the call, and `call-peer` (dilla-media's call
//! participant) is its media, playing a steady 440 Hz tone. Dev-only: it links the testing host. Needs `DILLA_TESTHOST`,
//! `DILLA_CORE_WASI` (dilla-client's testing/host.rs) and `call-peer` (`DILLA_CALL_PEER`, else beside this binary).
//! A phone reaches it at 127.0.0.1 only (WALK.md).
//!
//! stdout gets one JSON line, `{"public": …, "control": …}`, and nothing else. The control listener (127.0.0.1) answers
//! as WALK.md says. ada's secrets go only to whoever asks the control listener: they are never printed or logged. It stops
//! on stdin's end or SIGTERM, and its folders go with it.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::calls::MediaEpoch;
use dilla_client::features::voice::MediaLink;
use dilla_client::state::{Channel, ChannelId, CommunityId, TimelineItemState, UserId};
use dilla_client::testing::host::{
    Host, PASSWORD, Person, community_with, hex, sign_up, start, start_sfu_host_logging,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// The largest request the control listener reads.
const MOST: usize = 64 * 1024;
/// The voice channel's name.
const VOICE: &str = "lounge";
/// bob's tone in it.
const TONE_HZ: &str = "440";

struct Walk {
    host: Host,
    ada: Mutex<Person>,
    bob: Client,
    /// bob's account: its folder goes when the walk ends, after his client.
    bob_account: Person,
    server: CommunityId,
    channel: ChannelId,
    dm: ChannelId,
    voice: ChannelId,
    /// What the screens show for them: the server's and the channel's names, and bob as ada's list of DMs names him.
    names: Value,
}

fn say(what: &str) {
    eprintln!("walk-host: {what}");
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let peer_bin = call_peer_bin();
    // Errors only: the SFU's warnings name rooms and participants.
    let host = start_sfu_host_logging("walk-host", "error");
    let ada = sign_up(&host, &host.invites[0], "ada", "Ada", "walk-host").await;
    let bob = sign_up(&host, &host.invites[0], "bob", "Bob", "walk-host").await;
    let server = CommunityId(community_with(
        &host,
        &ada,
        "Walk",
        &[&bob],
        &[(1, VOICE, None)],
    ));
    let desk = start(&bob).await;
    let channel = listed(&desk, server, Channel::is_text).await;
    desk.open_channel(channel)
        .await
        .expect("bob's client runs")
        .expect("#general opens");
    desk.dms().start();
    let dm = desk
        .dms()
        .open_dm(UserId(ada.user_id))
        .await
        .expect("bob's client runs")
        .expect("the DM opens");
    desk.dms()
        .open(dm)
        .await
        .expect("bob's client runs")
        .expect("the DM's group");
    desk.voice().start();
    let voice = listed(&desk, server, |c| c.name == VOICE).await;
    desk.voice()
        .join(voice)
        .await
        .expect("bob's client runs")
        .expect("bob joins the voice channel");
    let link = desk.voice().media().borrow().clone().expect("bob's call");
    let peer = Peer::start(&peer_bin, &link).await;
    let names = {
        let s = desk.state().borrow().clone();
        let server_name = s
            .communities
            .iter()
            .find(|c| c.id == server)
            .map(|c| c.name.clone());
        let channel_name = s.channel(channel).map(|c| c.name.clone());
        let bob_row = s
            .members
            .values()
            .flatten()
            .find(|m| m.user_id == UserId(bob.user_id));
        let peer_name = bob_row.map(|m| dilla_client::features::members::member_name(m).to_owned());
        json!({ "serverName": server_name, "channelName": channel_name, "peerName": peer_name, "voiceName": VOICE })
    };
    say("ready");
    let walk = Arc::new(Walk {
        host,
        ada: Mutex::new(ada),
        bob: desk,
        bob_account: bob,
        server,
        channel,
        dm,
        voice,
        names,
    });

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a control port");
    let control = format!("http://{}", listener.local_addr().expect("its address"));
    println!(
        "{}",
        json!({ "public": walk.host.public, "control": control })
    );

    let serving = {
        let walk = walk.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let walk = walk.clone();
                tokio::spawn(async move { answer(&walk, stream).await });
            }
        })
    };
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM");
    let mut stdin = tokio::io::stdin();
    let mut sink = Vec::new();
    tokio::select! {
        _ = stdin.read_to_end(&mut sink) => say("stdin ended"),
        _ = term.recv() => say("SIGTERM"),
    }
    serving.abort();
    // A request that is still being answered holds the walk for a moment; then everything goes, folders included.
    let mut walk = walk;
    let walk = loop {
        match Arc::try_unwrap(walk) {
            Ok(alone) => break alone,
            Err(held) => {
                walk = held;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    };
    let Walk {
        host,
        ada,
        bob,
        bob_account,
        ..
    } = walk;
    peer.stop().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), bob.voice().leave()).await;
    tokio::task::spawn_blocking(move || bob.stop()).await.ok();
    drop((ada, bob_account));
    drop(host);
    say("stopped");
    // stdin's reader blocks a thread of the runtime until stdin ends, and the runtime would wait for it: end here, everything
    // is cleaned up already.
    std::process::exit(0);
}

/// The server's first channel that `is` holds for, once bob's client lists it.
async fn listed(client: &Client, server: CommunityId, is: impl Fn(&Channel) -> bool) -> ChannelId {
    for _ in 0..600 {
        let found = client
            .state()
            .borrow()
            .channels
            .iter()
            .find(|c| c.community_id == server && is(c))
            .map(|c| c.id);
        if let Some(id) = found {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("a channel of the walk's server is not listed");
}

/// `DILLA_CALL_PEER`, else `call-peer` beside this binary; asked for before anything is started.
fn call_peer_bin() -> PathBuf {
    let bin = std::env::var_os("DILLA_CALL_PEER").map_or_else(
        || {
            std::env::current_exe()
                .expect("this binary's path")
                .with_file_name("call-peer")
        },
        PathBuf::from,
    );
    assert!(
        bin.is_file(),
        "no call-peer: cargo build --features voice --example call-peer (same profile), or DILLA_CALL_PEER"
    );
    bin
}

/// The media of bob's call, in a process of its own (the frame hook is process-wide): `call-peer`, which ends when its
/// stdin does, so it never outlives this host.
struct Peer {
    child: Child,
    /// Writes the call's keys to its stdin, which it owns.
    keys: tokio::task::JoinHandle<()>,
}

impl Peer {
    /// Connected and playing, or a panic. Its stderr is dropped: the SDK's lines name the room and the participants.
    async fn start(bin: &std::path::Path, link: &MediaLink) -> Peer {
        let mut child = Command::new(bin)
            .args([
                "--url",
                &link.url,
                "--token",
                &link.token,
                "--tone",
                TONE_HZ,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("call-peer starts");
        let mut stdin = child.stdin.take().expect("its stdin");
        let stdout = std::io::BufReader::new(child.stdout.take().expect("its stdout"));
        let (tx, connected) = tokio::sync::oneshot::channel();
        // Its lines are read to the end, so it never blocks on them.
        std::thread::spawn(move || {
            let mut tx = Some(tx);
            for line in stdout.lines().map_while(Result::ok) {
                if line.contains(r#""event":"connected""#)
                    && let Some(tx) = tx.take()
                {
                    let _ = tx.send(());
                }
            }
        });
        let mut epochs = link.epochs.clone();
        epochs.mark_changed();
        let keys = tokio::spawn(async move {
            while epochs.changed().await.is_ok() {
                let epoch = epochs.borrow_and_update().clone();
                if let Some(e) = epoch
                    && feed(&mut stdin, &e).is_err()
                {
                    break;
                }
            }
        });
        let peer = Peer { child, keys };
        tokio::time::timeout(Duration::from_secs(45), connected)
            .await
            .ok()
            .and_then(Result::ok)
            .expect("call-peer connects to the call");
        peer
    }

    /// Closes its stdin, so that it leaves the room, and waits for it; killed after 5 s.
    async fn stop(mut self) {
        self.keys.abort();
        let _ = (&mut self.keys).await;
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && matches!(self.child.try_wait(), Ok(None)) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.keys.abort();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One `epoch` line of call-peer's stdin.
fn feed(stdin: &mut ChildStdin, e: &MediaEpoch) -> std::io::Result<()> {
    let roster: Vec<String> = e
        .roster
        .iter()
        .map(|(leaf, device, _)| format!("{leaf}:{}", hex(device)))
        .collect();
    writeln!(
        stdin,
        "epoch {} {} {} {}",
        e.epoch,
        hex(&*e.base_key),
        e.own_leaf,
        roster.join(",")
    )?;
    stdin.flush()
}

/// One request, one answer, and the connection ends.
async fn answer(walk: &Walk, stream: TcpStream) {
    let mut stream = BufReader::new(stream);
    let reply = match read(&mut stream).await {
        Ok((method, path, body)) => route(walk, &method, &path, &body).await,
        Err(code) => (400, json!({ "code": code })),
    };
    let (status, value) = reply;
    let body = value.to_string();
    let head = format!(
        "HTTP/1.1 {status} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        if status < 400 { "OK" } else { "Refused" },
        body.len()
    );
    let mut stream = stream.into_inner();
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn read(stream: &mut BufReader<TcpStream>) -> Result<(String, String, Value), &'static str> {
    let mut line = String::new();
    stream.read_line(&mut line).await.map_err(|_| "E_READ")?;
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().ok_or("E_REQUEST")?.to_owned(),
        parts.next().ok_or("E_REQUEST")?.to_owned(),
    );
    let mut length = 0;
    loop {
        let mut header = String::new();
        stream.read_line(&mut header).await.map_err(|_| "E_READ")?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().map_err(|_| "E_REQUEST")?;
        }
    }
    if length > MOST {
        return Err("E_TOO_LARGE");
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.map_err(|_| "E_READ")?;
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).map_err(|_| "E_JSON")?
    };
    Ok((method, path, body))
}

async fn route(walk: &Walk, method: &str, path: &str, body: &Value) -> (u16, Value) {
    match (method, path) {
        ("GET", "/ada") => {
            let ada = walk
                .ada
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let secrets = json!({
                "address": walk.host.public, "username": ada.username, "password": PASSWORD, "recoveryKey": ada.recovery_key,
            });
            (200, secrets)
        }
        ("GET", "/code") => {
            // The host's own clock decides, and it may be moved on: off the async threads.
            let code = tokio::task::block_in_place(|| {
                let mut ada = walk
                    .ada
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                ada.next_code(&walk.host)
            });
            (200, json!({ "code": code }))
        }
        ("GET", "/ids") => {
            let mut ids = json!({ "server": walk.server.hex(), "channel": walk.channel.hex(), "dm": walk.dm.hex(), "voiceChannel": walk.voice.hex() });
            for (k, v) in walk.names.as_object().into_iter().flatten() {
                ids[k] = v.clone();
            }
            (200, ids)
        }
        ("POST", "/send") => send(walk, body).await,
        ("GET", "/received") => (200, json!({ "messages": received(walk) })),
        _ => (404, json!({ "code": "E_NOT_FOUND" })),
    }
}

async fn send(walk: &Walk, body: &Value) -> (u16, Value) {
    let Some(text) = body["text"].as_str().map(str::to_owned) else {
        return (400, json!({ "code": "E_REQUEST" }));
    };
    let answer = match body["where"].as_str() {
        Some("channel") => walk.bob.send_text(walk.channel, text),
        Some("dm") => walk.bob.dms().send_text(walk.dm, text),
        _ => return (400, json!({ "code": "E_REQUEST" })),
    };
    match tokio::time::timeout(Duration::from_secs(30), answer).await {
        Ok(Ok(Ok(id))) => (200, json!({ "id": id.hex() })),
        Ok(Ok(Err(e))) => (502, json!({ "code": e.code() })),
        Ok(Err(_)) => (502, json!({ "code": "E_STOPPED" })),
        Err(_) => (504, json!({ "code": "E_TIMEOUT" })),
    }
}

/// What ada wrote, from any device, as bob's client holds it: stored messages only, oldest first in each place.
fn received(walk: &Walk) -> Vec<Value> {
    let ada = UserId(
        walk.ada
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .user_id,
    );
    let state = walk.bob.state().borrow().clone();
    [("channel", walk.channel), ("dm", walk.dm)]
        .into_iter()
        .flat_map(|(place, id)| {
            let items = state
                .timelines
                .get(&id)
                .map(|t| t.items.clone())
                .unwrap_or_default();
            items
                .into_iter()
                .filter(|i| i.sender_user == Some(ada) && i.state == TimelineItemState::Ok)
                .map(move |i| json!({ "where": place, "text": i.body, "seq": i.seq }))
        })
        .collect()
}
