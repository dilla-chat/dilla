//! The factors facet (Task 2d of the docs-screenshots plan): what the second-factor screens draw in a fixture with no
//! client, keyed by the fixture's name as `gifs` and `invites` are (the spec has no factors).
//!
//! - `user-settings/sign-in`: the account's factors slice (`AppState::factors`), as the instance's
//!   `GET /v1/auth/factors` would answer: a password, the authenticator app, one passkey and eight backup codes left.
//! - `user-settings/sign-in-changes` and `shell/sign-in-changed`: the same with changes to it, for the list and the
//!   banner; `-several` with three of them, and `-instance` for somebody who has more than one instance.
//! - `onboarding/factor-choose` and `onboarding/factor-app`: a new account owing its factor (the slice, `owed`), and for
//!   the app step the setup key [`totp_key`] the instance would have handed out. `onboarding/factor-password` is the same
//!   account on an instance that wants the password first.
//!
//! Every secret here is fictional: the setup key is a made-up base32 string, never one of a real account.

use dilla_client::features::factors::{InstanceDoc, TotpKey};
use dilla_client::state::factors::{Answers, Factors, PasskeyRow, SignInChange, SignInChangeKind};
use dilla_client::state::{AppState, DeviceId};
use zeroize::Zeroizing;

use super::pre_account::INSTANCE_NAME;

/// The fictional TOTP setup key the `onboarding/factor-app` fixture shows (base32, 32 characters).
pub const TOTP_SECRET: &str = "DILLAFIXTURETOTPKEYFORDOCSHOTSAA";

const DAY: u64 = 86_400;

/// Maps the facet into `state` (fixtures of a signed-in device).
pub(super) fn apply(name: &str, now: u64, state: &mut AppState) {
    let Some(mut f) = factors_of(name, now) else {
        return;
    };
    if matches!(
        name,
        "user-settings/sign-in-changes"
            | "shell/sign-in-changed"
            | "shell/sign-in-changed-several"
            | "shell/sign-in-changed-instance"
    ) {
        let device = |own: bool| {
            let mut devices = state.profile.devices.iter();
            devices.find(|d| d.own == own).map(|d| d.id)
        };
        let (me, other) = (device(true), device(false));
        f.changes = changes(name, now, me, other.unwrap_or(DeviceId([0xEE; 16])));
        state.account.device_id = me;
        state.factors.connected = f.changes.iter().map(SignInChange::key).collect();
        // The newest was answered "Not me", the passkey not at all, and the others are old stories.
        if name == "user-settings/sign-in-changes" {
            let mut answers = Answers::default();
            for (i, mine) in [(0, false), (2, true), (3, true), (4, true)] {
                answers.put(f.changes[i].key(), mine, &f.changes);
            }
            state.factors.answers = Some(answers);
        }
    }
    state.factors.factors = Some(f);
}

/// What changed in how the account signs in, newest first: by another device, by this one (`me`), by the host. The
/// banner's fixture has only another device's.
fn changes(name: &str, now: u64, me: Option<DeviceId>, other: DeviceId) -> Vec<SignInChange> {
    let change = |id, kind, name: Option<&str>, device, days| SignInChange {
        id,
        kind,
        name: name.map(str::to_owned),
        device,
        at: now - days * DAY,
        passkey: None,
    };
    let added = change(
        4,
        SignInChangeKind::PasskeyAdded,
        Some("Work laptop"),
        Some(other),
        12,
    );
    match name {
        "shell/sign-in-changed" | "shell/sign-in-changed-instance" => return vec![added],
        // The passkey is the oldest of them, and is the one to name.
        "shell/sign-in-changed-several" => {
            return vec![
                change(6, SignInChangeKind::NewCodes, None, Some(other), 11),
                change(5, SignInChangeKind::AppRemoved, None, Some(other), 11),
                added,
            ];
        }
        _ => {}
    }
    vec![
        change(5, SignInChangeKind::NewCodes, None, Some(other), 11),
        added,
        change(3, SignInChangeKind::AppAdded, None, me, 30),
        change(2, SignInChangeKind::HostReset, None, None, 31),
        change(1, SignInChangeKind::Password, None, me, 45),
    ]
}

/// The account's factors for fixture `name`, if it names them.
pub fn factors_of(name: &str, now: u64) -> Option<Factors> {
    match name {
        "user-settings/sign-in"
        | "user-settings/sign-in-changes"
        | "shell/sign-in-changed"
        | "shell/sign-in-changed-several"
        | "shell/sign-in-changed-instance" => Some(Factors {
            owed: false,
            totp: Some(now - 30 * DAY),
            passkeys: vec![PasskeyRow {
                id: "a1".repeat(16),
                name: "Work laptop".into(),
                created: now - 12 * DAY,
                last_used: Some(now - 2 * DAY),
            }],
            backup_codes_left: 8,
            has_password: true,
            password_changed: Some(now - 45 * DAY),
            changes: Vec::new(),
        }),
        "onboarding/factor-choose" | "onboarding/factor-app" | "onboarding/factor-password" => {
            Some(Factors {
                owed: true,
                has_password: true,
                ..Factors::default()
            })
        }
        _ => None,
    }
}

/// The instance that fixture `name`'s banner names: its person has another one too.
pub fn account_host(name: &str) -> crate::screens::factor::changes::AccountHost {
    crate::screens::factor::changes::AccountHost {
        host: INSTANCE_NAME.to_owned(),
        several: name == "shell/sign-in-changed-instance",
    }
}

/// The setup key of fixture `name`: the app step's only.
pub fn totp_key(name: &str, username: &str) -> Option<TotpKey> {
    (name == "onboarding/factor-app").then(|| TotpKey {
        secret: Zeroizing::new(TOTP_SECRET.to_owned()),
        uri: Zeroizing::new(format!(
            "otpauth://totp/{INSTANCE_NAME}:{username}?secret={TOTP_SECRET}&issuer={INSTANCE_NAME}"
        )),
    })
}

/// The instance's document as the fixtures' instance (dilla-testhost, `dilla.test`) answers it: passkeys on, so the
/// screens offer them as a live instance with WebAuthn does.
pub fn instance_doc() -> InstanceDoc {
    InstanceDoc {
        name: INSTANCE_NAME.to_owned(),
        passkeys: true,
        oidc: false,
    }
}

/// The fixtures' instance address.
pub fn server() -> url::Url {
    url::Url::parse(&format!("https://{INSTANCE_NAME}")).expect("a url")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_fixtures_get_factors_and_only_the_app_step_a_key() {
        assert!(factors_of("user-settings/devices", 1).is_none());
        let settings = factors_of("user-settings/sign-in", 100 * DAY).unwrap();
        assert!(settings.holds_factor() && !settings.owed);
        assert!(factors_of("onboarding/factor-choose", 1).unwrap().owed);
        assert!(totp_key("onboarding/factor-choose", "ada").is_none());
        let key = totp_key("onboarding/factor-app", "ada").unwrap();
        assert_eq!(key.secret.as_str(), TOTP_SECRET);
        assert!(
            TOTP_SECRET
                .bytes()
                .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
        );
    }
}
