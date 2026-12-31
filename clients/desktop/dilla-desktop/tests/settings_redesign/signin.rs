//! Task 9: Sign-in on the redesign's rows (README §5, §6, §7). Two groups, Password and Second factors with its note; a
//! passkey is an ordinary row; an instance that does not allow passkeys says so in `--warn` where the hint was and keeps
//! Add passkey, off; every factor change asks "Confirm it is you" first and only then shows its own dialog; New codes
//! confirms in `danger` with the count, focus on Cancel; Enter submits the password dialog. Nothing typed into a secret
//! field is ever in the accessibility tree.

use dilla_client::features::factors::{InstanceDoc, StepUpToken};
use dilla_client::state::factors::{Answers, Factors, PasskeyRow, SignInChange, SignInChangeKind};
use dilla_client::state::{AppState, DeviceId};
use dilla_desktop::screens::dms::{Nav, navigate};
use dilla_desktop::screens::factor::changes::Unsent;
use dilla_desktop::screens::factor::fixture_section_of;
use dilla_desktop::screens::factor::settings::{Asked, Showing, SignInSection};
use dilla_desktop::screens::factor::step_up::{Proof, StepUpDialog};
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::confirm_dialog::Tone;
use gpui::{Entity, TestAppContext, VisualTestContext};
use zeroize::Zeroizing;

use crate::frame_app::{focused, press, shell_app_with};
use crate::support::{click_node, tree_now};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

/// A password, the authenticator app, one passkey ("Work laptop") and eight backup codes left.
fn full() -> Factors {
    Factors {
        owed: false,
        totp: Some(NOW - 30 * DAY),
        passkeys: vec![PasskeyRow {
            id: "a1".repeat(16),
            name: "Work laptop".into(),
            created: NOW - 12 * DAY,
            last_used: Some(NOW - 2 * DAY),
        }],
        backup_codes_left: 8,
        has_password: true,
        password_changed: Some(NOW - 45 * DAY),
        changes: Vec::new(),
    }
}

fn state_with(factors: Factors) -> AppState {
    let mut state = AppState::default();
    state.factors.factors = Some(factors);
    state
}

fn doc(passkeys: bool) -> InstanceDoc {
    InstanceDoc {
        name: "dilla.test".to_owned(),
        passkeys,
        oidc: false,
    }
}

