//! Screen fixtures on disk: `fixtures/<area>/<state>[-b].json` (the schema of `dilla_client::testing::spec`), the
//! reference PNG `references/<os>/<area>/<state>[-b]-2x.png` and its optional sidecar `<state>[-b].shot.json`.

use std::path::{Path, PathBuf};

pub use dilla_client::testing::spec::{
    ScreenFixture, Shot, SpecError, Step, WorldSpec, derive_id, digest, ids_line, validate_chord,
};

use crate::Os;

/// A fixture read from disk, with where its reference and sidecar live.
#[derive(Clone, Debug)]
pub struct LoadedFixture {
    pub fixture: ScreenFixture,
    pub path: PathBuf,
    /// SHA-256 of the fixture file's bytes.
    pub digest: String,
    /// `references/<os>/<name>-2x.png`.
    pub reference: PathBuf,
    /// The reference's sidecar, when one was shot with it.
    pub shot_path: Option<PathBuf>,
    pub shot: Option<Shot>,
}

/// Why a fixture on disk is refused.
#[derive(Debug, thiserror::Error)]
pub enum FixtureError {
    #[error("{path}: {reason}")]
    Io { path: String, reason: String },
    #[error("{path}: {source}")]
    Spec { path: String, source: SpecError },
    #[error(
        "{path}: the fixture's name `{name}` does not match where the file is (`<fixtures>/{name}.json`)"
    )]
    Name { path: String, name: String },
    #[error("{path}: not a sidecar: {reason}")]
    Shot { path: String, reason: String },
}

/// The directory name of `os` under `references/`.
pub fn os_dir(os: Os) -> &'static str {
    match os {
        Os::Linux => "linux",
        Os::MacOs => "macos",
        Os::Windows => "windows",
    }
}

/// The directory under `references` that holds `name`'s reference on `os`. macOS compares against the Linux web
/// references (decision D-A of the macOS CI plan, with macOS-measured tolerances): `references/macos/<name>` when there
/// is one (the GPUI-only frames, blessed on macOS), else `references/linux/<name>`.
pub fn reference_dir(references: &Path, os: Os, name: &str) -> std::path::PathBuf {
    let own = references.join(os_dir(os));
    if os == Os::MacOs && !own.join(format!("{name}-2x.png")).exists() {
        return references.join(os_dir(Os::Linux));
    }
    own
}

/// Reads and validates the fixture at `path`, which must sit at `<parity>/fixtures/<name>.json`.
pub fn load(path: &Path, os: Os) -> Result<LoadedFixture, FixtureError> {
    let shown = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|e| FixtureError::Io {
        path: shown.clone(),
        reason: e.to_string(),
    })?;
    let fixture = ScreenFixture::parse(&text).map_err(|source| FixtureError::Spec {
        path: shown.clone(),
        source,
    })?;
    // `<parity>/fixtures/<area>/<state>.json`: two levels up is the fixtures directory.
    let name_ok = path.with_extension("").ends_with(Path::new(&fixture.name));
    let parity = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .filter(|_| name_ok);
    let Some(parity) = parity else {
        return Err(FixtureError::Name {
            path: shown,
            name: fixture.name.clone(),
        });
    };
    let base = reference_dir(&parity.join("references"), os, &fixture.name);
    let reference = base.join(format!("{}-2x.png", fixture.name));
    let sidecar = base.join(format!("{}.shot.json", fixture.name));
    let (shot_path, shot) = if sidecar.exists() {
        let raw = std::fs::read_to_string(&sidecar).map_err(|e| FixtureError::Io {
            path: sidecar.display().to_string(),
            reason: e.to_string(),
        })?;
        let shot = serde_json::from_str::<Shot>(&raw).map_err(|e| FixtureError::Shot {
            path: sidecar.display().to_string(),
            reason: e.to_string(),
        })?;
        (Some(sidecar), Some(shot))
    } else {
        (None, None)
    };
    Ok(LoadedFixture {
        digest: digest(text.as_bytes()),
        fixture,
        path: path.to_owned(),
        reference,
        shot_path,
        shot,
    })
}

/// Reads and validates a fixture wherever it is (a test's variant in a temp directory): no reference, no sidecar.
pub fn load_unchecked(path: &Path) -> Result<ScreenFixture, FixtureError> {
    let shown = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|e| FixtureError::Io {
        path: shown.clone(),
        reason: e.to_string(),
    })?;
    ScreenFixture::parse(&text).map_err(|source| FixtureError::Spec {
        path: shown,
        source,
    })
}

