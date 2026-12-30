//! `probe-start <folder> <keys>`: starts the client on the folder that `m0-peer seed-host --phone` made (`people/p000`), with the
//! keys it wrote (`phone-keys.txt`), while its host runs. It answers when a person sees the names, and then the last page of
//! the large channel, in milliseconds since the start. One start a process: the second one of a process finds things warm.
//! With a third argument it stays that many seconds before it stops, as a person does: a start that is to be measured with
//! the lists of the one before needs that. The keys are written back as the start left them, so that a second process can start on the same folder.
//!
//! One JSON line on stdout. It holds no name, id or text.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::instances::Instances;
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::Keychain;

/// What the seeded world calls the channel of 200 people and 500 messages.
const LARGE: &str = "big";
const LIMIT: Duration = Duration::from_secs(60);

fn keys(file: &str) -> Result<Arc<MemoryKeychain>, &'static str> {
    let keys = MemoryKeychain::new();
    for line in std::fs::read_to_string(file).map_err(|_| "E_KEYS")?.lines() {
        let (name, hex) = line.rsplit_once(' ').ok_or("E_KEYS")?;
        let secret: Option<Vec<u8>> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
            .collect();
        keys.set(name, &secret.ok_or("E_KEYS")?)
            .map_err(|_| "E_KEYS")?;
    }
    Ok(Arc::new(keys))
}

async fn run(root: &str, file: &str, stay: u64) -> Result<String, &'static str> {
    let keys = keys(file)?;
    let began = Instant::now();
    let ms = || began.elapsed().as_millis();
    let list = Instances::load(Path::new(root)).map_err(|_| "E_FOLDER")?;
    let record = list.list().first().cloned().ok_or("E_FOLDER")?;
    let kept = Arc::clone(&keys);
    let client = tokio::task::block_in_place(|| Client::start(record, keys));
    let client = client.map_err(|e| {
        eprintln!("{e}");
        "E_START"
    })?;
    let started = ms();
    let mut state = client.state();
    let seen = async {
        let named = state.wait_for(|s| !s.channels.is_empty());
        let named = named.await.map_err(|_| "E_ENDED")?.clone();
        let names = ms();
        let large = named
            .channels
            .iter()
            .find(|c| c.is_text() && c.name == LARGE);
        let large = large.ok_or("E_OTHER_WORLD")?.id;
        client.open_page(large);
        drop(client.open_channel(large));
        let page = state.wait_for(|s| s.timelines.get(&large).is_some_and(|t| !t.items.is_empty()));
        page.await.map_err(|_| "E_ENDED")?;
        Ok((names, ms()))
    };
    let seen = tokio::time::timeout(LIMIT, seen).await;
    tokio::time::sleep(Duration::from_secs(stay)).await;
    let probe = client.store_probe();
    let stopping = Instant::now();
    client.stop();
    while !probe.is_closed() && stopping.elapsed() < LIMIT {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let stop = stopping.elapsed().as_millis();
    let mut left = String::new();
    for name in kept.accounts() {
        let secret = kept.get(&name).ok().flatten().ok_or("E_KEYS")?;
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        left += &format!("{name} {hex}\n");
    }
    std::fs::write(file, left).map_err(|_| "E_KEYS")?;
    let (names, page) = seen.unwrap_or(Err("E_TOO_LONG"))?;
    Ok(format!(
        r#"{{"started_ms":{started},"names_ms":{names},"page_ms":{page},"stop_ms":{stop}}}"#
    ))
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (root, file, stay) = match args.as_slice() {
        [root, file] => (root, file, 0),
        [root, file, stay] => (root, file, stay.parse().unwrap_or(0)),
        _ => {
            eprintln!("usage: probe-start <folder> <keys> [seconds]");
            return ExitCode::from(2);
        }
    };
    match run(root, file, stay).await {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(code) => {
            eprintln!("{code}");
            ExitCode::FAILURE
        }
    }
}
