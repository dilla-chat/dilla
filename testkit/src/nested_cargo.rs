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
//! dependency on the testkit, and gains none for a helper this small. Keep the two in step. It copies [`command`]
//! only: its one executable has a fixed path of its own, so it has no old copies to remove ([`private_copy`]).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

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

/// Runs `cargo build <args>` ([`command`]) and returns a private copy of the executable cargo reports for the target
/// named `target_name` (an example, a binary). A test must ask cargo: where an artifact lands is cargo's to decide
/// (newer cargo splits the build directory the test binary runs from off the artifact directory), so a path guessed
/// from `current_exe()` is not reliable. `args` carry the package, target and profile flags, e.g.
/// `["-p", "dilla-media", "--example", "call-peer", "--release"]`; do not pass `build` or `--message-format`.
///
/// The path returned is a copy ([`private_copy`]), not cargo's own file: any other cargo run that builds the same
/// target (a parallel test's nested build, another process's own `cargo build` under a different environment) re-links cargo's
/// file and removes it for a moment while it does. A test that spawned cargo's path in that moment failed with
/// `NotFound` (desktop-gpui run 50611225824: a browser spec rebuilt `call-peer` while
/// `leaving_while_the_publisher_renegotiates_releases_every_frame_transformer` spawned it). No cargo run touches the
/// copy, so its path stays valid for the whole test process.
///
/// # Panics
/// When the build fails, cargo reports no executable for `target_name`, or the copy cannot be made.
pub fn build_executable<I, S>(args: I, target_name: &str) -> PathBuf
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let mut attempt = 1;
    loop {
        let built = build(&args, target_name);
        match private_copy(&built) {
            Ok(copy) => return copy,
            // Another cargo run removed the file between this build and the copy: build (a no-op then), copy again.
            Err(err) if err.kind() == io::ErrorKind::NotFound && attempt < 3 => attempt += 1,
            Err(err) => panic!("copy {} for {target_name}: {err}", built.display()),
        }
    }
}

fn build(args: &[OsString], target_name: &str) -> PathBuf {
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

/// A copy of the executable `built` that no cargo run replaces or removes: `.testkit-exe-2/<stem>-<len>-<mtime>[.ext]`
/// beside it (inside the target directory, so `cargo clean` removes it). The name is keyed on the build it was copied
/// from, so every test process of one build shares one copy, and a rebuild gets a new name rather than overwriting a
/// copy a running test may still spawn. The copy is written under a unique temporary name and renamed into place, so
/// its path never names a partial file. The source is opened once and its length and time read from that open file,
/// so a rebuild mid-copy cannot mix two builds.
///
/// A copy's age says nothing of whether a running test still spawns it (an old build's copy is reused as is), so a lock
/// says it ([`hold`]): each process holds a shared lock on `<copy>.lock` from before it looks for the copy until it ends,
/// and a process that has just made a new copy removes the older ones nobody holds ([`remove_free_copies`]). The lock
/// files stay: they are empty, and a removed one would let two processes lock two different files of one name. The folder
/// is the second of its kind: a checkout from before the locks uses the copies of `.testkit-exe` without holding them.
fn private_copy(built: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut source = File::open(built)?;
    let meta = source.metadata()?;
    let mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let stem = built
        .file_stem()
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "an executable has a file name")
        })?
        .to_string_lossy();
    let ext = built
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let dir = built
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".testkit-exe-2");
    fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{stem}-{}-{mtime}{ext}", meta.len()));
    // Before the look: a copy that is there once the lock is held stays there.
    let held = hold(&dest)?;
    if fs::metadata(&dest).is_ok_and(|m| m.len() == meta.len()) {
        return Ok(dest);
    }
    let tmp = with_suffix(
        &dest,
        &format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ),
    );
    let written = (|| {
        let mut out = File::create(&tmp)?;
        io::copy(&mut source, &mut out)?;
        out.set_permissions(meta.permissions())?;
        out.sync_all()
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        // Windows renames over no file a parallel process runs: that file is this same build's copy.
        if !fs::metadata(&dest).is_ok_and(|m| m.len() == meta.len()) {
            return Err(err);
        }
    }
    if held {
        remove_free_copies(&dir, &stem, &ext);
    }
    Ok(dest)
}

/// `path` with `suffix` behind its whole file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Takes the shared lock of the copy `dest` for the rest of this process, once. The file is kept open on purpose: the
/// system gives the lock back when the process ends, however it ends. It waits only while another process removes this
/// very copy. Answers whether it has the lock: a file system may refuse a shared one and still give an exclusive one, so a
/// process that holds nothing removes nothing ([`private_copy`]).
fn hold(dest: &Path) -> io::Result<bool> {
    static HELD: Mutex<Option<HashMap<PathBuf, File>>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let held = held.get_or_insert_default();
    if held.contains_key(dest) {
        return Ok(true);
    }
    let lock = open_lock(&with_suffix(dest, LOCK))?;
    let locked = lock.lock_shared().is_ok();
    if locked {
        held.insert(dest.to_owned(), lock);
    }
    Ok(locked)
}

