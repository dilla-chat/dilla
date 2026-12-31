//! The phone engine against a real test host, through its own surface only, with the desktop's client on the other side.
//! Needs `dilla-testhost` and the WASI core (`DILLA_TESTHOST`, `DILLA_CORE_WASI`; see dilla-client's testing/host.rs), so it
//! runs only when asked: `cargo test --test live -- --ignored`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::state::{ChannelId, UserId};
use dilla_client::testing::host::{PASSWORD, community, sign_up, start, start_host};
use phone_engine::{
    ConversationView, Engine, Enrolled, KeyStore, KeyStoreError, MessageView, Owed, Phase,
    PhoneClient, RowView,
};

/// The phone's key store, in memory; deletes fail while the flag is set.
#[derive(Default)]
struct Keys(
    Mutex<HashMap<String, Vec<u8>>>,
    std::sync::atomic::AtomicBool,
);

impl KeyStore for Keys {
    fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError> {
        Ok(self.0.lock().unwrap().get(&account).cloned())
    }
    fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().insert(account, secret);
        Ok(())
    }
    fn delete(&self, account: String) -> Result<(), KeyStoreError> {
        if self.1.load(std::sync::atomic::Ordering::Acquire) {
            return Err(KeyStoreError::Unavailable);
        }
        self.0.lock().unwrap().remove(&account);
        Ok(())
    }
}

/// Waits, as a phone's loop does, until `holds` is true of the client.
fn until<T>(
    phone: &PhoneClient,
    what: &str,
    mut holds: impl FnMut(&PhoneClient) -> Option<T>,
) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(found) = holds(phone) {
            return found;
        }
        assert!(Instant::now() < end, "waited a minute for {what}");
        phone.next_change(500).expect("a running client");
    }
}

