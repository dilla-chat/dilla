//! Task 26's client tests for the factors area (standard procedure S2), against a real dillad: the forced factor
//! set-up, step-up, backup codes, removing a factor, the password change, the sign-in order (password, factor, recovery
//! key; a backup code waits for the key) and the system-browser ceremony's routes.
//!
//! Needs `target/dilla-testhost` and the WASI core; `#[ignore]`d like every real-dillad suite (the desktop-gpui CI job
//! runs it with `--ignored` on Linux).

#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_client::features::browser_auth::{BrowserAuth, BrowserAuthError, CeremonyKind, Opener};
use dilla_client::features::factors::{FactorKind, StepUpMethod};
use dilla_client::instances::Instances;
use dilla_client::keychain::MemoryKeychain;
use dilla_client::signin::{Owed, SignIn, SignInError};
use dilla_client::state::{AccountPhase, AppState, ConnectionStatus};
use dilla_client::testing::host as h;
use dilla_client::testing::scratch::ScratchDir;
use zeroize::Zeroizing;

fn z(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

fn online(s: &AppState) -> bool {
    s.account.phase == AccountPhase::Ready && s.connection.status == ConnectionStatus::Online
}

/// A code the instance refuses now: the right one with its last digit changed.
fn wrong(code: &str) -> String {
    let last = code.as_bytes()[5];
    let other = if last == b'9' { b'0' } else { last + 1 };
    format!("{}{}", &code[..5], char::from(other))
}

/// required-factor.spec.ts (the forced screen's client half): an account that owes its factor starts in `FactorSetup`
/// with no gateway; the factors read owed; finishing before a factor is refused as still owed; a wrong code is 400
/// `E_INVALID_REQUEST`; the right one answers ten backup codes and publishes the factors; then the account goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn forced_setup_adds_an_app_then_goes_ready() {
    let host = tokio::task::spawn_blocking(|| world::start_host("t26-forced"))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = world::sign_up_with(&host, &invite, "ada", "t26", true).await;
    world::clear_session(&ada);
    let client = world::start(&ada).await;
    assert_eq!(
        client.state().borrow().account.phase,
        AccountPhase::FactorSetup
    );
    let factors = client.factors();
    let read = factors
        .refresh()
        .await
        .unwrap()
        .expect("factor setup holds the factors");
    assert!(read.owed && !read.holds_factor() && read.has_password);
    // Nothing added yet: the finish is refused as still owed.
    let e = factors.setup_done().await.unwrap_err();
    assert!(e.is(403, "E_FACTOR_REQUIRED"), "{e:?}");
    // A malformed code never leaves the client.
    assert_eq!(
        factors.totp_confirm("12345").await.unwrap_err().code,
        "E_BAD_INPUT"
    );
    // The password proves a first factor, over HTTP: there is no socket yet. A wrong one is 403 `E_STEP_UP`.
    let e = factors
        .step_up_first(z("not the password"), None)
        .await
        .unwrap_err();
    assert!(e.is_step_up(), "{e:?}");
    world::advance_clock(&host, 2).await;
    let proof = factors.step_up_first(z(h::PASSWORD), None).await.unwrap();
    let key = factors.totp_begin(Some(proof)).await.unwrap();
    assert!(key.uri.starts_with("otpauth://totp/"));
    let right = h::totp_code(&key.secret, world::host_now(&host).await / 30);
    let e = factors.totp_confirm(&wrong(&right)).await.unwrap_err();
    assert!(e.is(400, "E_INVALID_REQUEST"), "{e:?}");
    let codes = factors.totp_confirm(&right).await.unwrap();
    assert_eq!(codes.0.len(), 10);
    let s = world::wait_for(&client, Duration::from_secs(10), "the factors slice", |s| {
        s.factors.factors.as_ref().is_some_and(|f| !f.owed)
    })
    .await;
    let f = s.factors.factors.clone().unwrap();
    assert!(f.totp.is_some());
    assert_eq!(f.backup_codes_left, 10);
    let e = factors
        .step_up_first(z(h::PASSWORD), None)
        .await
        .unwrap_err();
    assert!(e.is(403, "E_STEP_UP_FACTOR"), "{e:?}");
    factors.setup_done().await.unwrap();
    client.factor_completed();
    world::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    world::stop(client).await;
}