const LOCK: &str = ".lock";

/// The lock file, open for reading and writing: NFS emulates these locks with byte ranges, where a shared lock needs a file
/// open for reading and an exclusive one a file open for writing.
fn open_lock(path: &Path) -> io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

/// Removes every copy of `stem` whose lock no process holds, and what a process that died while it copied left of it.
/// This process's own copies are held, the new one too. A copy without a lock file is not touched: it is from before the
/// locks, and nothing says whether it is in use. Nothing here is an error: a copy that cannot go now (Windows keeps the
/// file of a running program, which can outlive the test that started it) goes when the next build makes its copy.
fn remove_free_copies(dir: &Path, stem: &str, ext: &str) {
    let names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    for copy in names.iter().filter_map(|name| name.strip_suffix(LOCK)) {
        if !is_copy_of(copy, stem, ext) {
            continue;
        }
        let Ok(lock) = open_lock(&dir.join(format!("{copy}{LOCK}"))) else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        let left = names.iter().filter(|name| {
            name.strip_prefix(copy).is_some_and(|rest| {
                rest.is_empty() || (rest.starts_with('.') && rest.ends_with(".tmp"))
            })
        });
        for name in left {
            let _ = fs::remove_file(dir.join(name));
        }
    }
}

/// Whether `name` is `<stem>-<len>-<mtime><ext>`, so that `call-peer` does not take the copies of `call-peer-x`.
fn is_copy_of(name: &str, stem: &str, ext: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix('-')?.strip_suffix(ext)?.split_once('-'))
        .is_some_and(|(len, mtime)| digits(len) && digits(mtime))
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
    use super::{
        LOCK, executable_of, hold, is_copy_of, is_per_crate, open_lock, private_copy, with_suffix,
    };
    use std::ffi::OsStr;
    use std::fs;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};

    /// A fresh directory under the temporary directory, for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("testkit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// cargo re-links its file (removes it, writes a new one) while a test holds the path: the test's copy stays, with
    /// the old build in it, and the rebuild gets a copy of its own.
    #[test]
    fn a_copy_outlives_a_rebuild_of_its_source() {
        let dir = scratch("rebuild");
        let built = dir.join("call-peer");
        fs::write(&built, b"build one").unwrap();
        let first = private_copy(&built).unwrap();
        assert_ne!(first, built);
        fs::remove_file(&built).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"build one");
        fs::write(&built, b"build two, longer").unwrap();
        let second = private_copy(&built).unwrap();
        assert_ne!(second, first);
        assert_eq!(fs::read(&first).unwrap(), b"build one");
        assert_eq!(fs::read(&second).unwrap(), b"build two, longer");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A copy over a day old that a new test process reuses stays when another build's copy is made (#293 review: an
    /// age-based prune removed the reused path from under the test).
    #[test]
    fn a_reused_old_copy_survives_the_next_builds_copy() {
        let dir = scratch("aged");
        let built = dir.join("call-peer");
        fs::write(&built, b"build one").unwrap();
        let first = private_copy(&built).unwrap();
        let two_days_ago =
            std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        fs::File::options()
            .write(true)
            .open(&first)
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
        assert_eq!(
            private_copy(&built).unwrap(),
            first,
            "the old copy is reused"
        );
        fs::remove_file(&built).unwrap();
        fs::write(&built, b"build two, longer").unwrap();
        let second = private_copy(&built).unwrap();
        assert_ne!(second, first);
        assert_eq!(fs::read(&first).unwrap(), b"build one");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Parallel test processes (threads here) of one build share one copy, and each gets a path that exists and holds
    /// the whole file, never a partial copy; no temporary file is left behind.
    #[test]
    fn parallel_copies_of_one_build_share_one_whole_file() {
        let dir = scratch("parallel");
        let built = dir.join("call-peer");
        let body = vec![7u8; 4 << 20];
        fs::write(&built, &body).unwrap();
        let paths: Vec<PathBuf> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| s.spawn(|| private_copy(&built).unwrap()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for path in &paths {
            assert_eq!(path, &paths[0]);
            assert_eq!(fs::read(path).unwrap(), body);
        }
        let mut names: Vec<_> = fs::read_dir(paths[0].parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        assert_eq!(names, [paths[0].clone(), with_suffix(&paths[0], LOCK)]);
        fs::remove_dir_all(&dir).unwrap();
    }

    const HOLD_COPY_OF: &str = "DILLA_TESTKIT_HOLD_COPY_OF";

    /// The other process of the two tests below, which run it from this test binary: it takes a copy of the file
    /// `HOLD_COPY_OF` names, says its path and lives until it is killed. Without the variable it does nothing.
    #[test]
    #[ignore = "a helper process of the lock tests, which start it themselves"]
    fn holds_a_copy_until_killed() {
        let Some(built) = std::env::var_os(HOLD_COPY_OF) else {
            return;
        };
        println!(
            "\ncopy {}",
            private_copy(Path::new(&built)).unwrap().display()
        );
        std::thread::sleep(std::time::Duration::from_secs(120));
    }

    /// Another process that holds a copy of `built`, and that copy's path.
    fn another_process_holds(built: &Path) -> (Child, PathBuf) {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "nested_cargo::tests::holds_a_copy_until_killed"])
            .args(["--ignored", "--nocapture"])
            .env(HOLD_COPY_OF, built)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let copy = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .find_map(|line| Some(PathBuf::from(line.unwrap().strip_prefix("copy ")?)))
            .expect("the other process says its copy");
        (child, copy)
    }

    /// A new build's copy takes the place of the older ones, but never of one a living process may still spawn.
    #[test]
    fn a_copy_another_process_holds_stays() {
        let dir = scratch("held");
        let built = dir.join("call-peer");
        fs::write(&built, b"build one").unwrap();
        let (mut child, held) = another_process_holds(&built);
        fs::write(&built, b"build two, longer").unwrap();
        let mine = private_copy(&built).unwrap();
        let there = fs::read(&held);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_ne!(mine, held);
        assert_eq!(there.unwrap(), b"build one");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A process that ended, here by a kill, holds nothing: the next build's copy removes its copy and what it left of
    /// an unfinished one. The lock file, a copy from before the locks and another program's copy stay.
    #[test]
    fn a_free_copy_goes_when_the_next_build_makes_its_own() {
        let dir = scratch("free");
        let built = dir.join("call-peer");
        fs::write(&built, b"build one").unwrap();
        let (mut child, free) = another_process_holds(&built);
        child.kill().unwrap();
        child.wait().unwrap();
        let unfinished = with_suffix(&free, ".4711.0.tmp");
        let anothers = with_suffix(&free, "9.4711.0.tmp");
        let copies = free.parent().unwrap();
        let unlocked = copies.join("call-peer-7-7");
        let other = copies.join("call-peer-x-7-7");
        for file in [
            &unfinished,
            &anothers,
            &unlocked,
            &other,
            &with_suffix(&other, LOCK),
        ] {
            fs::write(file, b"").unwrap();
        }
        assert!(free.exists(), "nothing was removed before a new copy");
        fs::write(&built, b"build two, longer").unwrap();
        let mine = private_copy(&built).unwrap();
        assert_eq!(fs::read(&mine).unwrap(), b"build two, longer");
        assert!(!free.exists() && !unfinished.exists());
        for stays in [&with_suffix(&free, LOCK), &anothers, &unlocked, &other] {
            assert!(stays.exists(), "{}", stays.display());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Over NFS a shared lock needs the file open for reading and an exclusive one for writing.
    #[test]
    fn a_lock_file_is_open_for_reading_and_writing_and_the_lock_is_answered() {
        let dir = scratch("lock");
        let copy = dir.join("call-peer-1-1");
        let mut lock = open_lock(&with_suffix(&copy, LOCK)).unwrap();
        lock.write_all(b"").unwrap();
        assert_eq!(lock.read(&mut [0]).unwrap(), 0);
        assert!(hold(&copy).unwrap() && hold(&copy).unwrap());
        assert!(lock.try_lock().is_err(), "held by this process");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_is_known_by_its_whole_name() {
        assert!(is_copy_of("call-peer-12-34", "call-peer", ""));
        assert!(is_copy_of("call-peer-12-34.exe", "call-peer", ".exe"));
        for other in [
            "call-peer-x-12-34",
            "call-peer-12",
            "call-peer-12-",
            "call-peer-12-34.exe",
            "call-peer",
        ] {
            assert!(!is_copy_of(other, "call-peer", ""), "{other}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_copy_keeps_the_executable_bit_and_a_missing_source_is_not_found() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let built = dir.join("call-peer");
        fs::write(&built, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&built, fs::Permissions::from_mode(0o755)).unwrap();
        let copy = private_copy(&built).unwrap();
        assert_eq!(
            fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let err = private_copy(&dir.join("gone")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        fs::remove_dir_all(&dir).unwrap();
    }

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
