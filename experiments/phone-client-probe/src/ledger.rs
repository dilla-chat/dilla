//! What a store shows, for the comparison with the other side (row 8 of iphone-test.md): every channel and direct message of
//! it, as `m0-peer`'s ledger has it for one channel. Read on the phone from its own store, and on the Mac by `probe-ledger`.

use std::path::Path;
use std::sync::Arc;

use dilla_client::gateway::frames::Value;
use dilla_client::instances::Instances;
use dilla_client::seams::Keychain;
use dilla_client::store::open_store;
use dilla_client::sync::GroupRow;
use sha2::{Digest, Sha256};

use crate::{KeyStore, Keys, ProbeError, refused};

const PAGE: u32 = 200;

/// The first account of `root`, whose client must be stopped. One line for each message: `<group> <seq> <hash> <state>`. The hash is
/// of the message's id, or of its text when it was edited; the state is `live`, `edited` or `deleted`. No line holds an id
/// or a text. A message this device cannot read has no line, so the comparison misses it.
pub fn lines(root: &Path, keys: &dyn Keychain) -> Result<Vec<String>, &'static str> {
    let list = Instances::load(root).map_err(|_| "E_LIST")?;
    let core = open_store(list.list().first().ok_or("E_NO_ACCOUNT")?, keys);
    let core = core.map_err(|_| "E_STORE")?;
    let groups = GroupRow::decode_all(&core.groups().map_err(|e| e.code)?);
    let mut lines = Vec::new();
    // Kind 0 are channels and direct messages; calls and a server's sounds and pictures have groups of their own.
    for group in groups
        .map_err(|_| "E_DECODE")?
        .iter()
        .filter(|g| g.kind == 0)
    {
        let mut before = 0;
        loop {
            let page = core.timeline(&group.group_id, before, PAGE);
            let page = Value::decode(&page.map_err(|e| e.code)?).map_err(|_| "E_DECODE")?;
            let page = page.as_array().ok_or("E_DECODE")?;
            for row in page {
                lines.extend(line(&group.group_id, row).ok_or("E_DECODE")?);
            }
            let Some(first) = page.first() else { break };
            let first = first.as_array().and_then(|r| r.first()?.as_uint());
            before = first.ok_or("E_DECODE")?;
        }
    }
    Ok(lines)
}

/// One row of `ClientCore::timeline`: `None` when it has another shape, `Some(None)` when this device cannot read it.
fn line(group: &[u8; 16], row: &Value) -> Option<Option<String>> {
    let r = row.as_array().filter(|r| r.len() == 22)?;
    let (seq, status, edited) = (r[0].as_uint()?, r[3].as_uint()?, r[12].as_uint()? > 0);
    let Some(id) = r[9].as_bytes().filter(|_| status != 1) else {
        return Some(None);
    };
    let (of, state) = match (status, edited) {
        (2, _) => (id, "deleted"),
        (_, true) => (r[11].as_text()?.as_bytes(), "edited"),
        _ => (id, "live"),
    };
    Some(Some(format!("{} {seq} {} {state}", hash(group), hash(of))))
}

fn hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// [`lines`] for the phone, after `stop`.
#[uniffi::export]
pub fn ledger(root: String, keys: Arc<dyn KeyStore>) -> Result<Vec<String>, ProbeError> {
    lines(Path::new(&root), &Keys(keys)).map_err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::keychain::MemoryKeychain;
    use dilla_core::cbor::Encoder;
    use dilla_core::client::ClientCore;

    const AT: u64 = 1_800_000_000;

    /// Sends one message as the server would answer it, and answers its id.
    fn send(
        core: &mut ClientCore,
        group: &[u8; 16],
        seq: u64,
        of: Option<&[u8]>,
        body: &str,
    ) -> [u8; 16] {
        let mut request = Encoder::new();
        request.array(4).uint(u64::from(of.is_some())).opt_bytes(of);
        request.text(body).array(0);
        let made = core.send_prepare(group, &request.into_vec(), AT).unwrap();
        let id = Value::decode(&made).unwrap();
        let id = id.as_bytes().or_else(|| id.as_array()?.first()?.as_bytes());
        let id: [u8; 16] = id.unwrap().try_into().unwrap();
        core.send_encrypt(&id).unwrap();
        let mut answer = Encoder::new();
        answer.array(3).uint(seq).bytes(&[7; 32]).uint(AT);
        core.send_confirm(&id, &answer.into_vec()).unwrap();
        id
    }

    /// Two groups, one of them longer than a page: all of both, in order, with what became of each message.
    #[test]
    fn every_group_is_read_to_its_start() {
        let root = std::env::temp_dir().join(format!("probe-ledger-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let keys = MemoryKeychain::new();
        let mut list = Instances::load(&root).unwrap();
        let cfg = list.add("http://127.0.0.1:1/".parse().unwrap()).unwrap();
        let (long, short) = ([4; 16], [5; 16]);
        let last = 2 * u64::from(PAGE) + 50;
        // The Ed25519 base point: a valid public key for the instance's signer.
        let mut signer = [0x66; 32];
        signer[0] = 0x58;
        let mut want = Vec::new();
        {
            let mut core = open_store(&cfg, &keys).unwrap();
            core.signup_begin(&[1; 16]).unwrap();
            core.signup_complete(&[2; 16], "dag", AT, &signer).unwrap();
            for (group, channel) in [(long, [6; 16]), (short, [7; 16])] {
                core.group_create(&group, Some(&[8; 16]), &channel, 1, &signer)
                    .unwrap();
                core.group_registered(&group, 1).unwrap();
            }
            for seq in 1..=last {
                let id = send(&mut core, &long, seq, None, "one of many");
                want.push(format!("{} {seq} {} live", hash(&long), hash(&id)));
            }
            let edited = send(&mut core, &short, 1, None, "before");
            let deleted = send(&mut core, &short, 2, None, "soon gone");
            send(&mut core, &short, 3, Some(&edited), "after");
            core.message_deleted(&short, 2).unwrap();
            want.push(format!("{} 1 {} edited", hash(&short), hash(b"after")));
            want.push(format!("{} 2 {} deleted", hash(&short), hash(&deleted)));
        }
        let mut got = lines(&root, &keys).unwrap();
        assert_eq!(got.len(), want.len());
        // Pages come from the newest to the oldest.
        got.sort();
        want.sort();
        assert_eq!(got, want);
        std::fs::remove_dir_all(root).unwrap();
    }
}