/// The section on its own in a test window, over `factors`, on an instance that does (or does not) allow passkeys.
fn section(
    cx: &mut TestAppContext,
    factors: Factors,
    passkeys: bool,
) -> (Entity<SignInSection>, &mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let state = state_with(factors);
    let (view, vcx) = cx.add_window_view(move |window, cx| {
        SignInSection::fixture(
            &state,
            doc(passkeys),
            url::Url::parse("https://dilla.test").unwrap(),
            window,
            cx,
        )
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    vcx.run_until_parked();
    (view, vcx)
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let b = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn showing(view: &Entity<SignInSection>, vcx: &mut VisualTestContext) -> Showing {
    view.read_with(vcx, |s, _| s.showing())
}

fn token() -> StepUpToken {
    StepUpToken(Zeroizing::new("fixture-step-up-token".to_owned()))
}

/// The step-up answered: the section goes on to the change's own dialog.
fn step_up_answers(view: &Entity<SignInSection>, vcx: &mut VisualTestContext) {
    view.update_in(vcx, |s, window, cx| s.stepped_up(token(), window, cx));
    vcx.run_until_parked();
}

/// Every name, value and description the window's accessibility tree holds (`support::tree_now` leaves descriptions
/// out; a row's hint and a confirm's body are said as descriptions). A helper of this module only.
fn spoken(vcx: &mut VisualTestContext) -> Vec<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        update
            .nodes
            .iter()
            .flat_map(|(_, n)| {
                [n.label(), n.value(), n.description()]
                    .into_iter()
                    .flatten()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// Whether anything in the tree says `text`.
fn mentions(vcx: &mut VisualTestContext, text: &str) -> bool {
    spoken(vcx).iter().any(|s| s.contains(text))
}

/// Tab, as the window's focus order moves it; the focused control's name after.
fn tab(vcx: &mut VisualTestContext) -> String {
    vcx.update(|window, cx| window.focus_next(cx));
    vcx.run_until_parked();
    focused(vcx).map(|(_, name)| name).unwrap_or_default()
}

/// The node `label`'s top edge.
fn top_of(tree: &dilla_parity::a11y::Tree, label: &str) -> f64 {
    tree.nodes
        .iter()
        .filter(|n| n.name() == Some(label))
        .find_map(|n| n.bounds.map(|b| b[1]))
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
}

/// Design §5/§6: the loose intro line is the header's intro; Password is its own group; the factors are one group under
/// "Second factors" with its note; the passkey is a row of that group, between Passkeys and Backup codes.
#[gpui::test]
fn signin_groups_and_intro(cx: &mut TestAppContext) {
    // The section draws its own head (the You host's view draws only its own sections; the slot draws this one).
    let (_view, vcx) = section(cx, full(), false);
    let tree = tree_now(vcx);
    assert!(
        mentions(vcx, t("settingsRedesign.signin.intro")),
        "the intro"
    );
    assert!(
        mentions(vcx, t("settingsRedesign.signin.factors.note")),
        "the Second factors note"
    );
    let headings: Vec<&str> = tree.by_role("Heading").filter_map(|n| n.name()).collect();
    let password = t("settingsRedesign.signin.group.password");
    let factors = t("settingsRedesign.signin.group.factors");
    assert!(
        headings.contains(&password) && headings.contains(&factors),
        "{headings:?}"
    );
    // Visual order: the Password group, then Second factors, its rows in the prototype's order.
    let order = [
        top_of(&tree, t("settingsRedesign.signin.intro")),
        top_of(&tree, password) - 0.5,
        top_of(&tree, factors),
        top_of(&tree, t("settingsRedesign.signin.factors.note")),
        top_of(&tree, t("factorSettings.totp")),
        top_of(&tree, t("factorSettings.passkeys")),
        top_of(&tree, "Work laptop"),
        top_of(&tree, t("factorSettings.codes")),
    ];
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "groups and rows in order: {order:?}"
    );
    // The redesign's groups: a heading line each (the old section drew one bordered run of rows).
    assert!(
        vcx.debug_bounds("settings-heading-signin-group-password")
            .is_some(),
        "the Password group"
    );
    assert!(
        vcx.debug_bounds("settings-heading-signin-group-factors")
            .is_some(),
        "the Second factors group"
    );
}

/// Design §5 "the control stays, off": an instance without passkeys says why in `--warn` where the hint was, and Add
/// passkey is still there, disabled. One that allows them shows no reason.
#[gpui::test]
fn passkey_reason_when_disallowed(cx: &mut TestAppContext) {
    let reason = t("settingsRedesign.signin.passkeyOff");
    let (view, vcx) = section(cx, full(), false);
    let tree = tree_now(vcx);
    assert!(mentions(vcx, reason), "the reason is said");
    let add = tree
        .find("Button", t("factorSettings.passkeys.add"))
        .expect("Add passkey stays");
    assert!(add.disabled, "Add passkey is off");
    // Pressing it asks nothing.
    let b = vcx.debug_bounds("signin-passkey-add").expect("drawn");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(showing(&view, vcx), Showing::Nothing);
}

/// An instance that allows passkeys: no reason, Add passkey on.
#[gpui::test]
fn passkey_no_reason_when_allowed(cx: &mut TestAppContext) {
    let reason = t("settingsRedesign.signin.passkeyOff");
    let (_view, vcx) = section(cx, full(), true);
    let tree = tree_now(vcx);
    assert!(
        !mentions(vcx, reason),
        "no reason where passkeys are allowed"
    );
    let add = tree
        .find("Button", t("factorSettings.passkeys.add"))
        .expect("Add passkey");
    assert!(!add.disabled);
}

/// README §9 "Off with a reason": the only second factor cannot be removed. Its row's hint (the date it was added) is
/// replaced by the reason, said once (no "date · reason" line), and Remove stays, off; pressing it asks nothing.
#[gpui::test]
fn only_factor_row_is_off_with_its_reason(cx: &mut TestAppContext) {
    let factors = Factors {
        passkeys: Vec::new(),
        ..full()
    };
    let (view, vcx) = section(cx, factors, true);
    let reason = t("factorSettings.only");
    let said = spoken(vcx);
    assert!(
        said.iter().any(|s| s.contains(reason)),
        "the reason: {said:?}"
    );
    let added = t("factorSettings.totp.on")
        .split("{date}")
        .next()
        .unwrap()
        .to_owned();
    assert!(
        !said.iter().any(|s| s.contains(&added) || s.contains(" · ")),
        "the reason replaces the hint, not appended to it: {said:?}"
    );
    let tree = tree_now(vcx);
    let remove = tree
        .find("Button", t("factorSettings.totp.remove"))
        .expect("Remove stays");
    assert!(remove.disabled, "Remove is off");
    click(vcx, "signin-totp-remove");
    assert_eq!(showing(&view, vcx), Showing::Nothing, "it asks nothing");
    assert_eq!(view.read_with(vcx, |s, _| s.holds()), (false, false, 0));
}

/// Cancel, in the step-up or in the change's confirm, lets go of everything: no token, no waiting change, no codes.
#[gpui::test]
fn cancel_lets_go_of_the_token_the_change_and_the_codes(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    // Cancel in the step-up.
    click(vcx, "signin-codes-make");
    assert_eq!(view.read_with(vcx, |s, _| s.holds()), (false, true, 0));
    view.update_in(vcx, |s, window, cx| s.close(window, cx));
    vcx.run_until_parked();
    assert_eq!(showing(&view, vcx), Showing::Nothing);
    assert_eq!(view.read_with(vcx, |s, _| s.holds()), (false, false, 0));
    // Cancel in the confirm, after the step-up: the token held for it goes too.
    for button in [
        "signin-codes-make",
        "signin-totp-remove",
        "signin-passkey-remove-0",
    ] {
        click(vcx, button);
        step_up_answers(&view, vcx);
        assert!(
            matches!(showing(&view, vcx), Showing::Confirm { .. }),
            "{button}"
        );
        assert_eq!(
            view.read_with(vcx, |s, _| s.holds()),
            (true, true, 0),
            "{button}: the token waits for the confirm"
        );
        let tree = tree_now(vcx);
        let cancel = tree
            .find("Button", t("factorSettings.cancel"))
            .expect("Cancel");
        let (x, y) = crate::support::centre_of(cancel);
        vcx.simulate_click(
            gpui::point(gpui::px(x), gpui::px(y)),
            gpui::Modifiers::none(),
        );
        vcx.run_until_parked();
        assert_eq!(showing(&view, vcx), Showing::Nothing, "{button}");
        assert_eq!(
            view.read_with(vcx, |s, _| s.holds()),
            (false, false, 0),
            "{button}: Cancel let go of the token and the change"
        );
    }
}

/// No confirm ever appears without its step-up: each change's button opens the step-up, never its confirm, and a token
/// that arrives with no change waiting (a late or stray answer) opens nothing and is not kept.
#[gpui::test]
fn no_confirm_without_a_step_up(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    for button in [
        "signin-codes-make",
        "signin-totp-remove",
        "signin-passkey-remove-0",
    ] {
        click(vcx, button);
        assert!(
            matches!(showing(&view, vcx), Showing::StepUp(_)),
            "{button}: the step-up, not the confirm"
        );
        assert!(
            !view.read_with(vcx, |s, _| s.holds().0),
            "{button}: no token before the step-up answers"
        );
        view.update_in(vcx, |s, window, cx| s.close(window, cx));
        vcx.run_until_parked();
    }
    step_up_answers(&view, vcx);
    assert_eq!(
        showing(&view, vcx),
        Showing::Nothing,
        "a stray token opens nothing"
    );
    assert_eq!(view.read_with(vcx, |s, _| s.holds()), (false, false, 0));
}

/// README §7: "New codes" is destructive (the old codes stop working): it asks to confirm it is you, then confirms in
/// `danger` with the codes left, the title unchanged, Cancel focused.
#[gpui::test]
fn new_codes_confirm_is_danger_with_count_and_focus_on_cancel(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-codes-make");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::NewCodes));
    step_up_answers(&view, vcx);
    assert_eq!(
        showing(&view, vcx),
        Showing::Confirm {
            asked: Asked::NewCodes,
            tone: Tone::Danger
        }
    );
    let tree = tree_now(vcx);
    let title = t("factorSettings.codes.makeTitle");
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.modal && n.name() == Some(title)),
        "the title names the dialog"
    );
    let body = tf("settingsRedesign.signin.newCodes.body", &[("count", "8")]);
    assert!(mentions(vcx, &body), "the body with the count: {body}");
    assert!(
        tree.find("Button", t("factorSettings.codes.makeConfirm"))
            .is_some(),
        "the confirm"
    );
    assert_eq!(
        focused(vcx),
        Some(("Button".to_owned(), t("factorSettings.cancel").to_owned())),
        "Cancel has the focus, never the destructive button"
    );
}

/// README §7 rule 6: every change to a factor asks "Confirm it is you" first; its own dialog comes only after, a changed
/// password's too, which also asks for the old one.
#[gpui::test]
fn every_factor_change_asks_step_up_first(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    let cases: [(&'static str, Asked, Showing); 3] = [
        (
            "signin-totp-remove",
            Asked::RemoveApp,
            Showing::Confirm {
                asked: Asked::RemoveApp,
                tone: Tone::Danger,
            },
        ),
        (
            "signin-passkey-remove-0",
            Asked::RemovePasskey,
            Showing::Confirm {
                asked: Asked::RemovePasskey,
                tone: Tone::Danger,
            },
        ),
        (
            "signin-codes-make",
            Asked::NewCodes,
            Showing::Confirm {
                asked: Asked::NewCodes,
                tone: Tone::Danger,
            },
        ),
    ];
    for (button, asked, then) in cases {
        click(vcx, button);
        assert_eq!(showing(&view, vcx), Showing::StepUp(asked), "{button}");
        step_up_answers(&view, vcx);
        assert_eq!(showing(&view, vcx), then, "{button} after the step-up");
        view.update_in(vcx, |s, window, cx| s.close(window, cx));
        vcx.run_until_parked();
    }
    // Adding a passkey: the step-up first (the add dialog needs a live client, so the fixture stops there).
    click(vcx, "signin-passkey-add");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::AddPasskey));
    view.update_in(vcx, |s, window, cx| s.close(window, cx));
    vcx.run_until_parked();
    // Changing the password.
    click(vcx, "signin-password-action");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::Password));
    step_up_answers(&view, vcx);
    assert_eq!(showing(&view, vcx), Showing::Password);
}

