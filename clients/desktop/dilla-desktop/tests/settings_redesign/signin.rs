//! Task 9: Sign-in on the redesign's rows (README §5, §6, §7). Two groups, Password and Second factors with its note; a
//! passkey is an ordinary row; an instance that does not allow passkeys says so in `--warn` where the hint was and keeps
//! Add passkey, off; every factor change asks "Confirm it is you" first and only then shows its own dialog; New codes
//! confirms in `danger` with the count, focus on Cancel; Enter submits the password dialog. Nothing typed into a secret
//! field is ever in the accessibility tree.

use dilla_client::features::factors::{InstanceDoc, StepUpToken};
use dilla_client::state::AppState;
use dilla_client::state::factors::{Factors, PasskeyRow};
use dilla_desktop::screens::factor::settings::{Asked, Showing, SignInSection};
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::confirm_dialog::Tone;
use gpui::{Entity, TestAppContext, VisualTestContext};
use zeroize::Zeroizing;

use crate::frame_app::{focused, press};
use crate::support::tree_now;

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
/// (A fixture draws no step-up dialog; its Cancel and Escape end in the same `end` as [`SignInSection::close`].)
#[gpui::test]
fn cancel_lets_go_of_the_token_the_change_and_the_codes(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    // Cancel in the step-up.
    click(vcx, "signin-codes-make");
    assert_eq!(view.read_with(vcx, |s, _| s.holds()), (false, true, 0));
    view.update(vcx, |s, cx| s.close(cx));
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
        assert_eq!(
            view.read_with(vcx, |s, _| s.holds().0),
            false,
            "{button}: no token before the step-up answers"
        );
        view.update(vcx, |s, cx| s.close(cx));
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

/// README §7 rule 6: every change to a factor asks "Confirm it is you" first; its own dialog comes only after. The
/// password change is the one exception the section always had: its own dialog asks for the old password, which is the
/// proof. A first password on an account that holds a factor asks first.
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
        view.update(vcx, |s, cx| s.close(cx));
        vcx.run_until_parked();
    }
    // Adding a passkey: the step-up first (the add dialog needs a live client, so the fixture stops there).
    click(vcx, "signin-passkey-add");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::AddPasskey));
    view.update(vcx, |s, cx| s.close(cx));
    vcx.run_until_parked();
    // Changing the password: its own dialog, whose old password is the proof.
    click(vcx, "signin-password-action");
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
    view.update(vcx, |s, cx| s.close(cx));
    vcx.run_until_parked();
    click(vcx, "signin-password-action");
    assert_eq!(showing(&view, vcx), Showing::StepUp(Asked::FirstPassword));
    step_up_answers(&view, vcx);
    assert_eq!(showing(&view, vcx), Showing::Password);
}

/// README §7 rule 3 and 6: the password dialog opens with the keyboard in its first field, and Enter there submits it
/// (here the check says the new password is too short). What was typed is never in the tree.
#[gpui::test]
fn enter_submits_password_dialog(cx: &mut TestAppContext) {
    let (view, vcx) = section(cx, full(), true);
    click(vcx, "signin-password-action");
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
            t("factorSettings.passkeys.remove"),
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
    view.update(vcx, |s, cx| s.close(cx));
    vcx.run_until_parked();
    click(vcx, "signin-password-action");
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "the password dialog");
}
