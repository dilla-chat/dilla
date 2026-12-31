//! Task 28: the pre-account screens against the web client's references, and the routing between them. A `signed_out`
//! fixture is a device with no account: its reference, a stored shot, was taken in a fresh browser that had not signed in and was
//! driven through the steps against the parity world's dillad; the app draws the same route with no client (`fixture::screen_of`),
//! starting where the instance's answers left the web (`fixture::pre_account`). The `create/*` fixtures are a viewer in
//! no server, signed in: the shell's empty view and its two dialogs.

#![cfg(feature = "automation")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use dilla_desktop::fixture::pre_account::PreAccount;
use dilla_desktop::fixture::{Fixture, FixtureScreen};
use dilla_parity::Driver;

const WAIT: Duration = Duration::from_secs(30);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

fn parity(name: &str) {
    if let Err(e) = dilla_parity::screen::assert_screen(&fixture(name)) {
        panic!("{name}: {e}");
    }
}

/// Each pre-account fixture names the screen it starts on; `/` signed in is the shell's home.
#[test]
fn the_pre_account_fixtures_start_where_the_web_is() {
    for (name, start) in [
        ("sign-in/welcome", PreAccount::SignUp),
        ("sign-in/form", PreAccount::SignIn),
        ("sign-in/factor", PreAccount::SignInFactor),
        ("sign-in/error", PreAccount::SignInError),
        ("onboarding/identity", PreAccount::SignUpIdentity),
        ("onboarding/keys", PreAccount::SignUpKeys),
        ("onboarding/done", PreAccount::SignUpDone),
        ("onboarding/restoring", PreAccount::SignUpRestoring),
    ] {
        let f = Fixture::load(&fixture(name), None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.screen, FixtureScreen::Welcome(start), "{name}");
        assert!(f.state.communities.is_empty(), "{name}: no account");
    }
    for name in ["create/empty", "create/server", "create/join"] {
        let f = Fixture::load(&fixture(name), None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.screen, FixtureScreen::Home, "{name}");
        assert!(
            f.state.communities.is_empty(),
            "{name}: the viewer is in no server"
        );
    }
}

/// Onboarding.tsx / SignIn.tsx routing: `/welcome` on a device with no account is the sign-up's first step ("Join with an
/// invite"), not the sign-in; "Already have an account? Sign in" leads to the sign-in, and its "Create an account
/// instead" back to step 1.
#[test]
#[ignore = "launches the automation build (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn welcome_is_the_sign_up_and_its_link_leads_to_the_sign_in_and_back() {
    let mut app = Driver::launch_fixture(&fixture("sign-in/welcome"), None, &[]);
    app.wait_for("onboarding-invite", WAIT);
    assert!(
        app.element("onboarding-next").is_some(),
        "step 1's Continue"
    );
    assert!(
        app.element("signin-username").is_none(),
        "not the sign-in form"
    );
    app.click("onboarding-signin");
    app.wait_for("signin-username", WAIT);
    assert!(
        app.element("onboarding-invite").is_none(),
        "the sign-up has gone"
    );
    app.click("signin-create");
    app.wait_for("onboarding-invite", WAIT);
    assert!(app.element("signin-username").is_none());
}

/// The probes of the pre-account screens: the sign-in's fields, its factor step and its refusal, each sign-up step.
#[test]
#[ignore = "launches the automation build (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_pre_account_screens_answer_their_probes() {
    let expect = |name: &str, present: &[&str], absent: &[&str]| {
        let mut app = Driver::launch_fixture(&fixture(name), None, &[]);
        app.wait_for(present[0], WAIT);
        for id in present {
            assert!(app.element(id).is_some(), "{name}: {id}");
        }
        for id in absent {
            assert!(app.element(id).is_none(), "{name}: no {id}");
        }
    };
    expect(
        "sign-in/form",
        &[
            "signin-username",
            "signin-password",
            "signin-continue",
            "signin-create",
        ],
        &["signin-server", "signin-password-error", "auth-banner"],
    );
    expect(
        "sign-in/factor",
        &[
            "signin-code",
            "signin-verify",
            "signin-use-backup",
            "signin-back",
        ],
        &["signin-username"],
    );
    expect(
        "sign-in/error",
        &[
            "signin-password-error",
            "signin-username",
            "signin-continue",
        ],
        &["signin-code"],
    );
    expect(
        "onboarding/identity",
        &[
            "onboarding-username",
            "onboarding-password",
            "onboarding-back",
        ],
        &["onboarding-invite", "onboarding-username-error"],
    );
    expect(
        "onboarding/keys",
        &[
            "onboarding-key",
            "onboarding-ack",
            "onboarding-save",
            "onboarding-next",
        ],
        &["onboarding-username"],
    );
    expect(
        "onboarding/done",
        &[
            "onboarding-open",
            "onboarding-codes-show",
            "onboarding-codes-ack",
        ],
        &["onboarding-codes"],
    );
    expect(
        "create/empty",
        &["create-empty", "create-empty-start", "create-empty-join"],
        &["create-dialog"],
    );
}