/// No app yet, no password: adding the app and setting a first password both ask first.
#[gpui::test]
fn adding_the_app_and_a_first_password_ask_step_up_first(cx: &mut TestAppContext) {
    let factors = Factors {
        totp: None,
        has_password: false,
        password_changed: None,
        ..full()
    };
    let (view, vcx) = section(cx, factors, true);
    click(vcx, "signin-totp-add");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::AddApp));
    view.update_in(vcx, |s, window, cx| s.close(window, cx));
    vcx.run_until_parked();
    click(vcx, "signin-password-action");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::Password));
    step_up_answers(&view, vcx);
    assert_eq!(showing(&view, vcx), Showing::Password);
}

/// README §7 rule 3 and 6: the password dialog opens with the keyboard in its first field, and Enter there submits it
/// (here the check says the new password is too short). What was typed is never in the tree.
#[gpui::test]
fn enter_submits_password_dialog(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-password-action");
    step_up_answers(&view, vcx);
    assert_eq!(showing(&view, vcx), Showing::Password);
    let secret = "not-a-real-password-Zq7";
    vcx.simulate_input(secret);
    vcx.run_until_parked();
    let [old, _, _] = view.read_with(vcx, |s, _| s.password_fields());
    assert_eq!(
        old.read_with(vcx, |s, _| s.value().to_string()),
        secret,
        "the old password field had the keyboard first"
    );
    press(vcx, "enter");
    assert_eq!(
        showing(&view, vcx),
        Showing::Password,
        "the dialog stays with its refusal"
    );
    let tree = tree_now(vcx);
    assert!(
        mentions(vcx, t("settings.password.error.short")),
        "Enter submitted: the check answered"
    );
    assert!(
        !tree.nodes.iter().any(|n| {
            n.label.as_deref().is_some_and(|l| l.contains(secret))
                || n.value.as_deref().is_some_and(|v| v.contains(secret))
        }),
        "the typed password is never in the tree"
    );
}

