//! Task 26's behaviour and keyboard tests for the factors area (standard procedure S5-S6), driven through the automation
//! build against a real dillad. `#[ignore]`d like every real-dillad suite (the desktop-gpui CI job runs them with
//! `--ignored` on Linux): run with `cargo test -p dilla-desktop --features automation --test factors -- --ignored`.
//!
//! The parity tests of S4 (`sign-in/*`, `factor/*`, `user-settings/sign-in*`) are not here yet: see the task report.

mod support;

use std::time::Duration;

use dilla_client::features::factors::StepUpMethod;
use dilla_parity::Driver;
use zeroize::Zeroizing;

use dilla_client::testing::scratch::ScratchDir;
use support::world;

const WAIT: Duration = Duration::from_secs(60);

fn scratch_dir(tag: &str) -> ScratchDir {
    ScratchDir::in_target(&format!("t26-{tag}"))
}

/// The login step, as a person types it: the server, then Tab to the username and the password, then Enter.
fn log_in(app: &mut Driver, server: &str, username: &str) {
    // A device with no account opens on the sign-up (Task 25); its link leads to the sign-in.
    app.wait_for("onboarding-signin", WAIT);
    app.click("onboarding-signin");
    app.wait_for("signin-server", WAIT);
    app.type_text("signin-server", server);
    app.press("tab");
    app.type_focused(username);
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
}

/// e2e/web/signin-order.spec.ts, "sign-in order: the password, then the factor, then the recovery key; a backup code waits
/// for the key": a second device logs in (step 1), gives the code in the six boxes, which send it on the sixth digit with
/// no press (step 2), meets a pasted backup code in the key field (named once it rests), then the key (step 3), then done.
/// A third device takes the backup-code path: the account still holds its ten codes until the key adds that device; then
/// nine.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn password_then_factor_then_recovery_key_backup_code_waits() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t26-order", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "t26-order"));
    world::clear_session(&ada);
    let first = rt.block_on(world::start(&ada));
    rt.block_on(world::wait_for(&first, WAIT, "ada online", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
    }));
    let code = ada.next_code(&host);
    let codes = rt.block_on(async {
        let token = first
            .factors()
            .step_up(StepUpMethod::Totp, Zeroizing::new(code))
            .await
            .unwrap();
        first
            .factors()
            .regenerate_backup_codes(token)
            .await
            .unwrap()
    });

    // The second device: login, code, key, done.
    let root = scratch_dir("second");
    let mut app = Driver::launch(&root);
    log_in(&mut app, &host.public, "ada");
    app.wait_for("signin-code", WAIT);
    let code = ada.next_code(&host);
    app.type_text("signin-code", &code);
    // Verify (the sixth digit's own send after its 350 ms rest is `code::tests` on the test clock: the automation
    // build's frames do not run that timer between commands).
    app.click("signin-verify");
    app.wait_for("signin-key", WAIT);
    // A backup code in the key field: the key is not ready (its 600 ms note is likewise timer-driven, unchecked here).
    app.type_text("signin-key", &codes.0[1]);
    app.click("signin-add");
    assert!(app.element("signin-open").is_none());
    app.click("signin-key");
    app.press("ctrl-a");
    app.type_focused(&ada.recovery_key);
    app.click("signin-add");
    app.wait_for("signin-open", WAIT);
    app.click("signin-open");
    drop(app);

    // The third device: login, a backup code held, then the key.
    let root = scratch_dir("third");
    let mut app = Driver::launch(&root);
    log_in(&mut app, &host.public, "ada");
    app.wait_for("signin-use-backup", WAIT);
    app.click("signin-use-backup");
    app.wait_for("signin-backup", WAIT);
    app.type_text("signin-backup", &codes.0[2].to_lowercase());
    app.press("enter");
    app.wait_for("signin-key", WAIT);
    let left = rt.block_on(first.factors().refresh()).unwrap().unwrap();
    assert_eq!(
        left.backup_codes_left, 10,
        "the held code waits for the key"
    );
    app.type_text("signin-key", &ada.recovery_key);
    app.click("signin-add");
    app.wait_for("signin-open", WAIT);
    let left = rt.block_on(first.factors().refresh()).unwrap().unwrap();
    assert_eq!(left.backup_codes_left, 9);
    drop(app);
}

/// S6: the sign-in's focus order (server, username, password) and the code boxes' keys: digits advance, Backspace moves
/// back, Enter submits; a refused code takes the person back to the login with focus on the password.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn keyboard_factors_focus_order() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t26-keys", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "t26-keys"));
    world::clear_session(&ada);
    let root = scratch_dir("keys");
    let mut app = Driver::launch(&root);
    // A device with no account opens on the sign-up (Task 25); its link leads to the sign-in.
    app.wait_for("onboarding-signin", WAIT);
    app.click("onboarding-signin");
    app.wait_for("signin-server", WAIT);
    app.click("signin-server");
    app.type_focused(&host.public);
    app.press("tab");
    app.type_focused("ada");
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("signin-code", WAIT);
    // A wrong code (the right one with its last digit changed), typed digit by digit, is sent on the sixth.
    let right = ada.next_code(&host);
    let last = right.as_bytes()[5];
    let wrong = format!(
        "{}{}",
        &right[..5],
        char::from(if last == b'9' { b'0' } else { last + 1 })
    );
    app.type_text("signin-code", &wrong);
    // Enter in the boxes submits.
    app.press("enter");
    // Refused: the login again, the password emptied and focused.
    app.wait_for("signin-continue", WAIT);
    app.wait_for("signin-password", WAIT);
    // Backspace in the boxes moves back: on the next code step, five digits, Backspace, two more, then Enter.
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("signin-code", WAIT);
    let code = ada.next_code(&host);
    app.type_text("signin-code", &code[..5]);
    app.press("backspace");
    app.type_focused(&code[4..]);
    app.press("enter");
    app.wait_for("signin-key", WAIT);
}

