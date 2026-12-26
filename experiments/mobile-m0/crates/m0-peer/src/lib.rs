//! The desktop side of spike (b): the desktop's own client library as a phone's peer, and the ledger both sides keep.
//! Failures are codes only: no message text, name, id, path or address leaves either program.

#[cfg(feature = "calls")]
pub mod call;
pub mod device;
pub mod ledger;
pub mod peer;
pub mod phone;
pub mod rounds;
pub mod seed_host;

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// What an operation answers: the fields of its JSON line, or a code.
pub type Answer = Result<serde_json::Value, String>;

/// A code fit for a line. Anything that is not made of capitals, digits and underscores may be somebody's text.
pub fn code(raw: &str) -> String {
    let fits = !raw.is_empty()
        && raw.len() <= 48
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if fits { raw } else { "E_OTHER" }.to_owned()
}

/// Writes `bytes` to `path` for this user only (mode 0600), whole or not at all.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(part, path)
}

/// A JSON file, or `E_FILE`.
pub fn read_json(path: &Path) -> Answer {
    let bytes = std::fs::read(path).map_err(|_| "E_FILE")?;
    Ok(serde_json::from_slice(&bytes).map_err(|_| "E_FILE")?)
}