/// Step 1 refuses an empty invite under its field (`onboarding-invite-error`) and stays.
#[test]
#[ignore = "launches the automation build (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn an_empty_invite_is_refused_under_its_field() {
    let mut app = Driver::launch_fixture(&fixture("sign-in/welcome"), None, &[]);
    app.wait_for("onboarding-invite", WAIT);
    assert!(app.element("onboarding-invite-error").is_none());
    app.click("onboarding-next");
    app.wait_for("onboarding-invite-error", WAIT);
    assert!(app.element("onboarding-username").is_none(), "still step 1");
}

/// The card's heading sits where the web puts it: the web's `h1.d-onboarding-frame__title` on the sign-in form (viewport
/// 1280x800, in the stored shot of the form fixture) has its box at y 268.38 CSS px (the card's top at 202.38, its
/// 28px padding and 1px edge, the 15px step row, its 2px margin and the card's 20px gap), 30px tall. The app snaps a box to
/// a whole logical px, half up, as Chromium paints it, so the card's quarter-pixel top (202.375) puts the heading on 268.
#[test]
#[ignore = "launches the automation build (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn sign_in_card_heading_top() {
    let mut app = Driver::launch_fixture(&fixture("sign-in/form"), None, &[]);
    app.wait_for("sign-in-title", WAIT);
    let title = app.element("sign-in-title").expect("the heading");
    assert!(
        (title.y - 268.38).abs() < 0.5,
        "the heading's top is {}, the web's is 268.38 (painted at 268)",
        title.y
    );
    assert!(
        (title.height - 30.0).abs() < 0.01,
        "the heading is {}px tall",
        title.height
    );
}

#[test]
fn parity_sign_in_welcome() {
    parity("sign-in/welcome");
}

#[test]
fn parity_sign_in_form() {
    parity("sign-in/form");
}

#[test]
fn parity_sign_in_factor() {
    parity("sign-in/factor");
}

#[test]
fn parity_sign_in_error() {
    parity("sign-in/error");
}

#[test]
fn parity_onboarding_identity() {
    parity("onboarding/identity");
}

/// The recovery-key step of a new account. A GPUI reference since desktop polish 1 (Jonas 2026-11-29): its
/// acknowledgement check box is drawn from the design tokens, not as the web's native box.
#[test]
fn parity_onboarding_keys() {
    dilla_parity::screen::assert_native_screen(
        &fixture("onboarding/keys"),
        "onboarding-keys",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("onboarding/keys differs from its golden shot: {e}"));
}

#[test]
fn parity_onboarding_done() {
    parity("onboarding/done");
}

/// The done step with a history restore at 3 of 10 chunks: a GPUI reference (the web never restored), beside Open dilla.
#[test]
fn parity_onboarding_restoring() {
    dilla_parity::screen::assert_native_screen(
        &fixture("onboarding/restoring"),
        "onboarding-restoring",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("onboarding/restoring differs from its golden shot: {e}"));
}

#[test]
fn parity_create_empty() {
    parity("create/empty");
}

#[test]
fn parity_create_server() {
    parity("create/server");
}

#[test]
fn parity_create_join() {
    parity("create/join");
}