/// The shipping window (the automation build, `Launch::live`) end to end from an invite link: the sign-up's steps, then
/// its factor step (an authenticator app). The code boxes hold the keyboard; six typed digits are sent with no press; a
/// wrong code is refused and said under the boxes, which are emptied and keep the keyboard for another. (Before the
/// fix the boxes' own reset said "changed" and the step took the refusal back at once: the field stood empty and
/// silent, as if the digits had never arrived.)
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn signup_factor_step_takes_typed_digits_and_says_a_wrong_code() {
    use dilla_core::ids::DeviceId;
    use dilla_testkit::HttpDs;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t28-ship-factor", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let ivar = rt.block_on(world::sign_up(
        &host,
        &invite,
        "ivar",
        "Ivar",
        "t28-ship-factor",
    ));
    let community = world::community(&host, &ivar, "Midgard Crew", &[]);
    let code = HttpDs::with_session(
        &host.public,
        DeviceId::from_bytes(ivar.device_id),
        ivar.token.clone(),
    )
    .unwrap()
    .create_invite(&community, 8, 3600)
    .unwrap();
    let link = format!("{}/i/{code}", host.public.trim_end_matches('/'));

    let root = scratch_dir("ship-factor");
    let mut app = Driver::launch(&root);
    app.wait_for("onboarding-invite", WAIT);
    app.type_text("onboarding-invite", &link);
    app.press("enter");
    app.wait_for("onboarding-confirm", WAIT);
    app.press("enter");
    app.wait_for("onboarding-username", WAIT);
    app.type_text("onboarding-username", "newbie");
    app.press("tab");
    app.type_focused(world::PASSWORD);
    app.press("enter");
    app.wait_for("onboarding-key", WAIT);
    app.click("onboarding-ack");
    app.click("onboarding-next");
    // Step 4: the choice (an authenticator app is the default), Continue, then the app step with the boxes focused.
    app.wait_for("factor-kind", WAIT);
    app.click("factor-submit");
    app.wait_for("factor-totp-code", WAIT);
    let deadline = std::time::Instant::now() + WAIT;
    while app.focused().as_deref() != Some("factor-totp-code") {
        assert!(
            std::time::Instant::now() < deadline,
            "the code boxes take the keyboard once the secret is shown"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(app.element("factor-code-error").is_none());
    // Six digits as a person types them, then Enter in the boxes (the sixth digit's own send after its 350 ms rest is
    // `code::tests` on the test clock: the automation build's frames do not run that timer between commands). The
    // app's secret never leaves the window, so the code is one no authenticator shows now (a one-in-a-million miss
    // aside).
    app.type_focused("000000");
    app.press("enter");
    let deadline = std::time::Instant::now() + WAIT;
    while app.element("factor-code-error").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the wrong code is refused and said"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // The refusal stays on show and the emptied boxes keep the keyboard for another code.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            app.element("factor-code-error").is_some(),
            "the refusal stays"
        );
    }
    assert_eq!(app.focused().as_deref(), Some("factor-totp-code"));
    drop(app);
}

/// Integration 3, step 0 item 1 (ForgetBrowser after a shell existed): the shell ran with the client (the voice,
/// attachments, threads, ring, search and the other app-wide hooks took it), then the forced factor screen's Forget
/// this device. Every app-wide holder lets go of the client, so the store really closes and is wiped: the instance is
/// no longer listed, its data dir and its keychain entry are gone, and the app is back on the sign-in. Before the fix
/// the wipe never ran (the client stayed shared: `E_FORGET_STORE`).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn forget_after_the_shell_closes_and_wipes_the_store(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t26-forget-shell", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let ada = rt.block_on(world::sign_up(
        &host,
        &invite,
        "ada",
        "Ada",
        "t26-forget-shell",
    ));
    world::community(&host, &ada, "Forget", &[]);
    world::clear_session(&ada);
    let client = rt.block_on(world::start(&ada));
    rt.block_on(world::wait_for(&client, WAIT, "ada online", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
            && !s.channels.is_empty()
    }));
    let probe = client.store_probe();
    let cfg = ada.cfg.clone();
    // `<root>/instances/<n>`: the data root the app lists its instances in.
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();
    assert!(
        dilla_client::instances::Instances::load(&root)
            .unwrap()
            .get(cfg.id)
            .is_some()
    );
    assert!(cfg.data_dir.exists());
    use dilla_client::seams::Keychain as _;
    let account = dilla_client::store::store_keychain_account(&cfg).unwrap();
    assert!(ada.kc.get(&account).unwrap().is_some());
    let client = Rc::new(client);
    let weak = Rc::downgrade(&client);
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.clone()), ada.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(client);
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    // The shell draws a few frames with the running client: every app-wide hook takes it.
    for _ in 0..5 {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(50));
    }
    // Re-review N1: an open emoji grid holds the client (its pick sends a reaction on it); release lets go of it.
    vcx.update(|window, cx| {
        let ctx = dilla_desktop::slots::SlotCx {
            client: weak.upgrade(),
            ..dilla_desktop::slots::SlotCx::default()
        };
        dilla_desktop::screens::reactions::picker::open(
            dilla_desktop::screens::reactions::picker::Target::Composer,
            &ctx,
            None,
            None,
            window,
            cx,
        );
    });
    // The account owes a factor now: the forced screen, and its Forget this device.
    app.update_in(vcx, |a, window, cx| a.forget_from_forced(window, cx));
    // Final review M1: a Forget's wipe is pending from its start, as a Sign out's is: a reopened window's start of the
    // instance waits for it instead of meeting the store and key being deleted.
    let id = cfg.id;
    assert!(
        vcx.update(|_, cx| dilla_desktop::windows::wipe_pending(cx, id)),
        "the Forget's wipe is pending"
    );
    let deadline = std::time::Instant::now() + WAIT;
    let signed_out =
        |vcx: &mut gpui::VisualTestContext| app.read_with(vcx, |a, _| a.shows_sign_in());
    while !(probe.is_closed() && !cfg.data_dir.exists() && signed_out(vcx)) {
        assert!(
            std::time::Instant::now() < deadline,
            "the store closes and is wiped, then the sign-in (closed: {}, dir left: {}, sign-in: {})",
            probe.is_closed(),
            cfg.data_dir.exists(),
            signed_out(vcx)
        );
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_millis(20));
        vcx.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(20));
    }
    vcx.run_until_parked();
    assert!(
        !vcx.update(|_, cx| dilla_desktop::windows::wipe_pending(cx, id)),
        "the wipe ended"
    );
    let listed = dilla_client::instances::Instances::load(&root).unwrap();
    assert!(listed.get(cfg.id).is_none(), "the instance is forgotten");
    assert!(ada.kc.get(&account).unwrap().is_none(), "its key is gone");
}

