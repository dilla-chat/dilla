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
//! The builds are not assumed: the test reads every `cargo build -p <crate> --release` line out of
//! `.github/workflows` and resolves each package with exactly the feature flags that line passes, so a
//! release job that adds `--features dilla-client/testing-host` or `--all-features` is caught here.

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
    tree_with(package, &[])
}

/// `tree`, with the extra feature flags a build passes (`--features x`, `--no-default-features`).
fn tree_with(package: &str, flags: &[String]) -> String {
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
        .args(flags)
        .output()
        .expect("run cargo tree");
    assert!(
        out.status.success(),
        "cargo tree -p {package} {flags:?} failed: {}",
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

/// The positive control for `links_testkit`: dilla-client's `testing-host` feature is a normal optional
/// dependency on dilla-testkit, so with it on, the package really links the testkit (and enables
/// dilla-core/testkit). If a `cargo tree` output change stopped `links_testkit` matching, the
/// "links dilla-testkit" half of the guard would pass for ever; this fails instead.
#[test]
fn the_link_and_feature_patterns_match_a_crate_that_really_links_the_testkit() {
    let flags = ["--features".to_string(), "testing-host".to_string()];
    let tree = tree_with("dilla-client", &flags);
    assert!(
        links_testkit(&tree),
        "dilla-client with `testing-host` links dilla-testkit; the cargo tree pattern is stale"
    );
    assert!(
        enables_testkit(&tree),
        "dilla-client with `testing-host` enables dilla-core/testkit; the cargo tree pattern is stale"
    );
    // And without the feature it does not, so the control is not matching everything.
    let plain = tree_with("dilla-client", &[]);
    assert!(!links_testkit(&plain) && !enables_testkit(&plain));
}

/// One release build as a workflow spells it.
#[derive(Debug)]
struct ReleaseBuild {
    file: String,
    package: String,
    /// The `--features`, `-F` and `--no-default-features` flags, as `cargo tree` takes them.
    flags: Vec<String>,
}

const WORKFLOWS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows");

/// The workflow files that exist only to ship (every line of them is a release step).
const RELEASE_WORKFLOWS: &[&str] = &[
    "release.yml",
    "desktop-gpui-release.yml",
    "desktop-gpui-sign.yml",
];

fn workflow_files() -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(WORKFLOWS).expect("read .github/workflows") {
        let path = entry.expect("workflow entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("yml") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).expect("read workflow");
            files.push((name, text));
        }
    }
    files.sort();
    files
}

/// Every `cargo build -p <crate> ... --release` line in every workflow, except the ones that build
/// dilla-testkit itself (a CI-only check that it compiles in release). Comment lines are skipped.
fn release_builds() -> Vec<ReleaseBuild> {
    let mut builds = Vec::new();
    for (file, text) in workflow_files() {
        for line in text.lines() {
            let line = line.trim_start();
            if line.starts_with('#') {
                continue;
            }
            let Some(at) = line.find("cargo build ") else {
                continue;
            };
            let tokens: Vec<&str> = line[at..].split_whitespace().collect();
            if !tokens.contains(&"--release") {
                continue;
            }
            let Some(p) = tokens.iter().position(|t| *t == "-p") else {
                continue;
            };
            let package = tokens[p + 1].to_string();
            if package == "dilla-testkit" {
                continue;
            }
            let mut flags = Vec::new();
            let mut i = 0;
            while i < tokens.len() {
                match tokens[i] {
                    "--features" | "-F" => {
                        flags.push("--features".to_string());
                        flags.push(tokens[i + 1].to_string());
                        i += 1;
                    }
                    t if t.starts_with("--features=") => {
                        flags.push("--features".to_string());
                        flags.push(t["--features=".len()..].to_string());
                    }
                    "--no-default-features" => flags.push("--no-default-features".to_string()),
                    _ => {}
                }
                i += 1;
            }
            builds.push(ReleaseBuild {
                file: file.clone(),
                package,
                flags,
            });
        }
    }
    builds
}

#[test]
fn every_release_build_in_the_workflows_resolves_without_the_testkit() {
    let builds = release_builds();
    // The parse must find what ships, or an edit to the workflows could empty this test.
    for shipped in ["dilla-desktop", "dilla-bot-core", "dilla-core-wasi"] {
        assert!(
            builds.iter().any(|b| b.package == shipped),
            "no `cargo build -p {shipped} --release` found in .github/workflows; the parser is stale"
        );
    }
    for build in &builds {
        assert!(
            SHIPPING.contains(&build.package.as_str()),
            "{}: a release build of `{}`, which this guard does not list as shipping; add it to SHIPPING",
            build.file,
            build.package
        );
        let tree = tree_with(&build.package, &build.flags);
        assert!(
            !enables_testkit(&tree),
            "{}: `cargo build -p {} --release {:?}` builds dilla-core with the test-only `testkit` feature",
            build.file,
            build.package,
            build.flags
        );
        assert!(
            !links_testkit(&tree),
            "{}: `cargo build -p {} --release {:?}` links dilla-testkit",
            build.file,
            build.package,
            build.flags
        );
    }
}

#[test]
fn no_release_workflow_turns_on_all_features_or_testing_host() {
    for (file, text) in workflow_files() {
        let release_only = RELEASE_WORKFLOWS.contains(&file.as_str());
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with('#') {
                continue;
            }
            // A release-only workflow may not mention either anywhere; in the others, a `--release`
            // cargo build (the shipping form) or a wasm-pack build may not.
            let release_line = release_only
                || (code.contains("cargo build") && code.contains("--release"))
                || code.contains("wasm-pack build");
            if !release_line {
                continue;
            }
            assert!(
                !code.contains("--all-features") && !code.contains("testing-host"),
                "{file}:{}: a release step enables every feature or `testing-host`: {code}",
                n + 1
            );
            // wasm-pack builds dilla-core-wasm; it takes no features at all.
            assert!(
                !(code.contains("wasm-pack build") && code.contains("--features")),
                "{file}:{}: wasm-pack builds dilla-core-wasm with extra features: {code}",
                n + 1
            );
        }
    }
}
