//! probe-seed <public> <control> <invite of the author> <invite of the reader> <new folder> <messages a channel>
//! One server with 49 text channels and one direct message, 50 groups, written by one person and read by another, each
//! with the desktop's client against a running test host. The reader's data folder is `<folder>/reader`, its keys (test
//! keys) `<folder>/keys.txt`, the author's `<folder>/author` and `<folder>/author-keys.txt` for `probe-writer`; one `<name> <hex>` a line.

use std::path::Path;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::seams::Keychain;
use dilla_client::state::{ChannelId, UserId};
use dilla_client::testing::host::{Person, hex, sign_up_at, start};
use dilla_core::ids::DeviceId;
use dilla_testkit::HttpDs;

const CHANNELS: usize = 49;

async fn send(client: &Client, id: ChannelId, direct: bool, body: String) {
    let begun = Instant::now();
    loop {
        let answer = if direct {
            client.dms().send_text(id, body.clone())
        } else {
            client.send_text(id, body.clone())
        };
        match answer.await.expect("runs") {
            Ok(_) => return,
            Err(e) if begun.elapsed() > Duration::from_secs(120) => panic!("send: {}", e.code()),
            Err(_) => tokio::time::sleep(Duration::from_millis(300)).await,
        }
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [public, control, first, second, out, each] = &args[..] else {
        panic!("usage: see the top of this file");
    };
    let each: usize = each.parse().expect("a number");
    let out = Path::new(out);
    std::fs::create_dir(out).expect("a new folder");
    let author = sign_up_at(
        public,
        control,
        &out.join("author"),
        first,
        "author",
        "Author",
    )
    .await;
    let reader = sign_up_at(
        public,
        control,
        &out.join("reader"),
        second,
        "reader",
        "Reader",
    )
    .await;
    let made = {
        let (public, author) = (public.clone(), &author);
        std::thread::scope(|s| {
            let reader = &reader;
            s.spawn(move || server(&public, author, reader))
                .join()
                .expect("a server")
        })
    };
    let (a, r) = (start(&author).await, start(&reader).await);
    r.dms().start();
    a.dms().start();
    let begun = Instant::now();
    let channels = loop {
        let s = a.state().borrow().clone();
        let ids: Vec<ChannelId> = s
            .channels
            .iter()
            .filter(|c| c.is_text())
            .map(|c| c.id)
            .collect();
        if s.communities_loaded && ids.len() == made {
            break ids;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "{} channels",
            ids.len()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let dm = a.dms().open_dm(UserId(reader.user_id)).await.expect("runs");
    let dm = dm.unwrap_or_else(|e| panic!("dm: {}", e.code()));
    let all: Vec<ChannelId> = channels.into_iter().chain([dm]).collect();
    for (n, id) in all.iter().enumerate() {
        send(&a, *id, *id == dm, format!("first in {n}")).await;
        {
            for _ in 0..200 {
                let opened = if n < CHANNELS {
                    r.open_channel(*id)
                } else {
                    r.dms().open(*id)
                };
                if matches!(opened.await, Ok(Ok(()))) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    println!("groups made after {} s", begun.elapsed().as_secs());
    for i in 1..each {
        for id in &all {
            send(
                &a,
                *id,
                *id == dm,
                format!("Message {i}: {}", "some words to read ".repeat(1 + i % 5)),
            )
            .await;
        }
    }
    println!("sent after {} s", begun.elapsed().as_secs());
    let last = format!("Message {}:", each - 1);
    loop {
        let s = r.state().borrow().clone();
        let full = |id: &&ChannelId| {
            let t = s.timelines.get(id);
            t.and_then(|t| t.items.last())
                .is_some_and(|i| i.body.starts_with(&last))
        };
        let there = all.iter().filter(full).count();
        if there == all.len() {
            break;
        }
        if begun.elapsed() > Duration::from_secs(480) {
            println!("only {there} of {} are whole", all.len());
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!("read after {} s", begun.elapsed().as_secs());
    let probe = r.store_probe();
    r.stop();
    a.stop();
    while !probe.is_closed() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (person, file) in [(&reader, "keys.txt"), (&author, "author-keys.txt")] {
        let keys: String = person
            .kc
            .accounts()
            .iter()
            .map(|name| {
                let secret = person.kc.get(name).ok().flatten().expect("a key");
                format!("{name} {}\n", hex(&secret))
            })
            .collect();
        private(&out.join(file), &keys);
    }
}

/// Only this account may read it.
fn private(path: &Path, text: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new();
    let file = file.write(true).create_new(true).mode(0o600).open(path);
    file.and_then(|mut f| f.write_all(text.as_bytes()))
        .expect("keys written");
}

/// The server with its channels, and the reader in it. Answers how many channels it has.
fn server(public: &str, author: &Person, reader: &Person) -> usize {
    let session = |p: &Person| {
        HttpDs::with_session(public, DeviceId::from_bytes(p.device_id), p.token.clone()).unwrap()
    };
    let mut ds = session(author);
    let c = ds.create_community("Measured").unwrap();
    for n in 0..CHANNELS {
        ds.create_text_channel(&c, &format!("channel-{n}")).unwrap();
    }
    let code = ds.create_invite(&c, 64, 3600).unwrap();
    session(reader).join_community(&c, &code).unwrap();
    CHANNELS
}