/// second-factor.spec.ts (Settings → Sign-in's client half): a wrong step-up is 403 `E_STEP_UP`; a code steps up; new
/// backup codes; the spent token is refused and the factors read again; a backup code steps up and is used up; the only
/// factor cannot be removed (409); a changed password takes the old one (a wrong one is 403
/// `E_FORBIDDEN`) and a factor (403 `E_STEP_UP_FACTOR` without); the new password signs in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn step_up_backup_codes_remove_and_password() {
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-settings", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut ada = h::sign_up(&host, &invite, "ada", "Ada", "t26-settings").await;
    h::clear_session(&ada);
    let client = h::start(&ada).await;
    h::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    let factors = client.factors();

    let right = ada.next_code(&host);
    let e = factors
        .step_up(StepUpMethod::Totp, z(&wrong(&right)))
        .await
        .unwrap_err();
    assert!(e.is_step_up(), "{e:?}");
    // Input checks before anything is sent.
    assert_eq!(
        factors
            .step_up(StepUpMethod::Backup, z("short"))
            .await
            .unwrap_err()
            .code,
        "E_BAD_INPUT"
    );
    let code = ada.next_code(&host);
    let token = factors.step_up(StepUpMethod::Totp, z(&code)).await.unwrap();
    let codes = factors
        .regenerate_backup_codes(token.clone())
        .await
        .unwrap();
    assert_eq!(codes.0.len(), 10);
    let f = factors.refresh().await.unwrap().unwrap();
    assert_eq!(f.backup_codes_left, 10);
    // A token is spent by its first use.
    let e = factors.regenerate_backup_codes(token).await.unwrap_err();
    assert!(e.is_step_up(), "{e:?}");

    // A backup code (typed with a dash and in lower case) steps up and is used up.
    let typed = format!("{}-{}", &codes.0[0][..13], &codes.0[0][13..]).to_lowercase();
    let token = factors
        .step_up(StepUpMethod::Backup, z(&typed))
        .await
        .unwrap();
    let f = factors.refresh().await.unwrap().unwrap();
    assert_eq!(f.backup_codes_left, 9);
    // The only factor cannot be removed; the factors are read again and still hold it.
    let e = factors.remove(token, FactorKind::Totp).await.unwrap_err();
    assert_eq!(e.status, 409, "{e:?}");
    let s = h::wait_for(&client, Duration::from_secs(5), "the re-read", |s| {
        s.factors.factors.as_ref().is_some_and(|f| f.totp.is_some())
    })
    .await;
    assert_eq!(s.factors.factors.as_ref().unwrap().count(), 1);

    // The password alone gives no step-up and changes no password.
    let password = || z(h::PASSWORD);
    let e = factors
        .step_up(StepUpMethod::Password, password())
        .await
        .unwrap_err();
    assert!(e.is(403, "E_STEP_UP_FACTOR"), "{e:?}");
    let next = || z("a new password 1");
    let e = factors
        .change_password(Some(password()), next(), None)
        .await
        .unwrap_err();
    assert!(e.is(403, "E_STEP_UP_FACTOR"), "{e:?}");
    // With a factor it does. A wrong old one does not spend the token.
    let token = factors
        .step_up(StepUpMethod::Backup, z(&codes.0[1]))
        .await
        .unwrap();
    let e = factors
        .change_password(Some(z("not the password")), next(), Some(token.clone()))
        .await
        .unwrap_err();
    assert!(e.is(403, "E_FORBIDDEN"), "{e:?}");
    factors
        .change_password(Some(password()), next(), Some(token))
        .await
        .unwrap();
    h::wait_for(&client, Duration::from_secs(5), "password changed", |s| {
        s.factors
            .factors
            .as_ref()
            .is_some_and(|f| f.password_changed.is_some())
    })
    .await;
    let root = ScratchDir::in_target("t26-pw");
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let mut flow = SignIn::new(cfg, Arc::new(MemoryKeychain::new())).unwrap();
    assert_eq!(
        flow.login("ada", h::PASSWORD).await.unwrap_err(),
        SignInError::LoginFailed
    );
    assert_eq!(
        flow.login("ada", "a new password 1").await.unwrap(),
        Owed::Code
    );
    world::stop(client).await;
}

