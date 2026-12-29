//! Reads JSON lines on stdin and answers each with one JSON line, `{"id", "op", "ok": true, …}` or `{"id", "op", "ok":
//! false, "code"}`; `id` is the question's. Ends with stdin.
//!
//! - `m0-peer --world <file>`: the desktop. The file holds the line `run-host.mjs` printed, in a folder of its own under
//!   `$M0_OUT/state` (`m0_peer::peer`).
//!   Built with the feature `calls` it can call (`m0_peer::call`), and `--clock wall` is for a server that is no test host.
//! - `m0-peer seed-host --world <file> --out <dir> [--small | --phone]`: no lines; a server full of messages, and a phone's store of it.
//! - `m0-peer rounds --world <file> --phone <dir> --n <rounds> --membership <changes> -- <command>`: pushes for that phone.
//! - `m0-peer client --secrets <file> --data <dir>`: the client under test, for the check's own proof (`m0_peer::phone`).

use std::path::Path;
use std::process::ExitCode;

use m0_peer::peer::Peer;
use m0_peer::phone::Phone;
use m0_peer::{rounds, seed_host};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

enum Program {
    Peer(Box<Peer>),
    Phone(Box<Phone>),
    #[cfg(feature = "calls")]
    Third(Box<m0_peer::call::ThirdPerson>),
}

#[tokio::main]
async fn main() -> ExitCode {
    // A panic's text may name an id or an address: only its place in the source is shown.
    std::panic::set_hook(Box::new(|info| {
        if let Some(at) = info.location() {
            let file = at.file().rsplit(['/', '\\']).next().unwrap_or_default();
            eprintln!("E_PANICKED {file}:{}", at.line());
        }
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["seed-host", rest @ ..] = args.as_slice() {
        return seed_host::main(rest).await;
    }
    if let ["rounds", rest @ ..] = args.as_slice() {
        return rounds::main(rest).await;
    }
    let program = match args.as_slice() {
        ["--world", file] => Peer::new(Path::new(file)).map(|p| Program::Peer(Box::new(p))),
        #[cfg(feature = "calls")]
        ["--world", file, "--clock", "wall"] => {
            let peer = Peer::new(Path::new(file)).and_then(Peer::on_wall_clock);
            peer.map(|p| Program::Peer(Box::new(p)))
        }
        #[cfg(feature = "calls")]
        ["third"] => Ok(Program::Third(Box::default())),
        ["client", "--secrets", secrets, "--data", data] => {
            Phone::new(Path::new(secrets), Path::new(data)).map(|p| Program::Phone(Box::new(p)))
        }
        _ => {
            eprintln!(
                "usage: m0-peer --world <file> | m0-peer client --secrets <file> --data <dir>"
            );
            return ExitCode::from(2);
        }
    };
    let mut program = match program {
        Ok(p) => p,
        Err(code) => {
            eprintln!("{code}");
            return ExitCode::FAILURE;
        }
    };
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(text)) = lines.next_line().await {
        let line: Value = serde_json::from_str(&text).unwrap_or_default();
        let op = line["op"].as_str().unwrap_or_default().to_owned();
        // On a task of its own, so that a panic of the test tooling is an answer too.
        let name = op.clone();
        let id = line["id"].clone();
        let done = tokio::spawn(async move {
            let answer = match &mut program {
                Program::Peer(p) => p.run(&name, &line).await,
                Program::Phone(p) => p.run(&name, &line).await,
                #[cfg(feature = "calls")]
                Program::Third(p) => p.run(&name, &line).await,
            };
            (program, answer)
        })
        .await;
        let Ok((back, answer)) = done else {
            println!(
                "{}",
                json!({ "id": id, "op": op, "ok": false, "code": "E_PANICKED" })
            );
            return ExitCode::FAILURE;
        };
        program = back;
        let mut reply = match answer {
            Ok(fields) => fields,
            Err(code) => json!({ "code": code }),
        };
        reply["ok"] = json!(reply.get("code").is_none());
        reply["op"] = json!(op);
        reply["id"] = id;
        println!("{reply}");
    }
    ExitCode::SUCCESS
}
