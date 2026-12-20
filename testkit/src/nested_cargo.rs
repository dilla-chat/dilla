//! A `cargo` command for a test that builds or runs something itself.
//!
//! Cargo gives every test process the per-crate variables of the crate under test
//! (`CARGO_MANIFEST_DIR`, `CARGO_PKG_*`, `CARGO_CRATE_NAME`, ...). A nested `cargo build` that
//! inherits them records them in the fingerprint of every build script that tracks one: `ring`'s
//! build script tracks `CARGO_MANIFEST_DIR`. The next outer `cargo build` then sees a different
//! value, re-runs `ring`'s build script and rebuilds everything above it, the vendored webrtc C++
//! build included (about 40 minutes), and the outer and nested builds keep invalidating each other.
//! [`command`] removes those variables and keeps the user's real cargo configuration
//! (`CARGO`, `CARGO_HOME`, `CARGO_TARGET_DIR`, `CARGO_BUILD_*`, `RUSTFLAGS`, `CC`, ...).
//!
//! `dilla-parity` carries a copy of this (`clients/desktop/parity/src/driver.rs`): it has no
//! dependency on the testkit, and gains none for a helper this small. Keep the two in step.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Whether cargo sets `name` for a running test, build script or `cargo run` child, rather than the
/// user setting it.
fn is_per_crate(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    const EXACT: &[&str] = &[
        "CARGO_MANIFEST_DIR",
        "CARGO_MANIFEST_PATH",
        "CARGO_MANIFEST_LINKS",
        "CARGO_CRATE_NAME",
        "CARGO_BIN_NAME",
        "CARGO_TARGET_TMPDIR",
        "CARGO_PRIMARY_PACKAGE",
        "OUT_DIR",
    ];
    const PREFIXES: &[&str] = &["CARGO_PKG_", "CARGO_BIN_EXE_", "CARGO_CFG_"];
    EXACT.contains(&name) || PREFIXES.iter().any(|p| name.starts_with(p))
}

/// `$CARGO` (or `cargo`) with the per-crate variables of the calling test removed, so a nested build
/// does not invalidate the outer build's cache. See the module docs.
pub fn command() -> Command {
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    for (name, _) in std::env::vars_os() {
        if is_per_crate(&name) {
            cargo.env_remove(name);
        }
    }
    cargo
}

/// Runs `cargo build <args>` ([`command`]) and returns the executable cargo reports for the target named
/// `target_name` (an example, a binary). A test must ask cargo: where an artifact lands is cargo's to decide
/// (newer cargo splits the build directory the test binary runs from off the artifact directory), so a path
/// guessed from `current_exe()` is not reliable. `args` carry the package, target and profile flags, e.g.
/// `["-p", "dilla-media", "--example", "call-peer", "--release"]`; do not pass `build` or `--message-format`.
///
/// # Panics
/// When the build fails or cargo reports no executable for `target_name`.
pub fn build_executable<I, S>(args: I, target_name: &str) -> PathBuf
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let out = command()
        .arg("build")
        .args(args)
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .expect("run cargo build");
    assert!(out.status.success(), "cargo build for {target_name} failed");
    executable_of(&out.stdout, target_name)
        .unwrap_or_else(|| panic!("cargo reported no executable for {target_name}"))
}

/// The last `executable` of a `compiler-artifact` message for `target_name` in cargo's JSON `stdout`.
fn executable_of(stdout: &[u8], target_name: &str) -> Option<PathBuf> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == target_name)
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::{executable_of, is_per_crate};
    use std::ffi::OsStr;

    #[test]
    fn the_executable_is_read_from_cargos_artifact_message() {
        let out = br#"{"reason":"compiler-artifact","target":{"name":"other"},"executable":"/x/other"}
{"reason":"compiler-artifact","target":{"name":"call-peer"},"executable":null}
{"reason":"compiler-artifact","target":{"name":"call-peer"},"executable":"/t/debug/examples/call-peer"}
{"reason":"build-finished","success":true}
not json
"#;
        assert_eq!(
            executable_of(out, "call-peer"),
            Some("/t/debug/examples/call-peer".into())
        );
        assert_eq!(executable_of(out, "missing"), None);
    }

    #[test]
    fn per_crate_variables_go_and_the_users_configuration_stays() {
        for gone in [
            "CARGO_MANIFEST_DIR",
            "CARGO_PKG_VERSION",
            "CARGO_BIN_EXE_dilla-bot-core",
            "CARGO_CRATE_NAME",
            "CARGO_TARGET_TMPDIR",
            "OUT_DIR",
            "CARGO_CFG_TARGET_OS",
        ] {
            assert!(is_per_crate(OsStr::new(gone)), "{gone}");
        }
        for kept in [
            "CARGO",
            "CARGO_HOME",
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_JOBS",
            "CARGO_INCREMENTAL",
            "CARGO_NET_OFFLINE",
            "RUSTFLAGS",
            "CC",
            "CXX",
        ] {
            assert!(!is_per_crate(OsStr::new(kept)), "{kept}");
        }
    }
}