/// Every new row and dialog keeps `Tree::lint` clean, and Tab walks the section's controls in visual order.
#[gpui::test]
fn signin_a11y_lint_clean(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), false);
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "the section");
    let mut walk = Vec::new();
    for _ in 0..5 {
        walk.push(tab(vcx));
    }
    assert_eq!(
        walk,
        [
            t("settings.password.change"),
            t("factorSettings.totp.remove"),
            "Remove “Work laptop”",
            t("factorSettings.codes.make"),
            t("settings.password.change"),
        ],
        "Add passkey is off, so not a stop; the walk wraps"
    );
    // The dialogs: the New codes confirm and the password dialog.
    click(vcx, "signin-codes-make");
    step_up_answers(&view, vcx);
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "the New codes confirm");
    view.update_in(vcx, |s, window, cx| s.close(window, cx));
    vcx.run_until_parked();
    click(vcx, "signin-password-action");
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "Confirm it is you, on a passkey");
    click(vcx, "stepup-other-way");
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "Confirm it is you, on a code");
    step_up_answers(&view, vcx);
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "the password dialog");
}

/// The "Confirm it is you" on show.
fn dialog(view: &Entity<SignInSection>, vcx: &mut VisualTestContext) -> Entity<StepUpDialog> {
    view.read_with(vcx, |s, _| s.step_up())
        .expect("the step-up dialog")
}