/// A test's variant of a fixture: a copy with an edit to its JSON (another window size, another route), in a new
/// directory that only this value's drop removes.
///
/// No two variants share a directory, whatever fixture and edit they are made from: tests that run at the same time
/// never write, clear or read each other's copy. Keep the variant until the app that reads it has ended (bind it before
/// the [`crate::Driver`], so it drops after it).
///
/// It replaces a scratch directory named after the fixture, the window size and the process id, which every call
/// cleared before it wrote. Three tests of `dilla-desktop/tests/reactions.rs` asked for the same one at the same time,
/// and on Windows the app of one read its fixture while another test had the directory removed
/// (`the_composer_grid_stays_in_the_smallest_window`, 2026-12-24: "The system cannot find the path specified").
#[derive(Debug)]
pub struct Variant {
    path: PathBuf,
    /// The copy's directory, removed with it when this drops.
    _dir: tempfile::TempDir,
}

impl Variant {
    /// Copies the fixture at `source`, with `edit` applied to its JSON, into a new directory under the same file name.
    ///
    /// # Panics
    ///
    /// When `source` does not read as JSON or the copy cannot be written (a test's set-up).
    pub fn of(source: &Path, edit: impl FnOnce(&mut serde_json::Value)) -> Self {
        let text =
            std::fs::read_to_string(source).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
        let mut json: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
        edit(&mut json);
        let dir = tempfile::tempdir().expect("a directory for the fixture variant");
        // In a folder of its area's name, which its own name must match ([`load`]).
        let area = source.parent().and_then(Path::file_name);
        let area = dir.path().join(area.expect("the fixture's area"));
        std::fs::create_dir(&area).expect("a folder for the fixture variant");
        let path = area.join(source.file_name().expect("the fixture's file name"));
        let bytes = serde_json::to_vec_pretty(&json).expect("the variant is JSON");
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Self { path, _dir: dir }
    }

    /// Where the copy is: the path [`crate::Driver::launch_fixture`] takes.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture the tests copy: the one three tests of `dilla-desktop/tests/reactions.rs` resize to the smallest
    /// window.
    fn source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/reactions/emoji-grid.json")
    }

    /// The edit those three tests make.
    fn smallest_window(spec: &mut serde_json::Value) {
        spec["window"] = serde_json::json!([900, 600]);
    }

    /// The window of the copy on disk, read the way the app reads its fixture: one `read_to_string` of the path.
    fn window_on_disk(variant: &Variant) -> (u32, u32) {
        let text = std::fs::read_to_string(variant.path())
            .unwrap_or_else(|e| panic!("{}: {e}", variant.path().display()));
        ScreenFixture::parse(&text)
            .unwrap_or_else(|e| panic!("{}: {e}", variant.path().display()))
            .window
    }

    #[test]
    fn a_variant_is_the_fixture_with_the_edit_under_the_same_file_name() {
        let variant = Variant::of(&source(), smallest_window);
        assert_eq!(variant.path().file_name(), source().file_name());
        let fixture = load_unchecked(variant.path()).expect("the copy is a fixture");
        assert_eq!(fixture.name, "reactions/emoji-grid");
        assert_eq!(fixture.window, (900, 600));
        assert!(
            load(variant.path(), Os::current()).is_ok(),
            "and it is where its name says"
        );
    }

    #[test]
    fn two_variants_of_one_fixture_and_edit_have_a_directory_each() {
        let first = Variant::of(&source(), smallest_window);
        let second = Variant::of(&source(), smallest_window);
        assert_ne!(
            first.path().parent(),
            second.path().parent(),
            "the same fixture with the same edit, twice in one process: a directory each"
        );
        assert_eq!(window_on_disk(&first), (900, 600));
        assert_eq!(window_on_disk(&second), (900, 600));
    }

    /// Whether the directory is gone after the drop is `tempfile`'s to keep and is not asserted: on Windows a scanner
    /// that holds the new file open can delay it.
    #[test]
    fn a_variant_outlives_a_later_one_of_the_same_fixture_and_its_drop() {
        let first = Variant::of(&source(), smallest_window);
        // What a reader of the first copy would lose if a later variant cleared the directory: a file beside it.
        let beside = first.path().with_file_name("still-here");
        std::fs::write(&beside, b"1").expect("a file beside the copy");
        let second = Variant::of(&source(), smallest_window);
        assert!(
            beside.exists(),
            "a later variant leaves the first one's directory alone"
        );
        drop(second);
        assert!(beside.exists(), "and so does its drop");
        assert_eq!(window_on_disk(&first), (900, 600));
    }

    /// The race of the Windows flake, with threads for the tests and a read for each app: every reader finds its copy,
    /// whole, while the other tests make and drop the same variant.
    #[test]
    fn a_reader_finds_its_variant_whole_while_other_tests_make_the_same_one() {
        std::thread::scope(|tests| {
            for _ in 0..4 {
                tests.spawn(|| {
                    for _ in 0..50 {
                        let variant = Variant::of(&source(), smallest_window);
                        for _ in 0..4 {
                            assert_eq!(window_on_disk(&variant), (900, 600));
                        }
                    }
                });
            }
        });
    }
}