/// An account with a second factor and no password (one that signed up through OIDC): the instance takes a first password
/// only on a session of the last five minutes, and a new step-up on the old one does not help. A fresh session does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_first_password_after_the_window_needs_a_fresh_session() {
    let host = tokio::task::spawn_blocking(|| h::start_host("qf-first-pw", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut ada = h::sign_up(&host, &invite, "ada", "Ada", "qf-first-pw").await;
    h::clear_session(&ada);
    let client = h::start(&ada).await;
    h::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    clear_password(&host, "ada").await;
    let factors = client.factors();
    let f = factors.refresh().await.unwrap().unwrap();
    assert!(!f.has_password && f.holds_factor());

    h::advance_clock(&host, 301);
    let next = || z("a first password 1");
    let code = z(&ada.next_code(&host));
    let token = factors.step_up(StepUpMethod::Totp, code).await.unwrap();
    let e = factors
        .change_password(None, next(), Some(token))
        .await
        .unwrap_err();
    assert!(e.is(403, "E_FORBIDDEN"), "{e:?}");

    let before = client.state().borrow().connection.readies;
    factors.fresh_session().await.unwrap();
    assert!(client.state().borrow().connection.readies > before);
    let code = z(&ada.next_code(&host));
    let token = factors.step_up(StepUpMethod::Totp, code).await.unwrap();
    factors
        .change_password(None, next(), Some(token))
        .await
        .unwrap();

    let root = h::repo_root().join(format!("target/qf-first-pw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let mut flow = SignIn::new(cfg, Arc::new(MemoryKeychain::new())).unwrap();
    assert_eq!(flow.login("ada", &next()).await.unwrap(), Owed::Code);
    let _ = std::fs::remove_dir_all(&root);
    world::stop(client).await;
}

/// The account called `username` has no password from here on.
async fn clear_password(host: &h::Host, username: &str) {
    let answer = reqwest::Client::new()
        .post(format!("{}/debug/clear-password", host.control))
        .header("content-type", "application/json")
        .body(format!(r#"{{"username":"{username}"}}"#))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status().as_u16(), 204, "clear-password");
}

/// signin-order.spec.ts (the client half): a new device logs in, gives its code (step 2), then the key (step 3); a wrong
/// key keeps the registration, so the right one finishes without a new login. A third device takes the backup-code
/// path: the code waits until the key is given, so the account still holds its codes until then; afterwards one fewer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn password_then_factor_then_key_backup_code_waits() {
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-order", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut ada = h::sign_up(&host, &invite, "ada", "Ada", "t26-order").await;
    h::clear_session(&ada);
    let first = h::start(&ada).await;
    h::wait_for(&first, Duration::from_secs(30), "ready and online", online).await;
    let code = ada.next_code(&host);
    let token = first
        .factors()
        .step_up(StepUpMethod::Totp, z(&code))
        .await
        .unwrap();
    let codes = first
        .factors()
        .regenerate_backup_codes(token)
        .await
        .unwrap();

    let root = ScratchDir::in_target("t26-order-new");
    let server = url::Url::parse(&host.public).unwrap();

    // The second device: login, code, key.
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances.add(server.clone()).unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut flow = SignIn::new(cfg.clone(), kc.clone()).unwrap();
    assert_eq!(flow.login("ada", h::PASSWORD).await.unwrap(), Owed::Code);
    // A refused code spends the assertion: the person logs in again.
    let right = ada.next_code(&host);
    assert_eq!(
        flow.code(&wrong(&right)).await.unwrap_err(),
        SignInError::CodeFailed
    );
    assert_eq!(
        flow.code(&right).await.unwrap_err(),
        SignInError::NoAssertion
    );
    assert_eq!(flow.login("ada", h::PASSWORD).await.unwrap(), Owed::Code);
    flow.code(&ada.next_code(&host)).await.unwrap();
    // A backup code in the key field is the wrong length for a key.
    assert_eq!(
        flow.add_device(&codes.0[1]).await.unwrap_err(),
        SignInError::KeyLength
    );
    let bad_key: String = ada
        .recovery_key
        .chars()
        .rev()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    assert_eq!(
        flow.add_device(&bad_key).await.unwrap_err(),
        SignInError::WrongKey
    );
    flow.add_device(&ada.recovery_key).await.unwrap();
    let second = tokio::task::spawn_blocking({
        let (cfg, kc) = (cfg.clone(), kc.clone());
        move || dilla_client::Client::start(cfg, kc).expect("the new device starts")
    })
    .await
    .unwrap();
    h::wait_for(
        &second,
        Duration::from_secs(30),
        "the new device online",
        online,
    )
    .await;
    world::stop(second).await;

    // The third device: login, a backup code held, then the key.
    let cfg = instances.add(server).unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut flow = SignIn::new(cfg.clone(), kc.clone()).unwrap();
    assert_eq!(flow.login("ada", h::PASSWORD).await.unwrap(), Owed::Code);
    let before = first.factors().refresh().await.unwrap().unwrap();
    assert_eq!(
        before.backup_codes_left, 10,
        "the held code is not spent before the key"
    );
    flow.add_device_with_backup(&codes.0[2].to_lowercase(), &ada.recovery_key)
        .await
        .unwrap();
    let after = first.factors().refresh().await.unwrap().unwrap();
    assert_eq!(after.backup_codes_left, 9);
    // A spent code does not sign in again.
    assert_eq!(flow.login("ada", h::PASSWORD).await.unwrap(), Owed::Code);
    let root3 = ScratchDir::in_target("t26-order-third");
    let cfg3 = Instances::load(&root3)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let mut flow = SignIn::new(cfg3, Arc::new(MemoryKeychain::new())).unwrap();
    flow.login("ada", h::PASSWORD).await.unwrap();
    assert_eq!(
        flow.add_device_with_backup(&codes.0[2], &ada.recovery_key)
            .await
            .unwrap_err(),
        SignInError::BackupFailed
    );
    world::stop(first).await;
}

/// The system-browser ceremony against dillad's `desktop-auth` routes: the instance takes the request (its challenge is
/// the verifier's SHA-256), the browser is opened on the request's page (which the instance serves), and the result is
/// asked for until the page finishes or the ceremony times out. Here the page is only fetched: its script never runs, so it
/// never finishes. The script has unit tests against a stub browser (`internal/desktopauth/browser/signin-page.test.ts`);
/// no test runs a ceremony in a real browser.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn browser_ceremony_against_dillad() {
    struct Visit(Mutex<Vec<(String, u16)>>);
    impl Opener for Visit {
        fn open(&self, url: &str) -> Result<(), String> {
            let url = url.to_owned();
            let status = std::thread::spawn(move || {
                tokio::runtime::Runtime::new().unwrap().block_on(async {
                    reqwest::Client::builder()
                        .build()
                        .unwrap()
                        .get(&url)
                        .send()
                        .await
                        .map(|r| r.status().as_u16())
                        .unwrap_or(0)
                })
            })
            .join()
            .unwrap();
            self.0.lock().unwrap().push((String::new(), status));
            Ok(())
        }
    }
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-browser", "127.0.0.1:0", None))
        .await
        .unwrap();
    let visit = Arc::new(Visit(Mutex::new(Vec::new())));
    let auth = BrowserAuth::new(visit.clone(), true)
        .with_timing(Duration::from_secs(3), Duration::from_millis(200));
    let server = url::Url::parse(&host.public).unwrap();
    let options = r#"{"publicKey":{"challenge":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}"#;
    let e = auth
        .run(&server, CeremonyKind::Get, options)
        .await
        .unwrap_err();
    assert_eq!(e, BrowserAuthError::TimedOut);
    let visits = visit.0.lock().unwrap().clone();
    assert_eq!(visits.len(), 1);
    assert_eq!(visits[0].1, 200, "the instance serves the request's page");
    // Options without a challenge are refused by the instance before any browser opens.
    let e = auth
        .run(&server, CeremonyKind::Get, "{}")
        .await
        .unwrap_err();
    assert_eq!(e, BrowserAuthError::Unavailable);
    assert_eq!(visit.0.lock().unwrap().len(), 1);
}

/// controller.ts `forgetBrowser`, the server half: with the gateway down, the device's sessions are ended
/// (`DELETE /v1/devices/{id}/sessions`), so the session it held is refused afterwards; the client then halts through a
/// shared handle.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn forget_signs_the_device_out_on_the_instance() {
    use dilla_client::http::routes::{self as r, NoBody};
    use dilla_client::http::{AuthToken, ReqwestHttp};
    use dilla_client::seams::{Http, HttpError};
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-forget", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = h::sign_up(&host, &invite, "ada", "Ada", "t26-forget").await;
    // The client keeps the sign-up session, so the test holds the same token.
    let client = std::rc::Rc::new(h::start(&ada).await);
    h::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    let held = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    held.call::<r::GetFactors>(&[], NoBody)
        .await
        .expect("the session works before");
    client.disconnect();
    client.factors().sign_out_device().await.unwrap();
    let after = held.call::<r::GetFactors>(&[], NoBody).await.unwrap_err();
    assert!(
        matches!(after, HttpError::Status { status: 401, .. }),
        "{after:?}"
    );
    // The local half: an area handle still alive keeps the store open, so nothing is wiped.
    let client = std::rc::Rc::try_unwrap(client).ok().unwrap();
    let probe = client.store_probe();
    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let kc = ada.kc.clone();
    let held = client.factors();
    let (root2, cfg2, kc2) = (root.clone(), cfg.clone(), kc.clone());
    let early = tokio::task::spawn_blocking(move || {
        dilla_client::features::factors::close_and_forget(
            client,
            &root2,
            &cfg2,
            kc2.as_ref(),
            Duration::from_millis(500),
        )
    })
    .await
    .unwrap();
    assert_eq!(
        early,
        Err(dilla_client::features::factors::ForgetError::StoreOpen)
    );
    assert!(
        cfg.data_dir.exists(),
        "nothing wiped while the store is open"
    );
    // Every handle gone: the store closes, then the wipe; nothing writes it again afterwards.
    drop(held);
    let mut waited = 0;
    while !probe.is_closed() && waited < 100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        waited += 1;
    }
    assert!(
        probe.is_closed(),
        "the store closes once every handle let go"
    );
    dilla_client::features::factors::forget_device(&root, &cfg, kc.as_ref()).unwrap();
    assert!(!cfg.data_dir.exists());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !cfg.data_dir.exists(),
        "no task wrote the store after the wipe"
    );
}