fn messages(view: &ConversationView) -> Vec<&MessageView> {
    view.rows
        .iter()
        .filter_map(|r| match r {
            RowView::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn texts(phone: &PhoneClient, conversation: &str) -> Vec<String> {
    let view = phone.conversation(conversation.to_owned(), 60).unwrap();
    view.map(|v| messages(&v).iter().map(|m| m.text.clone()).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_phone_is_added_with_the_recovery_key_reads_writes_and_stays_signed_in() {
    let host = start_host("phone-engine-live", "127.0.0.1:0", None);
    let mut ada = sign_up(&host, &host.invites[0], "ada", "Ada", "phone-engine").await;
    let bo = sign_up(&host, &host.invites[0], "bob", "Bo", "phone-engine").await;
    community(&host, &ada, "Rota", &[&bo]);
    let bo_desk = start(&bo).await;
    let code = ada.next_code(&host);

    let root = tempdir("phone-engine-live");
    let keys = Arc::new(Keys::default());
    let public = host.public.clone();
    let (ada_name, ada_key, ada_user) =
        (ada.username.clone(), ada.recovery_key.clone(), ada.user_id);
    let (phone_root, phone_keys) = (root.clone(), keys.clone());
    // The engine blocks, as it does on a phone's own thread.
    let (engine, instance, phone) = tokio::task::spawn_blocking(move || {
        let engine = Engine::open(phone_root, phone_keys, true).unwrap();
        assert!(engine.instances().unwrap().is_empty());
        let flow = engine.sign_in(public).unwrap();
        assert_eq!(
            flow.login(ada_name.clone(), "wrong".into())
                .unwrap_err()
                .to_string(),
            "E_UNAUTHENTICATED"
        );
        assert_eq!(flow.login(ada_name, PASSWORD.into()).unwrap(), Owed::Code);
        flow.code(code).unwrap();
        assert_eq!(flow.add_device(ada_key).unwrap(), Enrolled::Ready);
        let instance = flow.instance_id();
        flow.end();
        let phone = engine.start(instance.clone()).unwrap();
        (engine, instance, phone)
    })
    .await
    .unwrap();

    // Home: the server and its channel, from the engine.
    let phone2 = phone.clone();
    let general = tokio::task::spawn_blocking(move || {
        let phone = phone2;
        until(&phone, "ready", |p| {
            (p.status().phase == Phase::Ready).then_some(())
        });
        let home = until(&phone, "the server", |p| {
            let home = p.home();
            (home.loaded && home.servers.iter().any(|s| s.name == "Rota")).then_some(home)
        });
        let server = home.servers.iter().find(|s| s.name == "Rota").unwrap();
        let general = server
            .channels
            .iter()
            .find(|c| c.name == "general")
            .expect("#general");
        phone.open(general.id.clone()).unwrap();
        general.id.clone()
    })
    .await
    .unwrap();

    // What others write comes in while the page is open; what the phone writes reaches them.
    let channel = ChannelId(phone_engine::id16(&general).unwrap());
    bo_desk.open_channel(channel).await.unwrap().unwrap();
    bo_desk
        .send_text(channel, "from bo".into())
        .await
        .unwrap()
        .unwrap();
    let phone2 = phone.clone();
    let general2 = general.clone();
    tokio::task::spawn_blocking(move || {
        until(&phone2, "bo's message", |p| {
            texts(p, &general2)
                .contains(&"from bo".to_owned())
                .then_some(())
        });
        let sent = phone2
            .send(general2.clone(), "from the phone".into(), None)
            .unwrap();
        assert_eq!(sent.len(), 32);
        let view = phone2.conversation(general2.clone(), 60).unwrap().unwrap();
        let own = messages(&view)
            .into_iter()
            .find(|m| m.text == "from the phone")
            .expect("its own row");
        assert!(own.own);
        assert_eq!(own.id.as_deref(), Some(sent.as_str()));
    })
    .await
    .unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let seen = bo_desk
            .state()
            .borrow()
            .timelines
            .get(&channel)
            .is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.body == "from the phone" && i.sender_user == Some(UserId(ada_user)))
            });
        if seen {
            break;
        }
        assert!(Instant::now() < end, "bo never saw the phone's message");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // A direct message from bo is in the phone's list, and can be read and answered.
    bo_desk.dms().start();
    let dm = bo_desk
        .dms()
        .open_dm(UserId(ada_user))
        .await
        .unwrap()
        .unwrap();
    bo_desk
        .dms()
        .send_text(dm, "a word to you".into())
        .await
        .unwrap()
        .unwrap();
    let phone2 = phone.clone();
    tokio::task::spawn_blocking(move || {
        let row = until(&phone2, "the DM", |p| {
            let dms = p.dms(0);
            dms.rows
                .into_iter()
                .find(|r| r.id == dm.hex() && r.last.is_some())
        });
        assert!(!row.is_group);
        assert_eq!(row.people.first().map(|p| p.name.as_str()), Some("Bo"));
        phone2.open(row.id.clone()).unwrap();
        until(&phone2, "the DM's text", |p| {
            texts(p, &row.id)
                .contains(&"a word to you".to_owned())
                .then_some(())
        });
        phone2.send(row.id.clone(), "thanks".into(), None).unwrap();
        assert!(
            phone2
                .conversation(row.id.clone(), 0)
                .unwrap()
                .unwrap()
                .is_dm
        );
    })
    .await
    .unwrap();

    // Stopped and started again: no sign-in, the same account, the conversation still there.
    tokio::task::spawn_blocking(move || {
        phone.stop().unwrap();
        assert_eq!(
            phone.next_change(1_000).unwrap_err().to_string(),
            "E_STOPPED"
        );
        assert_eq!(
            phone.status().phase,
            Phase::Ready,
            "the last state stays readable"
        );
        assert_eq!(
            phone.open(general.clone()).unwrap_err().to_string(),
            "E_STOPPED"
        );
        drop(phone);
        assert_eq!(engine.instances().unwrap().len(), 1);
        let again = engine.start(instance).unwrap();
        until(&again, "ready again", |p| {
            (p.status().phase == Phase::Ready).then_some(())
        });
        assert_eq!(
            again.status().user_id.as_deref(),
            Some(UserId(ada_user).hex().as_str())
        );
        again.open(general.clone()).unwrap();
        until(&again, "the history", |p| {
            texts(p, &general)
                .contains(&"from bo".to_owned())
                .then_some(())
        });
        again.stop().unwrap();
    })
    .await
    .unwrap();
    drop(keys);
    remove_tempdir(&root);
}

/// Every file under `dir`, at any depth.
fn files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                out.extend(files(&path));
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// A phone is lost more often than a desktop: once its device is removed, the engine erases the instance's store and key
/// before it reports `Revoked`, and the next start of the app opens at Start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_revoked_phone_keeps_no_store_and_no_key_and_opens_at_start() {
    revoked("phone-engine-revoked", How::Plain).await;
}

/// An erase the keystore refuses is not hidden: it is said, the instance stays held and unlisted (fail closed), it is
/// never started, and the next listing finishes it once the keystore answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_failed_erase_is_said_kept_owed_and_finished_later() {
    revoked("phone-engine-keyfail", How::FailingKeystore).await;
}