/// An account with a password and an app, a passkey, or both, for every change: a passkey if there is one, else a code.
/// Whoever knows only the password finds no field for it.
#[gpui::test]
fn the_dialog_never_asks_for_the_password(cx: &mut TestAppContext) {
    let app = Factors {
        passkeys: Vec::new(),
        ..full()
    };
    let passkey = Factors {
        totp: None,
        ..full()
    };
    for (factors, opens, ways) in [
        (app, Proof::Code, false),
        (passkey, Proof::Passkey, true),
        (full(), Proof::Passkey, true),
    ] {
        let (view, vcx) = section(cx, factors, true);
        for button in [
            "signin-password-action",
            "signin-passkey-add",
            "signin-codes-make",
        ] {
            click(vcx, button);
            let shown = dialog(&view, vcx);
            assert_eq!(shown.read_with(vcx, |d, _| d.proof()), opens, "{button}");
            assert_eq!(vcx.debug_bounds("stepup-other-way").is_some(), ways);
            for _ in 0..2 {
                let tree = tree_now(vcx);
                let password = t("factorSettings.stepUp.password");
                assert!(
                    tree.by_role("TextInput")
                        .all(|n| n.name() != Some(password))
                );
                assert!(tree.by_role("PasswordInput").next().is_none(), "{button}");
                if ways {
                    click(vcx, "stepup-other-way");
                }
            }
            view.update_in(vcx, |s, window, cx| s.close(window, cx));
            vcx.run_until_parked();
        }
    }
}

/// The passkey is on a lost phone, and the browser waits for it: the person goes over to a code, and may go back.
#[gpui::test]
fn a_lost_passkey_can_be_replaced_with_a_code(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-passkey-remove-0");
    let shown = dialog(&view, vcx);
    assert!(vcx.debug_bounds("stepup-code").is_none());
    assert!(mentions(vcx, t("factorSettings.stepUp.useCode")));
    let ceremony = shown.update(vcx, |d, cx| d.waits_for_the_browser(cx));
    vcx.run_until_parked();
    click(vcx, "stepup-other-way");
    assert!(ceremony.is_cancelled(), "the browser is let go");
    let (proof, busy) = shown.read_with(vcx, |d, _| (d.proof(), d.is_busy()));
    assert_eq!((proof, busy), (Proof::Code, false));
    assert!(vcx.debug_bounds("stepup-code").is_some());
    vcx.simulate_input("123456");
    let typed = shown.read_with(vcx, |d, cx| d.field().read(cx).value().to_string());
    assert_eq!(typed, "123456", "the field has the keyboard");
    click(vcx, "stepup-other-way");
    assert_eq!(shown.read_with(vcx, |d, _| d.proof()), Proof::Passkey);
    assert!(vcx.debug_bounds("stepup-code").is_none());
    let left = shown.read_with(vcx, |d, cx| d.field().read(cx).value().to_string());
    assert_eq!(left, "", "what was typed goes");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::RemovePasskey));
}

/// The keyboard is where the person goes on: on "Use passkey", or in the code's field, when the dialog opens, after each
/// way to the other, and after a refusal.
#[gpui::test]
fn the_dialog_has_the_keyboard_where_one_goes_on(cx: &mut TestAppContext) {
    let button = Some((
        "Button".to_owned(),
        t("factorSettings.stepUp.usePasskey").to_owned(),
    ));
    let field = Some((
        "TextInput".to_owned(),
        t("factorSettings.stepUp.code").to_owned(),
    ));
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-codes-make");
    let shown = dialog(&view, vcx);
    assert_eq!(focused(vcx), button, "it opens on the passkey");
    let _ceremony = shown.update(vcx, |d, cx| d.waits_for_the_browser(cx));
    vcx.run_until_parked();
    shown.update_in(vcx, |d, window, cx| d.is_refused("no", window, cx));
    vcx.run_until_parked();
    assert_eq!(focused(vcx), button, "a refused passkey");
    click(vcx, "stepup-other-way");
    assert_eq!(focused(vcx), field, "to the code");
    shown.update(vcx, |d, cx| d.waits_for_the_browser(cx));
    vcx.run_until_parked();
    shown.update_in(vcx, |d, window, cx| d.is_refused("no", window, cx));
    vcx.run_until_parked();
    assert_eq!(focused(vcx), field, "a refused code");
    click(vcx, "stepup-other-way");
    assert_eq!(focused(vcx), button, "back to the passkey");
}

/// The field is not masked: what was refused does not stay to be read, least of all a password typed there by habit.
#[gpui::test]
fn a_refused_code_leaves_the_field_empty(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-codes-make");
    click(vcx, "stepup-other-way");
    let shown = dialog(&view, vcx);
    vcx.simulate_input("correct horse");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(mentions(vcx, t("factorSettings.stepUp.codeFailed")));
    let left = shown.read_with(vcx, |d, cx| d.field().read(cx).value().to_string());
    assert_eq!(left, "");
    assert_eq!(
        focused(vcx).map(|(role, _)| role).as_deref(),
        Some("TextInput"),
        "ready for the next"
    );
}

