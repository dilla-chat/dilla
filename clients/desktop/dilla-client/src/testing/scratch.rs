//! [`ScratchDir`]: the folder a test works in, under `target/` or the temp folder, gone once the test has passed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A folder of one test, removed when it is dropped; kept, and named on stderr, when a failing test drops it, because
/// the store and the logs in it say what went wrong. (A test tells by its own thread's panic: a guard another thread
/// lets go is removed.)
///
/// It must outlive what writes in it: a running client makes its data root again for a pref. So a client started by
/// `testing::host` holds its person's folder itself (`Client::hold_scratch`), and a test that opens one alone (an app's
/// data root) binds it before the app, never to `_`.
#[derive(Debug)]
pub struct ScratchDir(PathBuf);

impl ScratchDir {
    /// `target/<name>-<pid>`, empty.
    pub fn in_target(name: &str) -> Self {
        Self::under(&super::host::repo_root().join("target"), name)
    }

    /// `<temp folder>/<name>-<pid>-<n>`, empty, one for each call. It is the temp folder's real path: on macOS that has a
    /// link in it (`/var`), and the store is never opened through one.
    pub fn in_temp(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut temp = std::env::temp_dir();
        // On Windows the real path has a form of its own that not everything takes.
        if cfg!(unix) {
            temp = temp.canonicalize().expect("the temp folder");
        }
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self::at(temp.join(format!("{name}-{}-{n}", std::process::id())))
    }

    /// `<base>/<name>-<pid>`, empty.
    pub fn under(base: &Path, name: &str) -> Self {
        Self::at(base.join(format!("{name}-{}", std::process::id())))
    }

    /// The folder `path`, empty: what an earlier run left there goes first, whatever it is.
    pub(super) fn at(path: PathBuf) -> Self {
        match std::fs::remove_dir_all(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                panic!("{}: {e}", path.display())
            }
            _ => {}
        }
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Self(path)
    }
}

impl std::ops::Deref for ScratchDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ScratchDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if self.0.exists() {
                eprintln!("the test failed: {} is kept", self.0.display());
            }
            return;
        }
        // A client that was just dropped stops in the background: a file it still makes, or (on Windows) one it still
        // has open, fails a removal, so there are a few.
        for _ in 0..20 {
            match std::fs::remove_dir_all(&self.0) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => return,
            }
        }
        eprintln!("{} could not be removed", self.0.display());
    }
}

#[cfg(test)]
mod tests {
    use super::ScratchDir;

    #[test]
    fn a_passing_test_s_folder_goes_and_a_failing_one_s_stays() {
        let passed = ScratchDir::in_target("scratch-dir-passed");
        std::fs::write(passed.join("store.db"), "x").unwrap();
        let path = passed.to_path_buf();
        drop(passed);
        assert!(!path.exists());

        let failed = std::thread::spawn(|| {
            let dir = ScratchDir::in_target("scratch-dir-failed");
            std::fs::write(dir.join("store.db"), "x").unwrap();
            std::panic::panic_any(dir.to_path_buf());
        });
        let path = *failed
            .join()
            .unwrap_err()
            .downcast::<std::path::PathBuf>()
            .unwrap();
        assert!(path.join("store.db").exists());

        // The next run starts empty.
        let again = ScratchDir::at(path.clone());
        assert_eq!(std::fs::read_dir(&again).unwrap().count(), 0);
        drop(again);
        assert!(!path.exists());
    }
}
