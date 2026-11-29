//! dilla-core's `testkit` feature is for this crate alone: it adds test hooks
//! (`DillaGroup::requeue_member_removes_last`) and the long-lived builders the committed MLS
//! fixtures are generated with (`build_fixture_key_package`, `DillaGroup::create_fixture`,
//! `FIXTURE_LIFETIME_SECS`). No shipping crate may turn it on, or link this crate, through a
//! normal or build dependency. Dev-dependencies are fine: they never reach a release binary.
//!
//! The feature cannot be refused with a `compile_error!` on release builds, because CI builds this
//! crate itself with `--release` (`cargo build -p dilla-testkit --release`). And a workspace-wide
//! `cargo build` unifies the feature into every member anyway, which is why the fixture builders
//! are separate functions that no production path calls: `build_key_package` and
//! `DillaGroup::create` keep their production lifetimes with the feature on
//! (dilla-core `production_leaf_lifetimes_ignore_the_testkit_feature`). This test guards the other
//! half: what each shipping package resolves when it is built on its own, as release CI builds it.

/// Every workspace package that ships, or is linked into something that ships.
const SHIPPING: &[&str] = &[
    "dilla-desktop",
    "dilla-desktop-ui",
    "dilla-client",
    "dilla-media",
    "dilla-bot-core",
    "dilla-core-wasm",
    "dilla-core-wasi",
];

/// `cargo tree` for one package: its normal and build dependencies on every target, with the
/// features each one is built with, one `<crate> feature "<name>"` line per enabled feature.
fn tree(package: &str) -> String {
    let out = dilla_testkit::nested_cargo::command()
        .args([
            "tree",
            "--locked",
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml"),
            "-p",
            package,
            "-e",
            "normal,build,features",
            "--target",
            "all",
            "--prefix",
            "none",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        out.status.success(),
        "cargo tree -p {package} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("cargo tree prints UTF-8")
}

fn enables_testkit(tree: &str) -> bool {
    tree.lines()
        .any(|l| l.trim_start().starts_with("dilla-core feature \"testkit\""))
}

fn links_testkit(tree: &str) -> bool {
    tree.lines()
        .any(|l| l.trim_start().starts_with("dilla-testkit "))
}

#[test]
fn no_shipping_crate_enables_the_dilla_core_testkit_feature() {
    // The control: this crate does enable it, so a pattern that matched nothing would fail here.
    assert!(
        enables_testkit(&tree("dilla-testkit")),
        "the testkit enables dilla-core/testkit; the cargo tree pattern is stale"
    );
    for package in SHIPPING {
        let tree = tree(package);
        assert!(
            !enables_testkit(&tree),
            "{package} builds dilla-core with the test-only `testkit` feature"
        );
        assert!(
            !links_testkit(&tree),
            "{package} links dilla-testkit through a normal or build dependency"
        );
    }
}