/// The app ends between learning of the removal and the erase: the next open of the engine finishes the erase.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn an_erase_cut_off_by_a_crash_is_finished_at_the_next_open() {
    revoked("phone-engine-crash", How::Crash).await;
}

/// The same while the stopped client still drains, its store open: nothing is erased under it, nothing opens it again
/// meanwhile, and the erase is done once it has closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn an_erase_waits_for_a_draining_store_and_nothing_reopens_it() {
    revoked("phone-engine-draining", How::Draining).await;
}

/// The erase does not rest on the marker: with the marker's write failing, the store and key go all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn an_erase_runs_when_its_marker_cannot_be_written() {
    revoked("phone-engine-nomark", How::MarkerUnwritable).await;
}

/// The marker cannot be written and the store is still open: the erase owed is kept in memory, so the instance stays
/// unlisted, and a later listing does the erase once the store has closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn an_erase_owed_without_a_marker_keeps_the_instance_unlisted_and_is_retried() {
    revoked("phone-engine-nomarkopen", How::MarkerUnwritableStillOpen).await;
}

/// A stop that meets a store still open, then the app ends: the erase was written down before the wait, and the next open
/// does it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_stop_on_a_store_still_open_then_a_crash_is_erased_at_the_next_open() {
    revoked("phone-engine-openstop", How::StillOpenThenCrash).await;
}

/// A marker that cannot be read is owed and blocks: unlisted, never started or signed into, nothing erased, until it reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn an_unreadable_marker_blocks_and_erases_nothing() {
    revoked("phone-engine-unreadable", How::MarkerUnreadable).await;
}

/// A new enrolment after an erase has a nonce of its own, other than the old marker's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_new_enrolment_after_an_erase_has_a_nonce_of_its_own() {
    revoked("phone-engine-reenrol", How::Reenrol).await;
}

/// The phone's instance folder (the one with a store), and its marker's path beside it.
fn instance_dir(root: &str) -> Option<std::path::PathBuf> {
    files(std::path::Path::new(root))
        .into_iter()
        .find(|f| f.ends_with("store.db"))
        .and_then(|f| f.parent().map(std::path::Path::to_path_buf))
}