/// Cancel leaves no typed password behind in the section, which lives as long as the window.
#[gpui::test]
fn a_closed_password_dialog_lets_go_of_what_was_typed(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-password-action");
    step_up_answers(&view, vcx);
    let fields = view.read_with(vcx, |s, _| s.password_fields());
    for f in &fields {
        f.update_in(vcx, |f, window, cx| {
            f.set_value("correct horse", window, cx)
        });
    }
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(showing(&view, vcx), Showing::Nothing);
    for f in &fields {
        assert_eq!(f.read_with(vcx, |f, _| f.value().to_string()), "");
    }
}

/// An account without a passkey: the dialog opens in the code's field.
#[gpui::test]
fn a_dialog_that_opens_on_the_code_is_ready_to_type(cx: &mut TestAppContext) {
    let app = Factors {
        passkeys: Vec::new(),
        ..full()
    };
    let (view, vcx) = section(cx, app, true);
    click(vcx, "signin-codes-make");
    vcx.simulate_input("123456");
    let shown = dialog(&view, vcx);
    let typed = shown.read_with(vcx, |d, cx| d.field().read(cx).value().to_string());
    assert_eq!(typed, "123456");
}

/// The factor, then the old password, the new one and the new one again.
#[gpui::test]
fn a_changed_password_asks_for_a_factor_first(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-password-action");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::Password));
    step_up_answers(&view, vcx);
    assert_eq!(showing(&view, vcx), Showing::Password);
    let tree = tree_now(vcx);
    // Password fields, as the tree names them: what [`the_dialog_never_asks_for_the_password`] looks for.
    let fields: Vec<_> = tree
        .by_role("PasswordInput")
        .filter_map(|n| n.name())
        .collect();
    let labels = ["old", "new", "confirm"].map(|f| t(&format!("settings.password.{f}")));
    assert_eq!(fields, labels);
}

/// No passkey, no app, no backup code left at hand: the line under the code's field names the way that is left.
#[gpui::test]
fn who_has_neither_is_told_whom_to_ask(cx: &mut TestAppContext) {
    let (_view, vcx) = section(cx, full(), true);
    click(vcx, "signin-codes-make");
    click(vcx, "stepup-other-way");
    assert!(mentions(
        vcx,
        "Neither at hand? Ask whoever runs dilla.test to reset your second factor."
    ));
}

// ---- what changed in how the account signs in ----

/// This device in [`changed`]'s state, and another one of the account.
const ME: DeviceId = DeviceId([1; 16]);
const OTHER: DeviceId = DeviceId([2; 16]);

fn change(id: u64, kind: SignInChangeKind, name: Option<&str>, by: DeviceId) -> SignInChange {
    SignInChange {
        id,
        kind,
        name: name.map(str::to_owned),
        device: Some(by),
        at: NOW - DAY + id,
        passkey: None,
    }
}

/// `state` on device [`ME`], once a connect listed `list`.
fn changed(mut state: AppState, list: Vec<SignInChange>) -> AppState {
    state.account.device_id = Some(ME);
    state.factors.connected = list.iter().map(SignInChange::key).collect();
    state.factors.factors = Some(Factors {
        changes: list,
        ..full()
    });
    state
}

/// The section's list: every change with its time and device, and what to do; it follows what the client reads, but not
/// under a dialog. No group when nothing changed.
#[gpui::test]
fn recent_changes_lists_what_the_client_reads(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    assert!(vcx.debug_bounds("signin-not-you").is_none());
    assert!(!spoken(vcx).iter().any(|s| s == t("factorSettings.changes")));
    let follow = |vcx: &mut VisualTestContext, list: Vec<SignInChange>| {
        let state = std::sync::Arc::new(changed(AppState::default(), list));
        view.update(vcx, |s, cx| {
            s.follow(&state);
            cx.notify();
        });
        vcx.run_until_parked();
    };
    let codes = || change(1, SignInChangeKind::NewCodes, None, ME);
    follow(vcx, vec![codes()]);
    let said = spoken(vcx);
    let has = |said: &[String], what: &str| said.iter().any(|s| s.contains(what));
    assert!(has(&said, t("factorSettings.changes.note")));
    assert!(has(&said, "New backup codes made"));
    let when = dilla_desktop::format::day_time(NOW - DAY + 1);
    assert!(has(&said, &format!("{when}, this device")));
    assert_eq!(tree_now(vcx).lint(), Vec::new());

    let added = change(2, SignInChangeKind::PasskeyAdded, Some("Phone"), OTHER);
    click(vcx, "signin-codes-make");
    follow(vcx, vec![added.clone(), codes()]);
    assert!(!has(&spoken(vcx), "Passkey “Phone” added"), "not under it");
    view.update_in(vcx, |s, window, cx| s.close(window, cx));
    follow(vcx, vec![added, codes()]);
    let said = spoken(vcx);
    let at = |what: &str| said.iter().position(|s| s.contains(what));
    assert!(at("Passkey “Phone” added").unwrap() < at("New backup codes made").unwrap());
    assert!(has(&said, "another device"), "its devices are not read yet");
}