/// The whole local half in one call, with no other handle: the store is closed before the wipe and the data dir goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn forget_wipes_only_a_closed_store() {
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-wipe", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = h::sign_up(&host, &invite, "ada", "Ada", "t26-wipe").await;
    let client = h::start(&ada).await;
    h::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    client.disconnect();
    client.factors().sign_out_device().await.unwrap();
    let probe = client.store_probe();
    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let kc = ada.kc.clone();
    let (root2, cfg2) = (root.clone(), cfg.clone());
    tokio::task::spawn_blocking(move || {
        dilla_client::features::factors::close_and_forget(
            client,
            &root2,
            &cfg2,
            kc.as_ref(),
            Duration::from_secs(10),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(probe.is_closed());
    assert!(!cfg.data_dir.exists());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !cfg.data_dir.exists(),
        "no task wrote the store after the wipe"
    );
}

/// signInBack: a wrong key keeps the registration only for the same ceremony; Back resets it, so another account's
/// sign-in on the same device starts clean and works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn back_after_a_wrong_key_lets_another_account_sign_in() {
    let host = tokio::task::spawn_blocking(|| h::start_host("t26-back", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut ada = h::sign_up(&host, &invite, "ada", "Ada", "t26-back").await;
    let mut bea = h::sign_up(&host, &invite, "bea", "Bea", "t26-back").await;
    let root = ScratchDir::in_target("t26-back");
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut flow = SignIn::new(cfg.clone(), kc.clone()).unwrap();
    assert_eq!(flow.login("ada", h::PASSWORD).await.unwrap(), Owed::Code);
    flow.code(&ada.next_code(&host)).await.unwrap();
    // Bea's key is a well-formed key, but not Ada's: registered, then refused.
    assert_eq!(
        flow.add_device(&bea.recovery_key).await.unwrap_err(),
        SignInError::WrongKey
    );
    flow.back();
    assert_eq!(flow.login("bea", h::PASSWORD).await.unwrap(), Owed::Code);
    flow.code(&bea.next_code(&host)).await.unwrap();
    flow.add_device(&bea.recovery_key).await.unwrap();
    let client = tokio::task::spawn_blocking(move || {
        dilla_client::Client::start(cfg, kc).expect("bea's device starts")
    })
    .await
    .unwrap();
    let s = h::wait_for(&client, Duration::from_secs(30), "bea online", online).await;
    assert_eq!(s.account.username, "bea");
    world::stop(client).await;
    let _ = ada;
}

/// The operator's reset of one account's second factors (POST `<control>/debug/reset-factors`, the test host's twin of
/// `dillad admin user reset-factors`): 204.
async fn reset_factors(host: &h::Host, username: &str) {
    let answer = reqwest::Client::new()
        .post(format!("{}/debug/reset-factors", host.control))
        .header("content-type", "application/json")
        .body(format!(r#"{{"username":"{username}"}}"#))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status().as_u16(), 204, "reset-factors");
}

/// `dillad admin user reset-password` by its twin on the test host: `password` is the one-time one.
async fn reset_password(host: &h::Host, username: &str, password: &str) {
    let answer = reqwest::Client::new()
        .post(format!("{}/debug/reset-password", host.control))
        .header("content-type", "application/json")
        .body(format!(
            r#"{{"username":"{username}","password":"{password}"}}"#
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status().as_u16(), 204, "reset-password");
}

/// The forced set-up of a client that owes its factor: an authenticator app (its code by the host's clock), the finish,
/// then ready and online.
async fn set_up_again(host: &h::Host, client: &dilla_client::Client) {
    let factors = client.factors();
    let read = factors
        .refresh()
        .await
        .unwrap()
        .expect("factor setup holds the factors");
    assert!(read.owed && !read.holds_factor(), "{read:?}");
    let key = factors.totp_begin(None).await.unwrap();
    let code = h::totp_code(&key.secret, h::clock_now(host) / 30);
    factors.totp_confirm(&code).await.unwrap();
    factors.setup_done().await.unwrap();
    client.factor_completed();
    h::wait_for(client, Duration::from_secs(30), "ready and online", online).await;
}

/// Sends `body` in #general of `community` and waits until it is stored.
async fn send_in_general(client: &dilla_client::Client, community: [u8; 16], body: &str) {
    let c = dilla_client::state::CommunityId(community);
    let s = h::wait_for(client, Duration::from_secs(30), "#general", |s| {
        s.channel_named(c, "general").is_some()
    })
    .await;
    let general = s.channel_named(c, "general").unwrap().id;
    client
        .open_channel(general)
        .await
        .unwrap()
        .expect("#general opens");
    client
        .send_text(general, body.to_owned())
        .await
        .unwrap()
        .expect("queued");
    h::wait_for(client, Duration::from_secs(30), "the message stored", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items.iter().any(|i| {
                i.body == body
                    && i.seq.is_some()
                    && i.state == dilla_client::state::TimelineItemState::Ok
            })
        })
    })
    .await;
}

/// Ada signed up on a host of her own, owning "Asgard Crew" with #general, her session cleared.
async fn ada_with_a_server(tag: &'static str) -> (h::Host, h::Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking(move || h::start_host(tag, "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let ada = h::sign_up(&host, &invite, "ada", "Ada", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = h::community(&host, &ada, "Asgard Crew", &[]);
        h::clear_session(&ada);
        (host, ada, c)
    })
    .await
    .unwrap()
}