fn marker_of(dir: &std::path::Path) -> std::path::PathBuf {
    let mut name = dir.file_name().unwrap().to_os_string();
    name.push(".erase-owed");
    dir.with_file_name(name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// The marker's write fails (its temporary file's place is taken by a folder).
    MarkerUnwritable,
    /// The same, and the store reads as open.
    MarkerUnwritableStillOpen,
    /// The store reads as open; the phone stops before any status read saw the removal, then the app ends.
    StillOpenThenCrash,
    /// The app ends before the erase, and the marker cannot be read at the next open.
    MarkerUnreadable,
    /// The app ends before the erase; after the next open erased it, the phone is added again.
    Reenrol,
    Plain,
    /// The store reads as open after the client stopped.
    Draining,
    /// The keystore refuses deletes.
    FailingKeystore,
    /// The app ends after the erase was owed and before it ran.
    Crash,
}

/// A phone of Ada's, removed by her desktop, `how`.
async fn revoked(tag: &str, how: How) {
    let draining = matches!(
        how,
        How::Draining | How::StillOpenThenCrash | How::MarkerUnwritableStillOpen
    );
    let crash = matches!(how, How::Crash | How::MarkerUnreadable | How::Reenrol);
    let host = start_host(tag, "127.0.0.1:0", None);
    let mut ada = sign_up(&host, &host.invites[0], "ada", "Ada", tag).await;
    let ada_desk = start(&ada).await;
    let code = ada.next_code(&host);
    let root = tempdir(tag);
    let keys = Arc::new(Keys::default());
    let (public, name, key) = (
        host.public.clone(),
        ada.username.clone(),
        ada.recovery_key.clone(),
    );
    let (phone_root, phone_keys) = (root.clone(), keys.clone());
    let (engine, phone, instance) = tokio::task::spawn_blocking(move || {
        let engine = Engine::open(phone_root, phone_keys, true).unwrap();
        let flow = engine.sign_in(public).unwrap();
        assert_eq!(flow.login(name, PASSWORD.into()).unwrap(), Owed::Code);
        flow.code(code).unwrap();
        assert_eq!(flow.add_device(key).unwrap(), Enrolled::Ready);
        let instance = flow.instance_id();
        flow.end();
        let phone = engine.start(instance.clone()).unwrap();
        until(&phone, "ready", |p| {
            (p.status().phase == Phase::Ready).then_some(())
        });
        (engine, phone, instance)
    })
    .await
    .unwrap();
    assert!(
        files(std::path::Path::new(&root))
            .iter()
            .any(|f| f.ends_with("store.db")),
        "the phone has a store"
    );
    assert!(!keys.0.lock().unwrap().is_empty(), "and its key");

    phone.hold_store_open(draining);
    keys.1.store(
        how == How::FailingKeystore,
        std::sync::atomic::Ordering::Release,
    );
    engine.crash_before_erase(crash);
    let folder = instance_dir(&root).expect("the instance's folder");
    if matches!(how, How::MarkerUnwritable | How::MarkerUnwritableStillOpen) {
        std::fs::create_dir(marker_of(&folder).with_extension("tmp")).unwrap();
    }
    let again_code = (how == How::Reenrol).then(|| ada.next_code(&host));
    // Ada's desktop removes the phone.
    ada_desk.devices().refresh().await.unwrap().unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    let phone_device = loop {
        let other = ada_desk
            .state()
            .borrow()
            .profile
            .devices
            .iter()
            .find(|d| !d.own && d.listed)
            .map(|d| d.id);
        if let Some(id) = other {
            break id;
        }
        assert!(Instant::now() < end, "the desktop never listed the phone");
        tokio::time::sleep(Duration::from_millis(200)).await;
        ada_desk.devices().refresh().await.unwrap().unwrap();
    };
    ada_desk
        .devices()
        .revoke(
            phone_device,
            Some(zeroize::Zeroizing::new(ada.recovery_key.clone())),
        )
        .await
        .unwrap()
        .unwrap();

    let (phone_root, phone_keys) = (root.clone(), keys.clone());
    let address = host.public.clone();
    let (name, key) = (ada.username.clone(), ada.recovery_key.clone());
    if how == How::StillOpenThenCrash {
        // No status read sees the removal first: the client takes it in, then the phone stops.
        tokio::time::sleep(Duration::from_secs(8)).await;
        tokio::task::spawn_blocking(move || {
            assert_eq!(phone.stop().unwrap_err().to_string(), "E_STILL_OPEN");
            assert!(marker_of(&folder).exists(), "written down before the wait");
            drop(phone);
            drop(engine);
            let again = Engine::open(phone_root.clone(), phone_keys.clone(), true).unwrap();
            assert!(again.instances().unwrap().is_empty());
            assert!(
                instance_dir(&phone_root).is_none(),
                "the next open erased the store"
            );
            assert!(phone_keys.0.lock().unwrap().is_empty());
        })
        .await
        .unwrap();
        remove_tempdir(&root);
        return;
    }
    tokio::task::spawn_blocking(move || {
        let end = Instant::now() + Duration::from_secs(60);
        while phone.status().phase != Phase::Revoked {
            assert!(Instant::now() < end, "the phone never heard it was removed");
            // The loop ends with the client: E_STOPPED once the engine erased it.
            let _ = phone.next_change(500);
        }
        let stores = || -> Vec<std::path::PathBuf> {
            files(std::path::Path::new(&phone_root))
                .into_iter()
                .filter(|f| f.to_string_lossy().contains("store.db"))
                .collect()
        };
        if how == How::Draining {
            // Nothing is erased under an open store, and nothing opens the instance meanwhile.
            assert_eq!(phone.status().failure.as_deref(), Some("E_STILL_OPEN"));
            assert!(!stores().is_empty(), "erased under an open store");
            assert!(
                !phone_keys.0.lock().unwrap().is_empty(),
                "the key went under an open store"
            );
            for refused in [
                engine.start(instance.clone()).map(drop),
                engine.remove(instance.clone()),
            ] {
                assert_eq!(refused.unwrap_err().to_string(), "E_RUNNING");
            }
            // Stopped by the phone while it drains: still held. No newer enrolment of the instance can begin, so the
            // erase owed can only ever take this one.
            assert_eq!(phone.stop().unwrap_err().to_string(), "E_STILL_OPEN");
            assert_eq!(
                engine
                    .sign_in(address.clone())
                    .map(drop)
                    .unwrap_err()
                    .to_string(),
                "E_RUNNING"
            );
            // The store closes. The hold goes only through the erase: a stop after a removal erases before it lets go.
            phone.hold_store_open(false);
            phone.stop().unwrap();
            assert_eq!(phone.status().phase, Phase::Revoked);
        }
        if how == How::FailingKeystore {
            assert_eq!(phone.status().failure.as_deref(), Some("E_KEYSTORE"));
            assert!(!stores().is_empty() && !phone_keys.0.lock().unwrap().is_empty());
            // Fail closed: not listed, and never started.
            assert!(engine.instances().unwrap().is_empty());
            assert!(engine.start(instance.clone()).is_err());
            assert!(!stores().is_empty(), "a refused start took nothing");
            phone_keys
                .1
                .store(false, std::sync::atomic::Ordering::Release);
            // The next listing finishes the erase.
            assert!(engine.instances().unwrap().is_empty());
        }
        if how == How::MarkerUnwritableStillOpen {
            assert_eq!(phone.status().failure.as_deref(), Some("E_STILL_OPEN"));
            assert!(
                !marker_of(&folder).exists(),
                "the marker could not be written"
            );
            // Owed in memory: not listed, never started.
            assert!(
                engine.instances().unwrap().is_empty(),
                "listed while an erase is owed"
            );
            assert!(engine.start(instance.clone()).is_err());
            assert!(!stores().is_empty());
            // The store closes: the next listing erases it.
            phone.hold_store_open(false);
            assert!(engine.instances().unwrap().is_empty());
            assert_eq!(
                stores(),
                Vec::<std::path::PathBuf>::new(),
                "erased by the listing"
            );
            assert!(phone_keys.0.lock().unwrap().is_empty());
            return;
        }
        if matches!(how, How::MarkerUnreadable | How::Reenrol) {
            let old_nonce = std::fs::read_to_string(marker_of(&folder))
                .unwrap()
                .lines()
                .nth(1)
                .unwrap()
                .to_owned();
            drop(phone);
            drop(engine);
            if how == How::MarkerUnreadable {
                use std::os::unix::fs::PermissionsExt;
                let marker = marker_of(&folder);
                std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o000)).unwrap();
                let again = Engine::open(phone_root.clone(), phone_keys.clone(), true).unwrap();
                assert!(
                    again.instances().unwrap().is_empty(),
                    "listed with an unreadable marker"
                );
                assert!(again.start(instance.clone()).is_err(), "started");
                assert!(again.sign_in(address.clone()).is_err(), "signed into");
                assert!(!stores().is_empty(), "erased on a marker it could not read");
                std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o600)).unwrap();
                assert!(again.instances().unwrap().is_empty());
                assert_eq!(
                    stores(),
                    Vec::<std::path::PathBuf>::new(),
                    "erased once it reads"
                );
                return;
            }
            // Reenrol: the next open erases; the phone is added again, as a new device.
            let again = Engine::open(phone_root.clone(), phone_keys.clone(), true).unwrap();
            assert!(again.instances().unwrap().is_empty());
            let flow = again.sign_in(address.clone()).unwrap();
            assert_eq!(flow.login(name, PASSWORD.into()).unwrap(), Owed::Code);
            flow.code(again_code.unwrap()).unwrap();
            assert_eq!(flow.add_device(key).unwrap(), Enrolled::Ready);
            flow.end();
            let fresh = instance_dir(&phone_root).expect("a new store");
            let nonce = std::fs::read_to_string(fresh.join("phone-enrolment"))
                .expect("a new enrolment has a nonce");
            assert_ne!(
                nonce.lines().next().unwrap(),
                old_nonce,
                "the old marker's nonce"
            );
            return;
        }
        if how == How::Crash {
            assert!(phone.status().failure.is_some());
            assert!(!stores().is_empty(), "the crash came before the erase");
            // Gone without a word: the process ends here.
            drop(phone);
            drop(engine);
            assert!(!stores().is_empty(), "nothing erased since");
            let again = Engine::open(phone_root.clone(), phone_keys.clone(), true).unwrap();
            assert!(again.instances().unwrap().is_empty());
            assert_eq!(
                stores(),
                Vec::<std::path::PathBuf>::new(),
                "the next open erased it"
            );
            assert!(phone_keys.0.lock().unwrap().is_empty());
            return;
        }
        // Reported only once nothing is left: no store file, no key, no instance.
        assert_eq!(
            stores(),
            Vec::<std::path::PathBuf>::new(),
            "no store file stays"
        );
        assert!(phone_keys.0.lock().unwrap().is_empty(), "no key stays");
        assert!(engine.instances().unwrap().is_empty());
        drop(phone);
        drop(engine);
        // The app starts again: Start.
        let again = Engine::open(phone_root, phone_keys, true).unwrap();
        assert!(again.instances().unwrap().is_empty());
    })
    .await
    .unwrap();
    remove_tempdir(&root);
}