/// Package 10b: the create-channel dialog of an owner, private, one role added. A GPUI reference since desktop polish 1
/// (Jonas 2026-11-29); since Task 8 the access picker's chips replace the switch and the role check boxes.
#[test]
fn parity_create_channel_private() {
    dilla_parity::screen::assert_native_screen(
        &fixture("create/channel-private"),
        "create-channel-private",
        |app| {
            // The fixture's steps are not replayed: open the dialog, make it private (the Everyone chip removed) and add
            // Add's first option, crew.
            make_private_and_open_add(app);
            app.press("enter");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("create/channel-private differs from its golden shot: {e}"));
}

/// The dialog's steps to a private channel for one person (Task 8): open it, remove the Everyone chip (Delete on the
/// focused chip), then Add's search for "bj" and Enter.
fn make_private_for_bjorn(app: &mut dilla_parity::Driver) {
    make_private_and_open_add(app);
    app.press("b");
    app.press("j");
    app.press("enter");
    app.wait_idle();
}

/// The keyboard's way to the create dialog's Add with the channel made private: from the name field, Tab past the fixed
/// chip to Everyone's, Delete; back in the name field, Tab past the fixed chip to Add, and Enter opens its search.
fn make_private_and_open_add(app: &mut dilla_parity::Driver) {
    app.click("channel-list-add-button");
    app.wait_idle();
    app.press("tab");
    app.press("tab");
    app.press("delete");
    app.wait_idle();
    app.click("create-channel-name");
    app.press("tab");
    app.press("tab");
    app.press("enter");
    app.wait_idle();
}

/// The access picker in the create-channel dialog (Task 8): Everyone removed and one person added, the chips the one create
/// request would carry.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_create_channel_access() {
    dilla_parity::screen::assert_native_screen(
        &fixture("create/channel-access"),
        "create-channel-access",
        make_private_for_bjorn,
    )
    .unwrap_or_else(|e| panic!("create/channel-access differs from its golden shot: {e}"));
}

/// Task 8: the create dialog's picker makes a private channel with a person: Everyone's chip goes, Björn's comes, and the
/// draft is a private create naming him (the live create is `server_settings`' `create_private_channel_with_roles`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn the_create_dialog_makes_a_private_channel_with_a_person() {
    use dilla_client::features::channel_access::ChipTarget;
    use dilla_client::state::UserId;
    use dilla_desktop::screens::create::flows::private_access;
    use dilla_desktop::strings::t;
    let mut app =
        dilla_parity::Driver::launch_fixture(&fixture("create/channel-access"), None, &[]);
    app.wait_idle();
    make_private_for_bjorn(&mut app);
    let tree = app.a11y_tree();
    assert!(
        tree.find("Switch", t("chperm.create.private")).is_none(),
        "no private switch"
    );
    assert!(tree.find("Button", t("chperm.access.fixedChip")).is_some());
    assert!(
        !tree
            .by_role("Button")
            .any(|n| n.name().is_some_and(|n| n.starts_with("Everyone,"))),
        "Everyone's chip is gone"
    );
    assert!(
        tree.find("Button", "Björn, remove").is_some(),
        "Björn's chip, removable"
    );
    let bjorn = UserId([9; 16]);
    let access = private_access(true, &[ChipTarget::Member(bjorn)]).expect("private");
    assert_eq!((access.roles.len(), access.members), (0, vec![bjorn]));
    assert!(private_access(false, &[ChipTarget::Member(bjorn)]).is_none());
}

/// The sign-in's recovery-key step on a new device, "Step 3 of 4" (a GPUI-only reference, plan "Desktop docs
/// screenshots" Task 2: no web frame of it). The automation build has no network, so the fixture starts on the factor
/// step and the test takes the one way on that needs none: a backup code (fictional) is given, which the screen holds
/// until the key goes with it (R6), and the key step opens; the fixtures' fictional recovery key is typed into it.
#[test]
fn native_sign_in_key() {
    let report =
        dilla_parity::screen::assert_native_screen(&fixture("sign-in/key"), "sign-in-key", |app| {
            app.wait_for("signin-use-backup", WAIT);
            app.click("signin-use-backup");
            app.wait_for("signin-backup", WAIT);
            app.type_text("signin-backup", "FIXTUREBACKUPCODEABCDEFGHJ");
            app.click("signin-backup-submit");
            app.wait_for("signin-key", WAIT);
            app.type_text(
                "signin-key",
                &"0123456789ABCDEFGHJKMNPQRSTVWXYZ".repeat(2)[..52],
            );
        })
        .unwrap_or_else(|e| {
            panic!("sign-in/key differs from its golden shot native/sign-in-key: {e}")
        });
    assert!(report.text_lines > 0);
}