/// Integration 3, step 3 (Task 16's Devices "Sign out" with step 0 item 1's release path): a device that signs itself out
/// and removes itself (`profile.signed_out`) has its store wiped through the same path as Forget, after the shell had
/// it: the store closes, the data dir, the list entry and the key go, and the app shows the sign-in.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn signing_out_this_device_wipes_its_store_after_the_shell(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t16-sign-out", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "t16-sign-out"));
    world::community(&host, &ada, "Sign out", &[]);
    world::clear_session(&ada);
    let client = rt.block_on(world::start(&ada));
    rt.block_on(world::wait_for(&client, WAIT, "ada online", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
            && !s.channels.is_empty()
    }));
    let probe = client.store_probe();
    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();
    use dilla_client::seams::Keychain as _;
    let account = dilla_client::store::store_keychain_account(&cfg).unwrap();
    let devices = client.devices();
    let client = Rc::new(client);
    let weak = Rc::downgrade(&client);
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.clone()), ada.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(client);
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    for _ in 0..5 {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(50));
    }
    // Settings -> Devices opens over the shell (review M5: the real path): its view keeps the client between frames.
    app.update_in(vcx, |a, window, cx| {
        a.open_route(
            &dilla_desktop::router::Route::Settings(Some(
                dilla_desktop::router::UserSection::Devices,
            )),
            window,
            cx,
        )
    });
    for _ in 0..5 {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "settings");
    let held = vcx.update(|_, cx| {
        let c = weak.upgrade().expect("the client runs");
        dilla_desktop::release::holders_of(&c, cx)
    });
    assert!(
        held > 0,
        "the Devices section registered its hold on the client"
    );
    // Its Sign out (the key dialog's call), then nothing of the client is kept here.
    let signed_out_at = std::time::Instant::now();
    let mut answer = devices.sign_out_and_remove(Zeroizing::new(ada.recovery_key.clone()));
    drop(devices);
    let deadline = std::time::Instant::now() + WAIT;
    let on_sign_in =
        |vcx: &mut gpui::VisualTestContext| app.read_with(vcx, |a, _| a.shows_sign_in());
    let mut answered = None;
    while !(probe.is_closed() && !cfg.data_dir.exists() && on_sign_in(vcx)) {
        if answered.is_none()
            && let Ok(r) = answer.try_recv()
        {
            answered = Some(r);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "signed out: the store closes and is wiped, then the sign-in (answer: {answered:?}, closed: {}, dir left: {}, \
             sign-in: {})",
            probe.is_closed(),
            cfg.data_dir.exists(),
            on_sign_in(vcx)
        );
        // No frame is asked for: the wipe must not wait for the window to draw (review M5).
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    // No holder outlived the release: the wipe went straight through, not through the store-open fallback (which first
    // waits 5 s for the last handle, then retries every second).
    assert!(
        signed_out_at.elapsed() < Duration::from_secs(4),
        "wiped without waiting for a frame or a retry ({:?})",
        signed_out_at.elapsed()
    );
    let listed = dilla_client::instances::Instances::load(&root).unwrap();
    assert!(listed.get(cfg.id).is_none(), "the instance is forgotten");
    assert!(ada.kc.get(&account).unwrap().is_none(), "its key is gone");
}

/// The instance refuses a device that signs itself out as it refuses a removed one. The person did it here, so the window
/// goes to the sign-in, and never shows the signed-out screen on its way.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_sign_out_made_here_never_shows_the_removed_screen(cx: &mut gpui::TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let tag = "qf-sign-out";
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host(tag, "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", tag));
    world::community(&host, &ada, "Sign out", &[]);
    world::clear_session(&ada);
    let root = ada.cfg.data_dir.ancestors().nth(2).unwrap().to_path_buf();
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root), ada.kc.clone());
    launch.shipping = false;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    let shown = Rc::new(RefCell::new(Vec::new()));
    let seen = shown.clone();
    vcx.update(|_, cx| {
        let note = move |app: gpui::Entity<dilla_desktop::app::AppView>, cx: &mut gpui::App| {
            seen.borrow_mut().push(app.read(cx).screen_name());
        };
        cx.observe(&app, note).detach();
    });
    let until = |vcx: &mut gpui::VisualTestContext,
                 what: &str,
                 done: &mut dyn FnMut(&mut gpui::VisualTestContext) -> bool| {
        let deadline = std::time::Instant::now() + WAIT;
        while !done(vcx) {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            vcx.run_until_parked();
            vcx.executor().advance_clock(Duration::from_millis(20));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut devices = None;
    until(vcx, "the shell, online", &mut |vcx| {
        let shell = app.read_with(vcx, |a, _| a.shell());
        let client = shell.and_then(|s| s.read_with(vcx, |s, _| s.client().cloned()));
        devices = client.and_then(|c| {
            let online = c.state().borrow().connection.status
                == dilla_client::state::ConnectionStatus::Online;
            online.then(|| c.devices())
        });
        devices.is_some() && app.read_with(vcx, |a, _| a.screen_name()) == "shell"
    });
    let key = Zeroizing::new(ada.recovery_key.clone());
    let answer = devices.take().unwrap().sign_out_and_remove(key);
    until(vcx, "the sign-in", &mut |vcx| {
        app.read_with(vcx, |a, _| a.shows_sign_in()) && !ada.cfg.data_dir.exists()
    });
    rt.block_on(answer).unwrap().expect("signed out");
    // Longer than a refusal takes to be confirmed.
    let settled = std::time::Instant::now() + Duration::from_secs(5);
    until(vcx, "nothing more", &mut |_| {
        std::time::Instant::now() > settled
    });
    assert!(!shown.borrow().contains(&"fatal"), "{:?}", shown.borrow());
    assert!(app.read_with(vcx, |a, _| a.shows_sign_in()));
}

/// Re-review round 2, C: a Sign out whose old client a leftover holder keeps waits for it; the window closes and the
/// instance opens again from the manager. The reopened window does not start the instance on the old store (its
/// auto-start is refused, saying why), and nothing of the store goes while the old client lives. Once the holder lets
/// go, the wipe completes although its window is gone, the pending flag clears (the reopened sign-in drops its note),
/// and a sign-in on the instance works.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_pending_wipe_survives_its_window_and_refuses_the_reopened_start(
    cx: &mut gpui::TestAppContext,
) {
    use std::rc::Rc;
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("rr2-wipe-reopen", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(
        &host,
        &invite,
        "ada",
        "Ada",
        "rr2-wipe-reopen",
    ));
    world::community(&host, &ada, "Reopen", &[]);
    world::clear_session(&ada);
    let client = rt.block_on(world::start(&ada));
    rt.block_on(world::wait_for(&client, WAIT, "ada online", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
            && !s.channels.is_empty()
    }));
    let probe = client.store_probe();
    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();
    let devices = client.devices();
    let client = Rc::new(client);
    // The leftover holder: a handle no release reaches.
    let leftover = client.clone();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.clone()), ada.kc.clone());
    launch.shipping = false;
    launch.instance = Some(cfg.id);
    let reopen = launch.clone();
    launch.resume = false;
    launch.handoff = Some(client);
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    for _ in 0..5 {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
    let mut answer = devices.sign_out_and_remove(Zeroizing::new(ada.recovery_key.clone()));
    drop(devices);
    let id = cfg.id;
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let pending = vcx.update(|_, cx| dilla_desktop::windows::wipe_pending(cx, id));
        if pending && app.read_with(vcx, |a, _| a.shows_sign_in()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the wipe waits for the leftover holder (answer: {:?})",
            answer.try_recv()
        );
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(20));
    }
    // The window closes; the instance opens again from the manager (its auto-start).
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    cx.update(|cx| {
        dilla_desktop::windows::open_instance(cx, &reopen, cfg.clone(), None, true)
            .expect("the instance opens again")
    });
    let again = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .filter_map(|w| w.downcast::<dilla_desktop::app::AppView>())
                .next_back()
        })
        .expect("the reopened window");
    let store_note =
        dilla_desktop::strings::tf("factor.error.other", &[("code", "E_FORGET_STORE")]);
    for _ in 0..10 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(20));
    }
    let (screen, banner) = again
        .update(cx, |a, _, cx| (a.screen_name(), a.sign_in_banner(cx)))
        .unwrap();
    assert_eq!(
        screen, "sign-in",
        "the reopened window's auto-start is refused"
    );
    assert_eq!(banner.as_deref(), Some(store_note.as_str()), "it says why");
    assert!(
        cfg.data_dir.exists() && !probe.is_closed(),
        "the old store is untouched while its client lives"
    );
    assert!(cx.update(|cx| dilla_desktop::windows::wipe_pending(cx, id)));
    // The holder lets go: the wipe completes although its window is gone.
    drop(leftover);
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let pending = cx.update(|cx| dilla_desktop::windows::wipe_pending(cx, id));
        let banner = again.update(cx, |a, _, cx| a.sign_in_banner(cx)).unwrap();
        if probe.is_closed() && !cfg.data_dir.exists() && !pending && banner.is_none() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the wipe completes (closed: {}, dir left: {}, pending: {pending}, banner: {banner:?})",
            probe.is_closed(),
            cfg.data_dir.exists()
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(500));
        std::thread::sleep(Duration::from_millis(20));
    }
    // A sign-in on the instance works again: a new device of the account, on a fresh store.
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    let new_cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(cfg.server.clone())
        .unwrap();
    let mut flow = dilla_client::signin::SignIn::new(new_cfg.clone(), kc.clone()).unwrap();
    rt.block_on(async {
        flow.login(&ada.username, world::PASSWORD)
            .await
            .expect("the password");
        flow.code(&ada.next_code(&host)).await.expect("the code");
        flow.add_device(&ada.recovery_key)
            .await
            .expect("the recovery key");
    });
    drop(flow);
    let signed_in = dilla_client::Client::start(new_cfg, kc).expect("the new session starts");
    drop(signed_in);
}