/// An instance removed by hand (Settings): its store and key go, and it is no longer listed. Needs no host.
#[test]
fn an_instance_removed_by_hand_leaves_nothing() {
    let root = tempdir("phone-engine-remove");
    let keys = Arc::new(Keys::default());
    let engine = Engine::open(root.clone(), keys.clone(), true).unwrap();
    // A sign-in that never finished still lists the instance.
    let flow = engine.sign_in("http://127.0.0.1:9".into()).unwrap();
    let instance = flow.instance_id();
    flow.end();
    assert_eq!(engine.instances().unwrap().len(), 1);
    assert_eq!(
        engine.remove("00".repeat(16)).unwrap_err().to_string(),
        "E_NO_INSTANCE"
    );
    engine.remove(instance.clone()).unwrap();
    assert!(engine.instances().unwrap().is_empty());
    assert!(keys.0.lock().unwrap().is_empty());
    assert!(
        files(std::path::Path::new(&root))
            .iter()
            .all(|f| !f.to_string_lossy().contains("store.db"))
    );
    remove_tempdir(&root);
}

/// A sign-in holds its instance while its flow is open: a removal waits for its end. Needs no host.
#[test]
fn an_open_sign_in_keeps_its_instance_from_removal() {
    let root = tempdir("phone-engine-signing");
    let keys = Arc::new(Keys::default());
    let engine = Engine::open(root.clone(), keys.clone(), true).unwrap();
    let flow = engine.sign_in("http://127.0.0.1:9".into()).unwrap();
    let instance = flow.instance_id();
    assert_eq!(
        engine.remove(instance.clone()).unwrap_err().to_string(),
        "E_RUNNING"
    );
    assert_eq!(engine.instances().unwrap().len(), 1);
    flow.end();
    engine.remove(instance).unwrap();
    assert!(engine.instances().unwrap().is_empty());
    remove_tempdir(&root);
}