/// A GPUI-only reference of a pre-account screen that only a live instance reaches (plan "Desktop docs screenshots"
/// Task 2d): the fixture starts there (`fixture::pre_account`, `fixture::factors`), and `probe` must be on it.
fn native_pre_account(name: &str, golden: &str, probe: &'static str) {
    let report = dilla_parity::screen::assert_native_screen(&fixture(name), golden, |app| {
        app.wait_for(probe, WAIT);
    })
    .unwrap_or_else(|e| panic!("{name} differs from its golden shot native/{golden}: {e}"));
    assert!(report.text_lines > 0);
}

/// The sign-in's last step, "Step 4 of 4": the recovery key added this device (`sign-in/done`).
#[test]
fn native_sign_in_done() {
    native_pre_account("sign-in/done", "sign-in-done", "signin-open");
}

/// The sign-in with a password that the host made: a new one is chosen before the device is added
/// (`sign-in/new-password`).
#[test]
fn native_sign_in_new_password() {
    native_pre_account("sign-in/new-password", "sign-in-new-password", "signin-new");
}

/// The sign-up's step 4, the second-factor choice of a new account (`onboarding/factor-choose`): the authenticator app
/// or a passkey, no skip, and Forget this device under it.
#[test]
fn native_factor_choose() {
    native_pre_account("onboarding/factor-choose", "factor-choose", "factor-kind");
}

/// The same step on the authenticator app: the QR code and the fixture's fictional setup key, and the six code boxes
/// (`onboarding/factor-app`).
#[test]
fn native_factor_app() {
    native_pre_account("onboarding/factor-app", "factor-app", "factor-totp-code");
}

/// An instance that wants the password before a new account's first factor (`onboarding/factor-password`): why, the
/// field, and Back beside Forget this device.
#[test]
fn native_factor_password() {
    native_pre_account(
        "onboarding/factor-password",
        "factor-password",
        "factor-password",
    );
}

/// Desktop polish 1, Task 7: "Forget this device" sits 24px under the card's edge, not at the window's bottom.
#[test]
fn forget_this_device_follows_the_card() {
    let mut app = Driver::launch_fixture(&fixture("onboarding/factor-choose"), None, &[]);
    app.wait_for("factor-forget", WAIT);
    let card = app.element("auth-card").expect("the card");
    let forget = app.element("factor-forget").expect("the link");
    // The card's probe lies inside its 1px edge (the fixture draws the web's bordered card): 24px from the edge is 25
    // from the probe.
    assert_eq!(
        (forget.y - (card.y + card.height)).round(),
        25.0,
        "{card:?} {forget:?}"
    );
}

/// Desktop polish 1, Task 7: the recovery key typed on the sign-in's key step is read back under its field, and only
/// once something is typed.
#[test]
fn the_typed_recovery_key_is_read_back_in_groups() {
    let mut app = Driver::launch_fixture(&fixture("sign-in/key"), None, &[]);
    app.wait_for("signin-use-backup", WAIT);
    app.click("signin-use-backup");
    app.wait_for("signin-backup", WAIT);
    app.type_text("signin-backup", "FIXTUREBACKUPCODEABCDEFGHJ");
    app.click("signin-backup-submit");
    app.wait_for("signin-key", WAIT);
    assert!(
        app.element("signin-key-readback").is_none(),
        "nothing typed"
    );
    app.type_text("signin-key", "0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789AB");
    let field = app.wait_for("signin-key-readback", WAIT);
    let input = app.element("signin-key").expect("the field");
    assert!(
        field.y >= input.y + input.height,
        "{field:?} under {input:?}"
    );
    // 44 characters in groups of four, 13 groups wrapping: more than one line of 13px text.
    assert!(field.height > 20.0, "{field:?}");
}

/// The three fixtures start where their screens are: the sign-in's done step, the sign-up's factor step (the choice and
/// the app), each with no account.
#[test]
fn the_client_only_fixtures_start_on_their_screens() {
    for (name, start) in [
        ("sign-in/done", PreAccount::SignInDone),
        ("sign-in/new-password", PreAccount::SignInNewPassword),
        (
            "onboarding/factor-choose",
            PreAccount::SignUpFactor { app: false },
        ),
        (
            "onboarding/factor-app",
            PreAccount::SignUpFactor { app: true },
        ),
    ] {
        let f = Fixture::load(&fixture(name), None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.screen, FixtureScreen::Welcome(start), "{name}");
        assert!(f.state.communities.is_empty(), "{name}: no account");
    }
}