/// required-factor.spec.ts, "an operator reset reaches a live page with no reload": Ada is in the shell when the operator
/// resets her factors; with no restart the gateway closes and the client lands on the forced set-up (phase
/// `FactorSetup`); she sets an app up again, and the same client goes ready and sends in #general.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_operator_reset_reaches_a_live_client_with_no_reload() {
    let (host, ada, community) = ada_with_a_server("t28-reset-live").await;
    let client = h::start(&ada).await;
    h::wait_for(&client, Duration::from_secs(30), "ready and online", online).await;
    reset_factors(&host, "ada").await;
    h::wait_for(
        &client,
        Duration::from_secs(30),
        "the forced set-up with no restart",
        |s| s.account.phase == AccountPhase::FactorSetup,
    )
    .await;
    set_up_again(&host, &client).await;
    send_in_general(&client, community, "after the set-up").await;
    world::stop(client).await;
}

/// required-factor.spec.ts, "after a reset, a fresh browser takes the password and then the set-up, not a code": after the
/// operator's reset a new device logs in with the password and is asked for no code (the key is its next step), then
/// owes the set-up; once an app is set up it goes ready, finds the server and sends in #general.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn after_a_reset_a_fresh_device_takes_the_password_then_the_setup() {
    let (host, ada, community) = ada_with_a_server("t28-reset-fresh").await;
    reset_factors(&host, "ada").await;
    let root = ScratchDir::in_target("t28-reset-fresh");
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut flow = SignIn::new(cfg.clone(), kc.clone()).unwrap();
    assert_eq!(
        flow.login("ada", h::PASSWORD).await.unwrap(),
        Owed::Nothing,
        "no code is asked for: the key is the next step"
    );
    flow.add_device(&ada.recovery_key).await.unwrap();
    drop(flow);
    // The only step the sign-in leaves for later: the state backup the instance refused (E_FACTOR_REQUIRED).
    assert!(
        !state_uploaded(&cfg, &kc),
        "the refused state backup is not marked uploaded"
    );
    let client = tokio::task::spawn_blocking({
        let (cfg, kc) = (cfg.clone(), kc.clone());
        move || dilla_client::Client::start(cfg, kc).expect("the new device starts")
    })
    .await
    .unwrap();
    h::wait_for(
        &client,
        Duration::from_secs(30),
        "the set-up is owed",
        |s| s.account.phase == AccountPhase::FactorSetup,
    )
    .await;
    set_up_again(&host, &client).await;
    send_in_general(&client, community, "from the new device").await;
    world::stop(client).await;
    // The first ready past the set-up uploaded it (ensure_backups).
    assert!(
        state_uploaded(&cfg, &kc),
        "the ready uploaded the state backup"
    );
}