/// A keystore that does not answer until it is let go: a start waits on it.
struct Stuck {
    keys: Keys,
    stuck: Mutex<bool>,
    let_go: std::sync::Condvar,
}

impl KeyStore for Stuck {
    fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError> {
        let mut stuck = self.stuck.lock().unwrap();
        while *stuck {
            stuck = self.let_go.wait(stuck).unwrap();
        }
        drop(stuck);
        self.keys.get(account)
    }
    fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError> {
        self.keys.set(account, secret)
    }
    fn delete(&self, account: String) -> Result<(), KeyStoreError> {
        self.keys.delete(account)
    }
}

/// A start that timed out still finishes in the background: until its store has closed, its instance is held, and
/// neither a removal nor another start runs. Needs no host; waits out the engine's 30 s limit once.
#[test]
fn a_start_that_timed_out_holds_its_instance_until_its_store_closed() {
    let root = tempdir("phone-engine-late");
    let keys = Arc::new(Stuck {
        keys: Keys::default(),
        stuck: Mutex::new(false),
        let_go: std::sync::Condvar::new(),
    });
    let engine = Engine::open(root.clone(), keys.clone(), true).unwrap();
    let flow = engine.sign_in("http://127.0.0.1:9".into()).unwrap();
    let instance = flow.instance_id();
    flow.end();
    *keys.stuck.lock().unwrap() = true;
    assert_eq!(
        engine
            .start(instance.clone())
            .map(drop)
            .unwrap_err()
            .to_string(),
        "E_TIMEOUT"
    );
    for refused in [
        engine.remove(instance.clone()),
        engine.start(instance.clone()).map(drop),
    ] {
        assert_eq!(refused.unwrap_err().to_string(), "E_RUNNING");
    }
    // The late start ends and is stopped where it ends; then the instance is free.
    *keys.stuck.lock().unwrap() = false;
    keys.let_go.notify_all();
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        match engine.remove(instance.clone()) {
            Ok(()) => break,
            Err(e) => assert_eq!(e.to_string(), "E_RUNNING"),
        }
        assert!(
            Instant::now() < end,
            "the late start never let its instance go"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(engine.instances().unwrap().is_empty());
    remove_tempdir(&root);
}

/// A new folder under the system's temporary one, named through a link to it: a phone's own folder runs through one
/// (Android's `/data/user/0` is a link to `/data/data`), and the store must open there too.
fn tempdir(tag: &str) -> String {
    let base = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
    let real = base.join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = base.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    link.join("phone").to_str().unwrap().to_owned()
}

/// What [`tempdir`] made, all of it.
fn remove_tempdir(dir: &str) {
    let base = std::path::Path::new(dir)
        .parent()
        .and_then(|p| p.parent())
        .unwrap()
        .to_owned();
    std::fs::remove_dir_all(base).unwrap();
}

/// The walk's order: bob makes the channel's group and the DM, and writes in both, before the phone is added. The phone then
/// opens each and must come into the group that is there, read what was written, and write itself. With `ada_online`
/// her first device runs too, as on a real account that has one; without it only bob is there.
async fn into_groups_made_before(tag: &str, ada_online: bool) {
    if std::env::var_os("PHONE_ENGINE_LOG").is_some() {
        struct Stderr;
        impl log::Log for Stderr {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }
            fn log(&self, r: &log::Record) {
                if r.target().starts_with("dilla_client") {
                    eprintln!(
                        "{:?} {} {}: {}",
                        std::thread::current().id(),
                        r.level(),
                        r.target(),
                        r.args()
                    );
                }
            }
            fn flush(&self) {}
        }
        let _ = log::set_boxed_logger(Box::new(Stderr));
        log::set_max_level(log::LevelFilter::Info);
    }
    let host = start_host(tag, "127.0.0.1:0", None);
    let mut ada = sign_up(&host, &host.invites[0], "ada", "Ada", tag).await;
    let bob = sign_up(&host, &host.invites[0], "bob", "Bo", tag).await;
    let server = dilla_client::state::CommunityId(community(&host, &ada, "Walk", &[&bob]));
    let ada_desk = if ada_online {
        Some(start(&ada).await)
    } else {
        None
    };
    let bob_desk = start(&bob).await;
    let end = Instant::now() + Duration::from_secs(30);
    let channel = loop {
        let found = bob_desk
            .state()
            .borrow()
            .channels
            .iter()
            .find(|c| c.community_id == server && c.is_text())
            .map(|c| c.id);
        if let Some(id) = found {
            break id;
        }
        assert!(Instant::now() < end, "no channel");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    bob_desk.open_channel(channel).await.unwrap().unwrap();
    bob_desk
        .send_text(channel, "before you came".into())
        .await
        .unwrap()
        .unwrap();
    bob_desk.dms().start();
    let dm = bob_desk
        .dms()
        .open_dm(UserId(ada.user_id))
        .await
        .unwrap()
        .unwrap();
    bob_desk.dms().open(dm).await.unwrap().unwrap();
    bob_desk
        .dms()
        .send_text(dm, "a word before".into())
        .await
        .unwrap()
        .unwrap();

    let code = ada.next_code(&host);
    let root = tempdir(tag);
    let keys = Arc::new(Keys::default());
    let (public, name, key) = (
        host.public.clone(),
        ada.username.clone(),
        ada.recovery_key.clone(),
    );
    let (phone_root, phone_keys) = (root.clone(), keys.clone());
    let general = channel.hex();
    let direct = dm.hex();
    let bob = Arc::new(bob_desk);
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking({
        let bob = bob.clone();
        move || {
            let engine = Engine::open(phone_root, phone_keys, true).unwrap();
            let flow = engine.sign_in(public).unwrap();
            assert_eq!(flow.login(name, PASSWORD.into()).unwrap(), Owed::Code);
            flow.code(code).unwrap();
            flow.add_device(key).unwrap();
            let instance = flow.instance_id();
            flow.end();
            let phone = engine.start(instance).unwrap();
            until(&phone, "ready", |p| {
                (p.status().phase == Phase::Ready).then_some(())
            });
            for (what, id, text) in [
                ("#general", &general, "before you came"),
                ("the DM", &direct, "a word before"),
            ] {
                until(&phone, &format!("{what} in the lists"), |p| {
                    let listed = p
                        .home()
                        .servers
                        .iter()
                        .flat_map(|s| s.channels.clone())
                        .any(|c| &c.id == id)
                        || p.dms(0).rows.iter().any(|r| &r.id == id);
                    listed.then_some(())
                });
                phone.open(id.clone()).unwrap();
                let group =
                    |p: &PhoneClient| p.conversation(id.clone(), 0).unwrap().map(|v| v.state);
                // The page says Ready, as the screens show it: a DM made before the phone came stayed Joining here.
                until(
                    &phone,
                    &format!("{what} ready (group {:?})", group(&phone)),
                    |p| (group(p) == Some(phone_engine::ConversationState::Ready)).then_some(()),
                );
                // What a device that came later holds of what was there before: for the record. MLS gives it nothing of
                // that; only a member's shared history would.
                let view = phone.conversation(id.clone(), 0).unwrap().unwrap();
                let kinds: Vec<String> = view
                    .rows
                    .iter()
                    .map(|r| match r {
                        RowView::Day { .. } => "day".to_owned(),
                        RowView::HistoryGap { unchecked, .. } => {
                            format!("gap(unchecked={unchecked})")
                        }
                        RowView::Message { message } => format!("{:?}", message.state),
                    })
                    .collect();
                eprintln!(
                    "{what}: earlier {:?}, rows {kinds:?}, {text:?} shown: {}",
                    view.earlier,
                    texts(&phone, id).contains(&text.to_owned())
                );
                // From here on both ways.
                let after = format!("bob after the phone, in {what}");
                let channel = ChannelId(phone_engine::id16(id).unwrap());
                let sent = if what == "the DM" {
                    bob.dms().send_text(channel, after.clone())
                } else {
                    bob.send_text(channel, after.clone())
                };
                handle.block_on(sent).unwrap().unwrap();
                until(&phone, &format!("bob's message in {what}"), |p| {
                    texts(p, id).contains(&after).then_some(())
                });
                let mine = format!("the phone in {what}");
                phone.send(id.clone(), mine.clone(), None).unwrap();
                let end = Instant::now() + Duration::from_secs(60);
                while !bob
                    .state()
                    .borrow()
                    .timelines
                    .get(&channel)
                    .is_some_and(|t| t.items.iter().any(|i| i.body == mine))
                {
                    assert!(Instant::now() < end, "bob never saw the phone in {what}");
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            phone.stop().unwrap();
        }
    })
    .await
    .unwrap();
    drop(ada_desk);
    remove_tempdir(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_phone_comes_into_groups_made_before_it_with_only_the_other_person_online() {
    into_groups_made_before("phone-engine-before", false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_phone_comes_into_groups_made_before_it_with_its_first_device_online() {
    into_groups_made_before("phone-engine-before-both", true).await;
}

/// A passkey sign-in runs on the instance's own page, as on the desktop: the engine asks for the request, answers the page's
/// address under `desktop-auth/` (dilla-client's own test fetches that page), and waits for its result; a cancel ends the wait at once. No
/// browser runs here, so no ceremony finishes (the page has its own tests in the server).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_passkey_sign_in_opens_the_instances_page_and_a_cancel_ends_it() {
    let host =
        tokio::task::spawn_blocking(|| start_host("phone-engine-passkey", "127.0.0.1:0", None))
            .await
            .unwrap();
    let root = tempdir("phone-engine-passkey");
    let (public, phone_root) = (host.public.clone(), root.clone());
    let (page, flow) = tokio::task::spawn_blocking(move || {
        let engine = Engine::open(phone_root, Arc::new(Keys::default()), true).unwrap();
        let flow = engine.sign_in(public).unwrap();
        let page = flow.passkey_page().unwrap();
        (page, flow)
    })
    .await
    .unwrap();
    let base = format!("{}/desktop-auth/", host.public.trim_end_matches('/'));
    let id = page
        .strip_prefix(&base)
        .unwrap_or_else(|| panic!("the instance's page"));
    assert_eq!(
        id.len(),
        43,
        "an opaque request id, and nothing else in the address"
    );

    // Cancelled while it waits, or before: the wait ends at once either way.
    let started = Instant::now();
    let waiting = flow.clone();
    let result = tokio::task::spawn_blocking(move || waiting.passkey_result());
    flow.cancel_passkey();
    let e = result.await.unwrap().unwrap_err();
    assert_eq!(e.to_string(), "E_PASSKEY_CANCELLED");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the cancel ends the wait"
    );
    assert_eq!(
        flow.passkey_result().unwrap_err().to_string(),
        "E_NO_PASSKEY_PAGE",
        "nothing is waited for any more"
    );
    tokio::task::spawn_blocking(move || flow.end())
        .await
        .unwrap();
    remove_tempdir(&root);
}

/// A sign-in flow that wrote no enrolment leaves the folder's nonce as it is. Needs no host.
#[test]
fn a_sign_in_that_enrols_nothing_gives_no_new_nonce() {
    let root = tempdir("phone-engine-nononce");
    let engine = Engine::open(root.clone(), Arc::new(Keys::default()), true).unwrap();
    let flow = engine.sign_in("http://127.0.0.1:9".into()).unwrap();
    flow.end();
    // The instance's folder is there (as an enrolment's would be), and another sign-in comes and goes without adding
    // this device.
    std::fs::create_dir_all(std::path::Path::new(&root).join("instances/0")).unwrap();
    let flow = engine.sign_in("http://127.0.0.1:9".into()).unwrap();
    flow.end();
    let nonces: Vec<_> = files(std::path::Path::new(&root))
        .into_iter()
        .filter(|f| f.ends_with("phone-enrolment"))
        .collect();
    assert_eq!(nonces, Vec::<std::path::PathBuf>::new());
    remove_tempdir(&root);
}