/// required-factor.spec.ts's Cleo: Ivar's server and an invite to it; Cleo signs up through the invite on a data root of
/// her own (the sign-up screen's `Signup`) and closes the app at the factor choice. Answers the host, the community,
/// Cleo's data root and keychain.
fn cleo_left_at_the_choice(
    rt: &tokio::runtime::Runtime,
    tag: &str,
) -> (
    world::Host,
    [u8; 16],
    ScratchDir,
    std::sync::Arc<dilla_client::keychain::MemoryKeychain>,
) {
    use dilla_client::features::signup::Signup;
    use dilla_core::ids::DeviceId;
    use dilla_testkit::HttpDs;
    let host = world::start_host(tag, "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let ivar = rt.block_on(world::sign_up(&host, &invite, "ivar", "Ivar", tag));
    let community = world::community(&host, &ivar, "Midgard Crew", &[]);
    let code = HttpDs::with_session(
        &host.public,
        DeviceId::from_bytes(ivar.device_id),
        ivar.token.clone(),
    )
    .unwrap()
    .create_invite(&community, 8, 3600)
    .unwrap();
    let root = scratch_dir(&format!("{tag}-cleo"));
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    rt.block_on(async {
        let mut signup = Signup::new(cfg.clone(), kc.clone()).unwrap();
        signup.begin().await.expect("keys");
        signup
            .submit(&code, "cleo", Some(world::PASSWORD))
            .await
            .expect("the account");
    });
    drop(ivar);
    (host, community, root, kc)
}

/// The app opened again on Cleo's data root (resume): the window starts her client itself.
fn reopen<'a>(
    cx: &'a mut gpui::TestAppContext,
    root: &std::path::Path,
    kc: &std::sync::Arc<dilla_client::keychain::MemoryKeychain>,
) -> (
    gpui::Entity<dilla_desktop::app::AppView>,
    &'a mut gpui::VisualTestContext,
) {
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.shipping = false;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    (app, vcx)
}

