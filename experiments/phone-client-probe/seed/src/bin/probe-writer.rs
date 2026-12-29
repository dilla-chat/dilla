//! probe-writer <seeded folder> <ledger>
//! The author of `probe-seed`, started again. Each line on stdin is a round's number: one message "round <n> …" to each of
//! the 50 groups. Every message that the server took is a line in the ledger, `<round> <group's number>`, written after the
//! answer; stdout says `ready`, then `sent <n> <ms>`. No names, no ids.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::instances::Instances;
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::Keychain;
use dilla_client::state::ChannelId;
use dilla_client::testing::host::hex;

const GROUPS: usize = 50;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, ledger] = &args[..] else {
        panic!("usage: see the top of this file");
    };
    let folder = Path::new(folder);
    let keys = Arc::new(MemoryKeychain::new());
    let text = std::fs::read_to_string(folder.join("author-keys.txt")).expect("the keys");
    for line in text.lines() {
        let (name, digits) = line.split_once(' ').expect("a name and a key");
        let secret: Vec<u8> = (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).expect("hex"))
            .collect();
        keys.set(name, &secret).expect("kept");
    }
    let list = Instances::load(&folder.join("author")).expect("a list");
    let cfg = list.list().first().cloned().expect("an account");
    let client = Client::start(cfg, keys.clone()).expect("starts");
    // A folder that was moved has its key under another name after the start. Without it there is no second start.
    let kept: String = keys
        .accounts()
        .iter()
        .map(|name| {
            let secret = keys.get(name).ok().flatten().expect("a key");
            format!("{name} {}\n", hex(&secret))
        })
        .collect();
    std::fs::write(folder.join("author-keys.txt"), kept).expect("keys written");
    client.dms().start();
    let waits = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let begun = Instant::now();
    let groups: Vec<(ChannelId, bool)> = loop {
        let s = client.state().borrow().clone();
        let texts = s.channels.iter().filter(|c| c.is_text());
        // The server's own first channel is one more, and nobody writes in it.
        let texts = texts.filter(|c| c.name.starts_with("channel-"));
        let mut all: Vec<_> = texts.map(|c| (c.id, false)).collect();
        all.extend(s.dms.all().iter().map(|d| (d.id, true)));
        if all.len() == GROUPS {
            break all;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "{}", all.len());
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut ledger = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ledger)
        .expect("a ledger");
    println!("ready");
    for line in std::io::stdin().lines() {
        let round: u32 = line.expect("a line").trim().parse().expect("a number");
        let begun = Instant::now();
        for (n, (id, direct)) in groups.iter().enumerate() {
            let body = format!("round {round} some words to read");
            let until = Instant::now() + Duration::from_secs(60);
            loop {
                let answer = waits.block_on(async {
                    if *direct {
                        client.dms().send_text(*id, body.clone()).await
                    } else {
                        client.send_text(*id, body.clone()).await
                    }
                });
                match answer.expect("runs") {
                    Ok(_) => break,
                    // A second try could write a message twice, which the ledger would not know.
                    Err(e) if Instant::now() > until => panic!("send: {}", e.code()),
                    Err(e) => {
                        eprintln!("again: {}", e.code());
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            }
            writeln!(ledger, "{round} {n}").expect("written");
        }
        println!("sent {round} {}", begun.elapsed().as_millis());
    }
    client.stop();
}
