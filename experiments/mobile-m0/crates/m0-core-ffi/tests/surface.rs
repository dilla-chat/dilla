//! What crosses to Swift and Kotlin: a code for every failure, a panic included, and nothing else.

use dilla_core::client::ClientError;
use m0_core_ffi::{HeaderMode, LockMode, M0Core, M0Error, short_hash};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// An open, empty store in a folder of its own, deleted with it.
struct Open {
    core: Arc<M0Core>,
    dir: PathBuf,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.core.shut();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open() -> Open {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("m0-surface-{}-{n}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("store.db").to_str().unwrap().to_owned();
    let core = M0Core::open(
        path,
        vec![0x5a; 32],
        None,
        HeaderMode::Encrypted,
        LockMode::None,
    )
    .unwrap();
    Open { core, dir }
}

fn code<T>(result: Result<T, M0Error>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(M0Error::Core { code }) => code,
    }
}

#[cfg(feature = "panic-test")]
#[test]
fn a_panic_becomes_an_error_and_poisons_the_handle() {
    let s = open();
    assert_eq!(code(s.core.panic_now()), "E_PANICKED");
    assert_eq!(code(s.core.groups()), "E_CORE_POISONED");
    assert_eq!(code(s.core.shut()), "ok");
    assert_eq!(code(s.core.shut()), "ok");
}

#[cfg(feature = "panic-test")]
#[test]
fn a_panic_prints_a_code_and_not_its_text() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["the_child_panics", "--exact", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let (stdout, stderr) = (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    );
    assert_eq!(stderr.trim(), "E_PANICKED");
    for output in [stdout, stderr] {
        assert!(!output.contains(m0_core_ffi::PANIC_TEXT));
    }
}

#[cfg(feature = "panic-test")]
#[test]
#[ignore = "a_panic_prints_a_code_and_not_its_text runs it as a process of its own"]
fn the_child_panics() {
    let s = open();
    assert_eq!(code(s.core.panic_now()), "E_PANICKED");
}

#[test]
fn an_error_carries_only_its_code() {
    let s = open();
    let error = s
        .core
        .with_client(|_| -> Result<(), ClientError> {
            Err(ClientError {
                code: "E_CORE_STATE",
                detail: "a-detail-that-stays-here".to_owned(),
            })
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "E_CORE_STATE");
    assert!(!format!("{error:?}").contains("a-detail-that-stays-here"));
    let M0Error::Core { code } = error;
    assert_eq!(code, "E_CORE_STATE");
}

#[test]
fn an_id_of_the_wrong_length_is_refused() {
    let s = open();
    for wrong in [0, 15, 17] {
        let id = vec![7; wrong];
        assert_eq!(code(s.core.timeline(id.clone(), 0, 50)), "E_INPUT");
        assert_eq!(code(s.core.group_row(id.clone())), "E_INPUT");
        assert_eq!(code(s.core.enrol_begin(id.clone())), "E_INPUT");
        let community = Some(id);
        let refused = s
            .core
            .group_create(vec![7; 16], community, vec![7; 16], 1, vec![7; 32]);
        assert_eq!(code(refused), "E_INPUT");
    }
    // One of the right length reaches the core, which holds no such group.
    assert_eq!(code(s.core.group_row(vec![7; 16])), "ok");
    assert_eq!(short_hash(vec![7]).unwrap().len(), 8);
}

/// Each exported function's name and signature, read from the source as rustfmt writes it.
fn exported() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    // Only this form is read below, so no other may be used.
    let plain = "\n#[uniffi::export]\n";
    for entry in std::fs::read_dir(src).unwrap() {
        let source = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert_eq!(
            source.matches("[uniffi::export").count(),
            source.matches(plain).count()
        );
        for item in source.split(plain).skip(1) {
            // An item at the margin ends at the first closing brace at the margin.
            let item = item.split("\n}").next().unwrap();
            for function in item.split("pub fn ").skip(1) {
                let name = function.split('(').next().unwrap();
                let signature = function.split(" {\n").next().unwrap();
                found.push((name.to_owned(), signature.to_owned()));
            }
        }
    }
    found
}

#[test]
fn every_exported_function_can_fail() {
    let found = exported();
    for (name, signature) in &found {
        assert!(
            signature.contains("-> Result<") && signature.trim_end().ends_with("M0Error>"),
            "{name} cannot fail"
        );
        // Kotlin's generated class has a close() of its own.
        assert_ne!(name, "close");
    }
    // The reader above sees the whole surface (the 55 of the plan, 5 the Swift client could not do without, `reveal`, `panic_now` and the self-test), and what must stay in Rust is not on it.
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    for present in ["open", "shut", "timeline", "outbox", "convert_store"] {
        assert!(names.contains(&present), "{present} was not read");
    }
    assert_eq!(names.len(), 63);
    for inside in ["call_media_epoch", "signup_begin", "signup_complete"] {
        assert!(!names.contains(&inside), "{inside} is exported");
    }
}

#[test]
fn a_store_that_is_shut_answers_that_and_shuts_again() {
    let s = open();
    assert_eq!(code(s.core.shut()), "ok");
    assert_eq!(code(s.core.groups()), "E_CORE_SHUT");
    assert_eq!(code(s.core.shut()), "ok");
}

#[test]
fn a_session_is_decoded_and_its_token_is_asked_for() {
    let s = open();
    assert!(s.core.session().unwrap().is_none());
    // A session belongs to a device that has at least begun to enrol.
    s.core.enrol_begin(vec![7; 16]).unwrap();
    s.core.session_store("a-token".to_owned(), 20, 10).unwrap();
    let session = s.core.session().unwrap().unwrap();
    assert_eq!((session.expires, session.idle_expires), (20, 10));
    assert!(session.token.reveal().unwrap() == "a-token");
    s.core.session_clear().unwrap();
    assert!(s.core.session().unwrap().is_none());
}

/// Kotlin's `toString()` and Swift's `print` of a record show every field.
#[test]
fn no_record_has_a_secret_in_a_field() {
    let source = include_str!("../src/records.rs");
    let mut fields = 0;
    for record in source.split("uniffi::Record)]\n").skip(1) {
        for line in record.split("\n}").next().unwrap().lines() {
            let Some(field) = line.trim().strip_prefix("pub ") else {
                continue;
            };
            fields += 1;
            for secret in ["token", "key", "secret", "password", "nonce"] {
                assert!(
                    !field.contains(secret) || field == "token: Arc<SessionToken>,",
                    "{field}"
                );
            }
        }
    }
    assert!(fields > 50, "only {fields} fields were read");
}
