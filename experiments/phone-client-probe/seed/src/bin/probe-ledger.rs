//! probe-ledger <data folder>: the ledger of a stopped client's store, one line a message (`phone_client_probe::ledger`).
//! The keys come on stdin, `<name> <hex>` a line, as `probe-seed` writes them. Give it a copy of the folder: opening the store
//! brings it up to date, and an older client may still need the original.

use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::Keychain;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root] = &args[..] else {
        panic!("usage: see the top of this file");
    };
    let keys = MemoryKeychain::new();
    for line in std::io::stdin().lines() {
        let line = line.expect("a line");
        let (name, hex) = line.rsplit_once(' ').expect("a name and a key");
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex");
        let secret: Vec<u8> = (0..hex.len()).step_by(2).map(byte).collect();
        keys.set(name, &secret).expect("kept");
    }
    let lines = phone_client_probe::ledger::lines(root.as_ref(), &keys);
    for line in lines.unwrap_or_else(|code| panic!("{code}")) {
        println!("{line}");
    }
}