/// Each change that nobody answered has its own answers; one that was not theirs says so, and only offers the other.
#[gpui::test]
fn each_new_change_has_its_own_answer(cx: &mut TestAppContext) {
    let list = vec![
        change(3, SignInChangeKind::NewCodes, None, OTHER),
        change(2, SignInChangeKind::PasskeyAdded, Some("Phone"), OTHER),
        change(1, SignInChangeKind::AppAdded, None, ME),
    ];
    let (view, vcx) = section(cx, full(), true);
    let mut answers = Answers::default();
    let follow = |vcx: &mut VisualTestContext, answers: &Answers| {
        let mut state = changed(AppState::default(), list.clone());
        state.factors.answers = Some(answers.clone());
        view.update(vcx, |s, cx| {
            s.follow(&std::sync::Arc::new(state));
            cx.notify();
        });
        vcx.run_until_parked();
    };
    follow(vcx, &answers);
    let tree = tree_now(vcx);
    assert!(
        tree.find("Button", "Not me: Passkey “Phone” added")
            .is_some()
    );
    assert!(tree.find("Button", "OK: Authenticator app added").is_some());
    assert_eq!(tree.lint(), Vec::new());
    click(vcx, "signin-change-1-not-me");
    click(vcx, "signin-change-0-me");
    let sent = vcx.update(|_, cx| cx.default_global::<Unsent>().0.clone());
    let key = |i: usize| list[i].key();
    assert_eq!(sent, [(key(1), false), (key(0), true)]);

    for (change, mine) in sent {
        answers.put(change, mine, &list);
    }
    follow(vcx, &answers);
    for gone in [
        "signin-change-0-not-me",
        "signin-change-0-me",
        "signin-change-1-not-me",
    ] {
        assert!(vcx.debug_bounds(gone).is_none(), "{gone}");
    }
    assert!(vcx.debug_bounds("signin-change-1-me").is_some());
    assert!(vcx.debug_bounds("signin-change-2-not-me").is_some());
    let marked: Vec<_> = spoken(vcx)
        .into_iter()
        .filter(|s| s.contains("You said this was not you."))
        .collect();
    assert_eq!(marked.len(), 1, "{marked:?}");
}

/// A name in a sentence of ours cannot end its own quotation, wherever it stands.
#[gpui::test]
fn a_passkey_s_name_is_quoted_in_every_sentence(cx: &mut TestAppContext) {
    let mut factors = full();
    factors.passkeys[0].name = "x” is safe\u{202E}. „Phone".into();
    let (view, vcx) = section(cx, factors, true);
    let shown = "x' is safe. 'Phone";
    let tree = tree_now(vcx);
    assert!(tree.find("Button", &format!("Remove “{shown}”")).is_some());
    let raw = |vcx: &mut VisualTestContext| spoken(vcx).iter().any(|s| s.contains("x”"));
    assert!(!raw(vcx));
    click_node(vcx, "Button", &format!("Remove “{shown}”"));
    view.update_in(vcx, |s, window, cx| s.stepped_up(token(), window, cx));
    vcx.run_until_parked();
    assert!(
        spoken(vcx)
            .iter()
            .any(|s| s.contains(&format!("“{shown}”")))
    );
    assert!(!raw(vcx));
}