/// Somebody who gives up a sign-up at its factor step (Forget this device) and signs in with an account they had: a
/// factor that one owes is not "New account, step 4 of 6".
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_given_up_sign_up_makes_no_later_account_new(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::signup::Signup;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("given-up-sign-up", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let root = scratch_dir("given-up-sign-up");
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    let client = rt.block_on(async {
        let mut signup = Signup::new(cfg.clone(), kc.clone()).unwrap();
        signup.begin().await.expect("keys");
        signup
            .submit(&invite, "ada", Some(world::PASSWORD))
            .await
            .expect("the account");
        let (cfg, kc) = (cfg.clone(), kc.clone());
        tokio::task::spawn_blocking(move || dilla_client::Client::start(cfg, kc).expect("starts"))
            .await
            .unwrap()
    });
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(std::rc::Rc::new(client));
    launch.after_signup = true;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    pump_until(vcx, "the factor step", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    assert!(app.read_with(vcx, |a, _| a.is_after_signup()));
    let page = app.read_with(vcx, |a, _| a.factor()).expect("the page");
    page.update(vcx, |_, cx| {
        cx.emit(dilla_desktop::screens::factor::forced::ForcedEvent::Forget)
    });
    drop(page);
    pump_until(vcx, "the sign-in", |vcx| {
        app.read_with(vcx, |a, _| a.shows_sign_in())
    });
    assert!(!app.read_with(vcx, |a, _| a.is_after_signup()));
}

/// The workspace window of a new account does not open: this window goes on in its place, and the backup codes, which
/// nobody has seen yet, are shown.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_workspace_that_does_not_open_loses_no_backup_codes(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::signup::Signup;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("no-workspace", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let root = scratch_dir("no-workspace");
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    let client = rt.block_on(async {
        let mut signup = Signup::new(cfg.clone(), kc.clone()).unwrap();
        signup.begin().await.expect("keys");
        signup
            .submit(&invite, "ada", Some(world::PASSWORD))
            .await
            .expect("the account");
        let (cfg, kc) = (cfg.clone(), kc.clone());
        tokio::task::spawn_blocking(move || dilla_client::Client::start(cfg, kc).expect("starts"))
            .await
            .unwrap()
    });
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.resume = false;
    launch.handoff = Some(std::rc::Rc::new(client));
    launch.after_signup = true;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    pump_until(vcx, "the factor step", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    for _ in 0..40 {
        pump(vcx);
    }
    let setup = app
        .read_with(vcx, |a, _| a.factor())
        .expect("the factor step")
        .read_with(vcx, |f, _| f.setup());
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    let mut secret = None;
    pump_until(vcx, "the app step's secret", |vcx| {
        secret = setup.read_with(vcx, |s, _| s.shown_secret());
        secret.is_some()
    });
    let code = world::totp_code(&secret.unwrap(), world::clock_now(&host) / 30);
    dilla_desktop::REFUSE_WINDOW.set(true);
    type_digits(vcx, &code);
    pump_until(vcx, "the done step", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "done")
    });
    assert!(
        !dilla_desktop::REFUSE_WINDOW.get(),
        "a window was asked for"
    );
    let done = app.read_with(vcx, |a, _| a.done()).expect("the done step");
    assert_eq!(done.read_with(vcx, |d, _| d.code_count()), 10);
}

/// Types `digits` key by key into the focused element (each a key press of its own, as in the code boxes).
fn type_digits(vcx: &mut gpui::VisualTestContext, digits: &str) {
    for d in digits.chars() {
        vcx.simulate_keystrokes(&d.to_string());
        vcx.run_until_parked();
    }
}

fn pump(vcx: &mut gpui::VisualTestContext) {
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_millis(50));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(20));
}

fn pump_until(
    vcx: &mut gpui::VisualTestContext,
    what: &str,
    mut pred: impl FnMut(&mut gpui::VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        pump(vcx);
        if pred(vcx) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
    }
}