/// A password that the host reset: Ada's other device is told, the old password is over, and the one-time one signs a new
/// device in only with a new password, her code and her recovery key. After that neither of the two works. Somebody who
/// owes a factor chooses the new one beside the one-time one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_reset_password_is_changed_before_anything_else() {
    use dilla_client::state::factors::SignInChangeKind;
    const ONE_TIME: &str = "one-time-0000";
    const CHOSEN: &str = "a password of Ada's own";
    let (host, mut ada, _) = ada_with_a_server("5b-reset").await;
    let old = h::start(&ada).await;
    h::wait_for(&old, Duration::from_secs(30), "ready and online", online).await;
    reset_password(&host, "ada", ONE_TIME).await;
    // The gateway looks at every beat (30 seconds), since the host's command is another process.
    h::advance_clock(&host, 31);
    h::wait_for(&old, Duration::from_secs(30), "the reset is told", |s| {
        s.factors
            .notice(s.account.device_id)
            .is_some_and(|n| n.named.kind == SignInChangeKind::HostPassword)
    })
    .await;

    let root = ScratchDir::in_target("5b-reset");
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let mut flow = SignIn::new(cfg, Arc::new(MemoryKeychain::new())).unwrap();
    let e = flow.login("ada", h::PASSWORD).await.unwrap_err();
    assert_eq!(e, SignInError::LoginFailed, "the old password is over");
    assert_eq!(flow.login("ada", ONE_TIME).await.unwrap(), Owed::Code);
    flow.code(&ada.next_code(&host)).await.unwrap();
    let e = flow.add_device(&ada.recovery_key).await.unwrap_err();
    assert_eq!(e, SignInError::NewPassword);
    let e = flow.new_password(ONE_TIME).await.unwrap_err();
    assert_eq!(e, SignInError::SamePassword);
    flow.new_password(CHOSEN).await.unwrap();
    flow.add_device(&ada.recovery_key).await.unwrap();
    for over in [ONE_TIME, h::PASSWORD] {
        let e = flow.login("ada", over).await.unwrap_err();
        assert_eq!(e, SignInError::LoginFailed);
    }
    assert_eq!(flow.login("ada", CHOSEN).await.unwrap(), Owed::Code);
    drop(flow);

    // With a backup code: it is spent with the new password, so a sign-in that ends before that costs none.
    let left = async || {
        let read = old.factors().refresh().await.unwrap().unwrap();
        read.backup_codes_left
    };
    let all = left().await;
    reset_password(&host, "ada", ONE_TIME).await;
    let root = ScratchDir::in_target("5b-reset-backup");
    let cfg = Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let mut flow = SignIn::new(cfg, Arc::new(MemoryKeychain::new())).unwrap();
    for again in [true, false] {
        h::advance_clock(&host, 2);
        assert_eq!(flow.login("ada", ONE_TIME).await.unwrap(), Owed::Code);
        let e = flow
            .add_device_with_backup(&ada.backup_codes[0], &ada.recovery_key)
            .await
            .unwrap_err();
        assert_eq!(e, SignInError::NewPassword, "again: {again}");
        assert_eq!(left().await, all, "again: {again}");
    }
    flow.new_password(CHOSEN).await.unwrap();
    flow.add_device(&ada.recovery_key).await.unwrap();
    assert_eq!(left().await, all - 1);
    drop(flow);

    // Signed in, owing a factor, with a forgotten password.
    reset_factors(&host, "ada").await;
    reset_password(&host, "ada", ONE_TIME).await;
    h::wait_for(&old, Duration::from_secs(30), "the set-up", |s| {
        s.account.phase == AccountPhase::FactorSetup
    })
    .await;
    let factors = old.factors();
    let e = factors.step_up_first(z(ONE_TIME), None).await.unwrap_err();
    assert!(e.is(409, "E_NEW_PASSWORD"), "{e:?}");
    // One a second for the account.
    h::advance_clock(&host, 2);
    let proof = factors
        .step_up_first(z(ONE_TIME), Some(z(CHOSEN)))
        .await
        .unwrap();
    factors.totp_begin(Some(proof)).await.unwrap();
    world::stop(old).await;
}