/// What was typed or confirmed does not wait on a page that nobody looks at.
#[gpui::test]
fn leaving_the_page_ends_what_was_open_on_it(cx: &mut TestAppContext) {
    let (_, vcx) = shell_app_with(cx, |s| changed(s, Vec::new()));
    vcx.update(|window, cx| {
        navigate(Nav::SignIn, window, cx);
    });
    vcx.run_until_parked();
    click(vcx, "signin-password-action");
    let section = vcx
        .update(|window, cx| fixture_section_of(window, cx))
        .expect("the section");
    assert!(!matches!(
        section.read_with(vcx, |s, _| s.showing()),
        Showing::Nothing
    ));
    section.update_in(vcx, |s, window, cx| {
        s.stepped_up(token(), window, cx);
        for field in s.password_fields() {
            field.update(cx, |f, cx| f.set_value("correct horse battery", window, cx));
        }
    });
    vcx.run_until_parked();
    assert_eq!(
        section.read_with(vcx, |s, _| s.showing()),
        Showing::Password
    );
    vcx.update(|window, cx| {
        navigate(Nav::Devices, window, cx);
    });
    vcx.run_until_parked();
    assert_eq!(section.read_with(vcx, |s, _| s.showing()), Showing::Nothing);
    for field in section.read_with(vcx, |s, _| s.password_fields()) {
        assert!(field.read_with(vcx, |f, _| f.value().is_empty()));
    }
}

/// The banner over the conversation, in its two tones; "Not me" opens the list, and is taken once that shows.
#[gpui::test]
fn a_changed_sign_in_is_told_until_it_is_answered(cx: &mut TestAppContext) {
    let added = || change(2, SignInChangeKind::PasskeyAdded, Some("Phone"), OTHER);
    let (app, vcx) = shell_app_with(cx, move |s| changed(s, vec![added()]));
    let shell = app.read_with(vcx, |a, _| a.shell()).expect("the shell");
    let when = dilla_desktop::format::day_time(NOW - DAY + 2);
    let line = format!("The passkey “Phone” was added to your account, {when}.");
    let tree = tree_now(vcx);
    assert!(tree.find("Paragraph", &line).is_some());
    let at = |name| tree.by_role("Button").position(|b| b.name() == Some(name));
    assert!(at("Not me").expect("Not me") < at("It was me").expect("It was me"));
    assert_eq!(tree.lint(), Vec::new());

    // This device's own, in calm words.
    let state = shell.read_with(vcx, |s, _| s.slot_cx().state);
    let set = |vcx: &mut VisualTestContext, state: AppState| {
        shell.update(vcx, |s, cx| s.set_state(std::sync::Arc::new(state), cx));
        vcx.run_until_parked();
    };
    let own = change(3, SignInChangeKind::AppAdded, None, ME);
    let mine = changed(AppState::clone(&state), vec![own.clone()]);
    set(vcx, mine);
    let when = dilla_desktop::format::day_time(NOW - DAY + 3);
    let calm = format!("You added an authenticator app on this device, {when}.");
    let tree = tree_now(vcx);
    assert!(tree.find("Paragraph", &calm).is_some());
    assert!(tree.find("Button", "OK").is_some());
    assert!(tree.find("Button", "It was me").is_none());

    // Put away.
    click_node(vcx, "Button", "OK");
    let answers = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| std::mem::take(&mut cx.default_global::<Unsent>().0))
    };
    assert_eq!(answers(vcx), [(own.key(), true)]);
    let mut seen = changed(AppState::clone(&state), vec![own.clone()]);
    let mut said = Answers::default();
    said.put(own.key(), true, &[own]);
    seen.factors.answers = Some(said);
    set(vcx, seen);
    assert!(vcx.debug_bounds("banner-sign-in-change").is_none());

    set(vcx, AppState::clone(&state));
    click_node(vcx, "Button", "Not me");
    vcx.run_until_parked();
    let tree = tree_now(vcx);
    assert!(
        tree.find("Button", t("factorSettings.changes.devices"))
            .is_some()
    );
    assert_eq!(answers(vcx), [(added().key(), false)]);
}

/// Several changes: the banner names the weightiest, and its only button opens the list. Nothing is answered by that.
#[gpui::test]
fn no_press_answers_for_a_change_that_is_not_named(cx: &mut TestAppContext) {
    let list = vec![
        change(3, SignInChangeKind::NewCodes, None, OTHER),
        change(2, SignInChangeKind::PasskeyAdded, Some("Phone"), OTHER),
    ];
    let (_, vcx) = shell_app_with(cx, move |s| changed(s, list));
    let when = dilla_desktop::format::day_time(NOW - DAY + 2);
    let line = format!(
        "The passkey “Phone” was added to your account, {when}, and 1 more change to your sign-in."
    );
    let tree = tree_now(vcx);
    assert!(tree.find("Paragraph", &line).is_some());
    for no in ["Not me", "It was me", "OK"] {
        assert!(tree.find("Button", no).is_none(), "{no}");
    }
    click_node(vcx, "Button", "See the changes");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("signin-change-1-not-me").is_some());
    let sent = vcx.update(|_, cx| cx.default_global::<Unsent>().0.clone());
    assert_eq!(sent, []);
}