/// e2e/web/second-factor.spec.ts, "second factor: sign-up step 5, a code and a backup code on new browsers, a wrong code,
/// Settings → Sign-in". In the app: Ada's sign-up (the sign-up screen's `Signup`) hands its client to the workspace
/// window, which shows the factor step; a wrong code is refused with the field focused for another, the right one adds
/// the app and the done step shows ten backup codes. Settings → Sign-in's facts: the app is on, no passkey, ten codes,
/// and the only factor cannot be removed. Then new devices: a backup code with the key signs one in and leaves nine; a
/// wrong code on another is refused at the login. (A code and the key on a second device is
/// [`password_then_factor_then_recovery_key_backup_code_waits`]; new codes behind the step-up are the client's
/// `step_up_backup_codes_remove_and_password`; the same step in the shipping window is
/// [`signup_factor_step_takes_typed_digits_and_says_a_wrong_code`].)
///
/// The digits always reached the boxes. What this test met was the boxes' reset of a refused code saying "changed",
/// which made the step take its refusal back at once (an empty, silent field); and a handed-over client that still
/// owed its factor drew the forced screen instead of the sign-up's step 4.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn signup_factor_code_backup_code_wrong_code_settings(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::factors::FactorKind;
    use dilla_client::features::signup::Signup;
    use dilla_client::signin::{Owed, SignIn, SignInError};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t28-signup-factor", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let root = scratch_dir("t28-signup-factor-ada");
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&host.public).unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    let key = rt.block_on(async {
        let mut signup = Signup::new(cfg.clone(), kc.clone()).unwrap();
        let key = signup.begin().await.expect("keys");
        signup
            .submit(&invite, "ada", Some(world::PASSWORD))
            .await
            .expect("the account");
        key
    });
    let recovery = key.hyphenated();
    let client = std::rc::Rc::new(rt.block_on(async {
        let (cfg, kc) = (cfg.clone(), kc.clone());
        tokio::task::spawn_blocking(move || dilla_client::Client::start(cfg, kc).expect("starts"))
            .await
            .unwrap()
    }));
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(client.clone());
    launch.after_signup = true;
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    pump_until(vcx, "the factor step", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    // The window settles on the step it shows (the client's first states may draw it again).
    for _ in 0..40 {
        pump(vcx);
    }
    let factor = app
        .read_with(vcx, |a, _| a.factor())
        .expect("the factor step");
    let setup = factor.read_with(vcx, |f, _| f.setup());
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    for _ in 0..10 {
        pump(vcx);
    }
    assert_eq!(
        app.read_with(vcx, |a, _| a.factor()).map(|f| f.entity_id()),
        Some(factor.entity_id()),
        "the step on show is the one driven"
    );
    let mut secret = None;
    pump_until(vcx, "the app step's secret", |vcx| {
        secret = setup.read_with(vcx, |s, _| s.shown_secret());
        secret.is_some()
    });
    let secret = secret.unwrap();
    // A wrong code: refused, said, and the field keeps the keyboard for another.
    let right = world::totp_code(&secret, world::clock_now(&host) / 30);
    let last = right.as_bytes()[5];
    let wrong = format!(
        "{}{}",
        &right[..5],
        char::from(if last == b'9' { b'0' } else { last + 1 })
    );
    type_digits(vcx, &wrong);
    pump_until(vcx, "the refusal", |vcx| {
        setup.read_with(vcx, |s, _| s.code_problem()) == Some("factor.error.code")
    });
    assert!(
        vcx.update(|window, cx| setup.read(cx).code_focused(window, cx)),
        "the code field has the keyboard"
    );
    assert!(
        setup.read_with(vcx, |s, cx| s.code_invalid(cx)),
        "the refused boxes are red"
    );
    // Back to the choice and the app again: a new secret, and the boxes start plain, not in the old red.
    setup.update_in(vcx, |s, window, cx| s.press_back(window, cx));
    pump(vcx);
    assert_eq!(setup.read_with(vcx, |s, _| s.step_name()), "Choose");
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    let mut again = None;
    pump_until(vcx, "the app step's new secret", |vcx| {
        again = setup.read_with(vcx, |s, _| s.shown_secret());
        again.is_some()
    });
    assert!(
        !setup.read_with(vcx, |s, cx| s.code_invalid(cx)),
        "the app step again: plain boxes"
    );
    let secret = again.unwrap();
    let right = world::totp_code(&secret, world::clock_now(&host) / 30);
    // The right code adds the app; the done step (step 6) shows the backup codes: collapsed under their count until
    // Show, then ten, and Open dilla waits for their tick.
    type_digits(vcx, &right);
    pump_until(vcx, "the done step", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "done")
    });
    let done = app.read_with(vcx, |a, _| a.done()).expect("the done step");
    assert_eq!(done.read_with(vcx, |d, _| d.code_count()), 10);
    assert!(
        done.read_with(vcx, |d, _| d.shown_codes()).is_none(),
        "collapsed until Show"
    );
    done.update(vcx, |d, cx| d.press_show(cx));
    let codes = done
        .read_with(vcx, |d, _| d.shown_codes())
        .expect("the codes on show");
    assert_eq!(codes.len(), 10);
    done.update(vcx, |d, cx| d.press_open(cx));
    pump(vcx);
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "done",
        "Open dilla waits for the codes' tick"
    );
    done.update(vcx, |d, cx| {
        d.press_saved(cx);
        d.press_open(cx);
    });
    pump_until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "shell")
    });
    assert_eq!(
        done.read_with(vcx, |d, _| d.code_count()),
        0,
        "the codes go with the step"
    );
    let factors = rt
        .block_on(client.factors().refresh())
        .unwrap()
        .expect("the factors");
    // Settings → Sign-in's facts: the app is on, no passkey, ten codes.
    assert!(
        factors.totp.is_some() && factors.passkeys.is_empty(),
        "{factors:?}"
    );
    assert_eq!(factors.backup_codes_left, 10);
    assert!(!factors.owed);
    // The only factor cannot be removed (the Sign-in section's Remove is disabled with the reason; the instance agrees).
    // The code that added the app does not work again.
    world::advance_clock(&host, 30);
    let code = world::totp_code(&secret, world::clock_now(&host) / 30);
    let token = rt
        .block_on(
            client
                .factors()
                .step_up(StepUpMethod::Totp, Zeroizing::new(code)),
        )
        .expect("the code steps up");
    let e = rt
        .block_on(client.factors().remove(token, FactorKind::Totp))
        .unwrap_err();
    assert_eq!(e.status, 409, "{e:?}");

    // A new device: the login, a backup code instead of the app's, then the key: nine codes left.
    let new_device = |tag: &str| {
        let r = scratch_dir(tag);
        let c = dilla_client::instances::Instances::load(&r)
            .unwrap()
            .add(url::Url::parse(&host.public).unwrap())
            .unwrap();
        (r, c)
    };
    let (_r3, c3) = new_device("t28-signup-factor-third");
    rt.block_on(async {
        let mut flow = SignIn::new(
            c3,
            std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new()),
        )
        .unwrap();
        assert_eq!(
            flow.login("ada", world::PASSWORD).await.unwrap(),
            Owed::Code
        );
        flow.add_device_with_backup(&codes[0], &recovery)
            .await
            .expect("a backup code and the key");
    });
    let left = rt.block_on(client.factors().refresh()).unwrap().unwrap();
    assert_eq!(left.backup_codes_left, 9);
    // A wrong code on a fourth: refused at the login.
    let (_r4, c4) = new_device("t28-signup-factor-fourth");
    rt.block_on(async {
        let mut flow = SignIn::new(
            c4,
            std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new()),
        )
        .unwrap();
        assert_eq!(
            flow.login("ada", world::PASSWORD).await.unwrap(),
            Owed::Code
        );
        let right = world::totp_code(&secret, world::clock_now(&host) / 30);
        let last = right.as_bytes()[5];
        let wrong = format!(
            "{}{}",
            &right[..5],
            char::from(if last == b'9' { b'0' } else { last + 1 })
        );
        assert_eq!(
            flow.code(&wrong).await.unwrap_err(),
            SignInError::CodeFailed
        );
    });
    drop(app);
}

/// e2e/web/required-factor.spec.ts, "a sign-up left at the factor choice meets the forced screen on reopening": Cleo's
/// account owes its factor; the app opened again shows the forced screen (the set-up's choice, with Forget this device
/// as its only way out), never the shell.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn abandoned_factor_choice_meets_forced_screen(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (_host, _community, root, kc) = cleo_left_at_the_choice(&rt, "t28-cleo-forced");
    let (app, vcx) = reopen(cx, &root, &kc);
    pump_until(vcx, "the forced screen", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    let setup = app
        .read_with(vcx, |a, cx| a.factor().map(|f| f.read(cx).setup()))
        .expect("the forced screen's set-up");
    assert_eq!(
        setup.read_with(vcx, |s, _| s.step_name()),
        "Choose",
        "the choice"
    );
    for _ in 0..10 {
        pump(vcx);
    }
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "factor",
        "never the shell"
    );
    assert!(app.read_with(vcx, |a, _| a.shell().is_none()));
    drop(app);
}

/// e2e/web/required-factor.spec.ts, "a sign-up left at the factor choice joins the invited server after the forced
/// set-up": on the reopened forced screen Cleo sets an authenticator app up (its code from the shown secret, then the
/// backup codes saved, then Done); the app goes on, joins the server the sign-up's invite named and shows the done step,
/// and her client lists that server.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn forced_setup_then_joins_invited_server(cx: &mut gpui::TestAppContext) {
    forced_setup_joins(cx, "t28-cleo-joins", false);
}

/// [`forced_setup_then_joins_invited_server`] on a window slow to draw the shell the set-up hands over to (a loaded
/// machine) while the instance answers at once: the client is ready before the shell looks at it
/// ([`dilla_desktop::app::AppView::hold_shell_until_ready`]). The alpha.17 release run met this by chance: the shell
/// took the ready client for one that was ready from its start, never looked for the kept join, and the done step
/// never came.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn forced_setup_on_a_slow_window_still_joins_invited_server(cx: &mut gpui::TestAppContext) {
    forced_setup_joins(cx, "t28-cleo-slow", true);
}