/// Whether the store's sealed state object is marked uploaded (`sealed_objects`' third element). Opens the store, so
/// the device's client must be stopped.
fn state_uploaded(cfg: &dilla_client::seams::InstanceConfig, kc: &Arc<MemoryKeychain>) -> bool {
    let core = dilla_client::store::open_store(cfg, kc.as_ref()).expect("the store opens");
    let raw = core.sealed_objects().expect("sealed objects");
    dilla_core::cbor::decode_strict(&raw, |d| {
        d.array(3)?;
        d.skip()?;
        d.skip()?;
        d.uint()
    })
    .expect("sealed objects shape")
        == 1
}

/// Every device is told of a change to the sign-in: another one within five seconds, on op 13's nudge alone, the one that
/// made it at its next start. Whoever put a notice away has not done so for the other device. The end of a sign-up is
/// told on no device but later ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_changed_sign_in_is_told_on_every_device() {
    use dilla_client::state::factors::SignInChangeKind;
    let told = |s: &AppState| {
        s.factors
            .notice(s.account.device_id)
            .map(|n| (n.named.kind, n.more, n.own))
    };
    let start = Duration::from_secs(30);
    let host = tokio::task::spawn_blocking(|| h::start_host("t4-told", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut ada = h::sign_up(&host, &invite, "ada", "Ada", "t4-told").await;
    let a = h::start(&ada).await;
    let s = h::wait_for(&a, start, "a's factors", |s| {
        online(s) && !s.factors.connected.is_empty()
    })
    .await;
    assert!(s.factors.registered.is_some());
    assert_eq!(told(&s), None, "the end of the sign-up");

    let b = h::second_device(&host, &mut ada, "t4-told").await;
    h::wait_for(&b, start, "b to list what is there", |s| {
        online(s) && told(s) == Some((SignInChangeKind::AppAdded, 0, false))
    })
    .await;

    let code = ada.next_code(&host);
    let factors = a.factors();
    let token = factors.step_up(StepUpMethod::Totp, z(&code)).await.unwrap();
    factors.regenerate_backup_codes(token).await.unwrap();
    // The added app is not answered yet, and weighs more than the codes.
    let s = h::wait_for(&b, Duration::from_secs(5), "b to be told", |s| {
        told(s) == Some((SignInChangeKind::AppAdded, 1, false))
    })
    .await;
    assert_eq!(told(&a.state().borrow()), None, "whoever did it knows");
    let app = s.factors.notice(s.account.device_id).unwrap().named;
    b.factors().answer_change(app.key(), false);
    let s = h::wait_for(&b, start, "b to go on to the codes", |s| {
        told(s) == Some((SignInChangeKind::NewCodes, 0, false))
    })
    .await;
    let codes = s.factors.notice(s.account.device_id).unwrap().named;
    b.factors().answer_change(codes.key(), true);
    h::wait_for(&b, start, "b to put it away", |s| told(s).is_none()).await;

    world::stop(a).await;
    let a = h::start(&ada).await;
    h::wait_for(&a, start, "a to say what it did", |s| {
        told(s) == Some((SignInChangeKind::NewCodes, 0, true))
    })
    .await;
    world::stop(a).await;
}