/// Cleo's forced set-up to the done step and the invited server listed; `slow`: the shell holds until the client's ready.
fn forced_setup_joins(cx: &mut gpui::TestAppContext, tag: &str, slow: bool) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (host, community, root, kc) = cleo_left_at_the_choice(&rt, tag);
    let (app, vcx) = reopen(cx, &root, &kc);
    pump_until(vcx, "the forced screen", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    let setup = app
        .read_with(vcx, |a, cx| a.factor().map(|f| f.read(cx).setup()))
        .expect("the forced screen's set-up");
    // The choice's Continue (an authenticator app), clicked where it is drawn (the button's wiring, not only the
    // function); then the app step shows its secret.
    pump(vcx);
    let next = vcx
        .debug_bounds("factor-submit")
        .expect("the choice's Continue is drawn");
    vcx.simulate_click(next.center(), gpui::Modifiers::none());
    let mut secret = None;
    pump_until(vcx, "the app step's secret", |vcx| {
        secret = setup.read_with(vcx, |s, _| s.shown_secret());
        secret.is_some()
    });
    // The person types the code their app shows into the code boxes (focused by the step): the sixth digit sends it.
    let code = world::totp_code(&secret.unwrap(), world::clock_now(&host) / 30);
    vcx.simulate_input(&code);
    pump_until(vcx, "the backup codes", |vcx| {
        setup.read_with(vcx, |s, _| s.step_name()) == "Codes"
    });
    setup.update(vcx, |s, cx| s.tick_saved(cx));
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    pump_until(vcx, "the set-up's done step", |vcx| {
        setup.read_with(vcx, |s, _| s.step_name()) == "Done"
    });
    if slow {
        app.update(vcx, |a, _| a.hold_shell_until_ready());
    }
    let forced = app.read_with(vcx, |a, _| a.factor().map(|f| f.entity_id()));
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    // The app goes on: the invite's server is joined and the done step shows. The screens on the way are kept: the
    // client's read of the factor, still out when the shell takes over, never brings a new forced screen back, and the
    // done step, once shown, stays.
    let mut screens = vec![];
    pump_until(vcx, "the done step", |vcx| {
        let now = app.read_with(vcx, |a, _| match a.factor().map(|f| f.entity_id()) {
            Some(view) if Some(view) != forced => "factor again",
            _ => a.screen_name(),
        });
        if screens.last() != Some(&now) {
            screens.push(now);
        }
        now == "done"
    });
    assert!(
        !screens.contains(&"factor again"),
        "the forced screen came back after the set-up's Done: {screens:?}"
    );
    for _ in 0..20 {
        pump(vcx);
        assert_eq!(
            app.read_with(vcx, |a, _| a.screen_name()),
            "done",
            "the done step stays ({screens:?})"
        );
    }
    let client = app
        .read_with(vcx, |a, cx| {
            a.shell().and_then(|s| s.read(cx).client().cloned())
        })
        .expect("the client the shell runs");
    let c = dilla_client::state::CommunityId(community);
    pump_until(vcx, "the invited server listed", |_| {
        client
            .state()
            .borrow()
            .communities
            .iter()
            .any(|k| k.id == c)
    });
    drop(client);
    drop(app);
}

/// An instance in front of `upstream` that wants the password before a first factor, as a later one will: it answers the
/// enrolment without a proof with 403 `E_STEP_UP` and hands everything else on.
fn wants_the_password(upstream: &str) -> String {
    use std::io::{Read as _, Write as _};
    use std::net::{Shutdown, TcpListener, TcpStream};
    fn copy(mut from: TcpStream, mut to: TcpStream) {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    }
    fn serve(mut asked: TcpStream, upstream: &str) -> Option<()> {
        let (mut got, mut buf) = (Vec::new(), [0; 4096]);
        let (head, start) = loop {
            let n = asked.read(&mut buf).ok().filter(|n| *n > 0)?;
            got.extend_from_slice(&buf[..n]);
            if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break (String::from_utf8_lossy(&got[..end]).into_owned(), end + 4);
            }
        };
        let header = |name: &str| {
            let mut lines = head.lines().skip(1).filter_map(|l| l.split_once(':'));
            lines.find_map(|(k, v)| k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned()))
        };
        let length: usize = header("content-length").map_or(0, |v| v.parse().unwrap());
        while got.len() < start + length {
            let n = asked.read(&mut buf).ok().filter(|n| *n > 0)?;
            got.extend_from_slice(&buf[..n]);
        }
        // `[null]`: no proof.
        if head.starts_with("POST /v1/auth/totp/enroll ") && got[start..] == [0x81, 0xf6] {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(3).text("E_STEP_UP").text("").null();
            let body = e.into_vec();
            let head = format!(
                "HTTP/1.1 403 Forbidden\r\ncontent-type: application/cbor\r\ncontent-length: {}\r\nconnection: \
                 close\r\n\r\n",
                body.len()
            );
            asked.write_all(head.as_bytes()).ok()?;
            return asked.write_all(&body).ok();
        }
        // One request for each connection, so that each is looked at; the gateway's socket stays as it is.
        if header("upgrade").is_none() {
            let line = got.windows(2).position(|w| w == b"\r\n")? + 2;
            got.splice(line..line, *b"connection: close\r\n");
        }
        let mut answers = TcpStream::connect(upstream).ok()?;
        answers.write_all(&got).ok()?;
        let (more, to) = (asked.try_clone().ok()?, answers.try_clone().ok()?);
        std::thread::spawn(move || copy(more, to));
        copy(answers, asked);
        Some(())
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let public = format!("http://{}", listener.local_addr().unwrap());
    let upstream = upstream
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    std::thread::spawn(move || {
        for asked in listener.incoming().flatten() {
            let upstream = upstream.clone();
            std::thread::spawn(move || serve(asked, &upstream));
        }
    });
    public
}

/// An account that owes its first factor, on an instance that wants the password for it (and takes the proof as the real
/// one does): a wrong password is said, the right one goes on to the app, and the factor is there. The instance of
/// today asks nobody ([`forced_setup_then_joins_invited_server`] goes from the choice to the app's key).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn an_owed_factor_takes_the_password_and_goes_on(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::signup::Signup;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("trust-owed", "127.0.0.1:0", None);
    let public = wants_the_password(&host.public);
    let root = scratch_dir("trust-owed-cleo");
    let cfg = dilla_client::instances::Instances::load(&root)
        .unwrap()
        .add(url::Url::parse(&public).unwrap())
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    rt.block_on(async {
        let mut signup = Signup::new(cfg, kc.clone()).unwrap();
        signup.begin().await.expect("keys");
        signup
            .submit(&host.invites[0], "cleo", Some(world::PASSWORD))
            .await
            .expect("the account");
    });
    let (app, vcx) = reopen(cx, &root, &kc);
    pump_until(vcx, "the forced screen", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "factor")
    });
    // The client's first states may draw the screen again.
    for _ in 0..40 {
        pump(vcx);
    }
    let setup = app
        .read_with(vcx, |a, cx| a.factor().map(|f| f.read(cx).setup()))
        .expect("the forced screen's set-up");
    setup.update_in(vcx, |s, window, cx| s.press_primary(window, cx));
    let step = |vcx: &mut gpui::VisualTestContext| setup.read_with(vcx, |s, _| s.step_name());
    pump_until(vcx, "the password's field", |vcx| step(vcx) == "Password");
    vcx.simulate_input("not the password");
    vcx.simulate_keystrokes("enter");
    let wrong = "That password did not work.";
    pump_until(vcx, "the wrong password said", |vcx| {
        setup.read_with(vcx, |s, _| s.password_problem() == Some(wrong))
    });
    // The instance takes one password a second.
    world::advance_clock(&host, 2);
    vcx.simulate_input(world::PASSWORD);
    vcx.simulate_keystrokes("enter");
    let mut secret = None;
    pump_until(vcx, "the app step's secret", |vcx| {
        secret = setup.read_with(vcx, |s, _| s.shown_secret());
        secret.is_some()
    });
    let code = world::totp_code(&secret.unwrap(), world::clock_now(&host) / 30);
    vcx.simulate_input(&code);
    pump_until(vcx, "the backup codes", |vcx| step(vcx) == "Codes");
    drop(app);
}

/// The sign-in's changes on a real instance: the Bot page's question and a changed password each take a code, typed into
/// the dialog. A wrong old password costs no second code; a proof that ran out is asked for again.
// The section's automation reads (`SignInSection::showing` and the password dialog's) exist with the `automation` feature.
#[cfg(feature = "automation")]
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_bot_page_asks_the_same_way(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::factors::StepUpToken;
    use dilla_client::signin::{Owed, SignIn};
    use dilla_desktop::screens::factor::settings::{Showing, SignInSection};
    use std::{cell::RefCell, rc::Rc};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("trust-ask", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let mut ada = rt.block_on(world::sign_up(&host, &invite, "ada", "Ada", "trust-ask"));
    world::community(&host, &ada, "Midgard Crew", &[]);
    world::clear_session(&ada);
    let client = Rc::new(rt.block_on(world::start(&ada)));
    rt.block_on(world::wait_for(&client, WAIT, "ada online", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
            && !s.channels.is_empty()
    }));
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let root = ada.cfg.data_dir.ancestors().nth(2).unwrap().to_path_buf();
    let mut launch = dilla_desktop::app::Launch::live(Some(root), ada.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(client.clone());
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    pump_until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.screen_name() == "shell")
    });
    let got = Rc::new(RefCell::new(None));
    let keep = got.clone();
    vcx.update(|window, cx| {
        let then = Box::new(move |token, _: &mut gpui::Window, _: &mut gpui::App| {
            *keep.borrow_mut() = Some(token);
        });
        dilla_desktop::screens::factor::ask_step_up(then, window, cx);
    });
    pump(vcx);
    assert!(vcx.debug_bounds("stepup-code").is_some(), "a code's field");
    vcx.simulate_input(&ada.next_code(&host));
    vcx.simulate_keystrokes("enter");
    pump_until(vcx, "the token", |_| got.borrow().is_some());
    let token = StepUpToken(got.borrow_mut().take().unwrap());
    let codes = rt
        .block_on(client.factors().regenerate_backup_codes(token))
        .expect("the token is good for a change");

    let server = url::Url::parse(&host.public).unwrap();
    let (section, vcx) = {
        let (client, server) = (client.clone(), server.clone());
        cx.add_window_view(move |window, cx| SignInSection::new(client, server, window, cx))
    };
    pump_until(vcx, "the section", |vcx| {
        vcx.debug_bounds("signin-password-action").is_some()
    });
    let password = vcx.debug_bounds("signin-password-action").unwrap();
    vcx.simulate_click(password.center(), gpui::Modifiers::none());
    let shows = |vcx: &mut gpui::VisualTestContext, password: bool| {
        section.read_with(vcx, |s, _| match s.showing() {
            Showing::Password => password,
            Showing::StepUp(_) => !password,
            _ => false,
        })
    };
    let confirm = |vcx: &mut gpui::VisualTestContext, code: &str| {
        pump_until(vcx, "Confirm it is you", |vcx| shows(vcx, false));
        vcx.simulate_input(code);
        vcx.simulate_keystrokes("enter");
        pump_until(vcx, "the password dialog", |vcx| shows(vcx, true));
    };
    let next = "a new password 1";
    let change = |vcx: &mut gpui::VisualTestContext, old: &str| {
        let fields = section.read_with(vcx, |s, _| s.password_fields());
        for (field, text) in fields.iter().zip([old, next, next]) {
            field.update_in(vcx, |f, window, cx| {
                f.set_value(text.to_owned(), window, cx);
                f.focus(window, cx);
            });
        }
        vcx.simulate_keystrokes("enter");
    };
    confirm(vcx, &codes.0[0]);
    // The proof runs out while the person types.
    world::advance_clock(&host, 3600);
    change(vcx, world::PASSWORD);
    confirm(vcx, &codes.0[1]);
    change(vcx, "not the password");
    let said = dilla_desktop::strings::t("settings.password.error.wrong");
    pump_until(vcx, "the wrong password said", |vcx| {
        section.read_with(vcx, |s, _| s.password_problem() == Some(said))
    });
    change(vcx, world::PASSWORD);
    pump_until(vcx, "the password changed", |vcx| {
        section.read_with(vcx, |s, _| s.showing() == Showing::Nothing)
    });
    let new = scratch_dir("trust-ask-new");
    let cfg = dilla_client::instances::Instances::load(&new)
        .unwrap()
        .add(server)
        .unwrap();
    let kc = std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new());
    let mut flow = SignIn::new(cfg, kc).unwrap();
    assert_eq!(rt.block_on(flow.login("ada", next)).unwrap(), Owed::Code);
    drop(app);
}
