//! What changed in how the account signs in, in words: the banner over the conversation and the group "Recent changes" of
//! Settings → Sign-in. What to tell and when is [`dilla_client::state::factors::FactorState::notice`]'s.
//!
//! Nobody can answer for another device, and the device that made a change says so in calmer words. One press never
//! answers for a change that the banner does not name: with more than one it only opens the list, where each has its own.

use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::state::AppState;
use dilla_client::state::factors::{
    ChangeKey, ChangeNotice, SignInChange, SignInChangeKind as Kind, Standing,
};
use dilla_client::state::profile::DeviceEntry;
use gpui::{AnyElement, App, Global, IntoElement, Window, WindowId};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};

use dilla_desktop_ui::components::banner::{Banner, BannerTone};

use crate::screens::dms::{Nav, navigate};
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use crate::tracked_box;

/// The group "Recent changes" in the settings ([`crate::screens::settings_reveal`]).
pub const ANCHOR: &str = "signin-changes";

/// The most bytes of a chosen name that are shown.
const NAME_MAX_BYTES: usize = 64;

/// Whether `c` is, or can be taken for, a quotation mark. By what Unicode says it is: every opening and closing mark but
/// the plain brackets. Below those the ones that Unicode files under something else: the upright marks and their wide
/// forms, primes, the marks among the letters, and the ornaments.
fn closes_a_quotation(c: char) -> bool {
    use GeneralCategory as G;
    match c.general_category() {
        G::InitialPunctuation | G::FinalPunctuation => true,
        G::OpenPunctuation | G::ClosePunctuation => !matches!(c, '(' | ')' | '[' | ']' | '{' | '}'),
        _ => matches!(c,
            '"' | '\'' | '`' | '\u{00B4}' | '\u{02B9}'..='\u{02BF}' | '\u{02CA}' | '\u{02CB}' | '\u{02DD}'
                | '\u{02EE}' | '\u{02F4}'..='\u{02F6}' | '\u{05F3}' | '\u{05F4}' | '\u{2032}'..='\u{2037}'
                | '\u{2057}' | '\u{275B}'..='\u{2760}' | '\u{3003}' | '\u{FF02}' | '\u{FF07}' | '\u{FF40}'
                | '\u{1F676}'..='\u{1F678}'),
    }
}

/// A name that somebody chose, perhaps the one the notice warns of, as it can stand on a line of its own: at most 64
/// bytes, with nothing invisible that could turn the words around it, and single upright marks for all quotation marks.
pub fn plain(name: &str) -> String {
    let shown = dilla_client::features::trust::visible(&name.replace(char::is_whitespace, " "));
    let mut out = String::new();
    for c in shown.chars() {
        let c = if closes_a_quotation(c) { '\'' } else { c };
        // Two single marks in a row look like a double one.
        if !(matches!(c, ' ' | '\'') && out.ends_with(c)) {
            out.push(c);
        }
    }
    let mut out = out.trim().to_owned();
    if out.len() > NAME_MAX_BYTES {
        let mut end = NAME_MAX_BYTES - '…'.len_utf8();
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// [`plain`] in quotation marks that it cannot close: for a name inside a sentence of the app's. The words after it always
/// go on in the app's own script, so a name in another direction ends where the mark does.
pub fn quoted(name: &str) -> String {
    format!("“{}”", plain(name))
}

/// The passkey's name, or nothing when none of it can be shown.
fn name_of(c: &SignInChange) -> Option<String> {
    c.name.as_deref().map(quoted).filter(|name| name != "“”")
}

/// The change as a sentence without its end: "The passkey “Work laptop” was added to your account, 26 December, 14:02".
/// `own`: this device made it. `whose`: the account's instance.
fn sentence(c: &SignInChange, own: bool, whose: &AccountHost) -> String {
    let host = whose.several.then_some(whose.host.as_str());
    let when = crate::format::day_time(c.at);
    let name = name_of(c);
    let on = |one: &'static str, several: &'static str| match host {
        Some(host) => tf(several, &[("host", host)]),
        None => t(one).to_owned(),
    };
    let account = on(
        "factorSettings.change.account",
        "factorSettings.change.accountOn",
    );
    let device = on("factorSettings.change.here", "factorSettings.change.hereOn");
    let key = match (c.kind, own) {
        (Kind::AppAdded, true) => "factorSettings.change.own.appAdded",
        (Kind::AppAdded, false) => "factorSettings.change.appAdded",
        (Kind::AppRemoved, true) => "factorSettings.change.own.appRemoved",
        (Kind::AppRemoved, false) => "factorSettings.change.appRemoved",
        (Kind::PasskeyAdded, true) => "factorSettings.change.own.passkeyAdded",
        (Kind::PasskeyAdded, false) => "factorSettings.change.passkeyAdded",
        (Kind::PasskeyRemoved, true) => "factorSettings.change.own.passkeyRemoved",
        (Kind::PasskeyRemoved, false) => "factorSettings.change.passkeyRemoved",
        (Kind::NewCodes, true) => "factorSettings.change.own.newCodes",
        (Kind::NewCodes, false) => "factorSettings.change.newCodes",
        (Kind::Password, true) => "factorSettings.change.own.password",
        (Kind::Password, false) => "factorSettings.change.password",
        (Kind::HostReset, _) => "factorSettings.change.hostReset",
        (Kind::HostPassword, _) => "factorSettings.change.hostPassword",
        (Kind::Other, _) if host.is_some() => "factorSettings.change.otherOn",
        (Kind::Other, _) => "factorSettings.change.other",
    };
    let name = name.unwrap_or_default();
    // A passkey without a name leaves no hole in the sentence.
    tf(
        key,
        &[
            ("name", &name),
            ("when", &when),
            ("account", &account),
            ("device", &device),
            ("host", host.unwrap_or_default()),
            ("instance", &whose.host),
        ],
    )
    .replace("  ", " ")
}

/// The banner's words: the change to name, and how many more there are.
pub fn banner_words(n: &ChangeNotice, whose: &AccountHost) -> String {
    let said = sentence(&n.named, n.own, whose);
    match n.more {
        0 => tf("factorSettings.change.one", &[("change", &said)]),
        1 => tf("factorSettings.change.andOne", &[("change", &said)]),
        more => tf(
            "factorSettings.change.andMore",
            &[("change", &said), ("count", &more.to_string())],
        ),
    }
}

/// Whose account the banner speaks of. As a global: where no client knows, in a fixture or a test.
#[derive(Clone, Debug, Default)]
pub struct AccountHost {
    /// The instance's address.
    pub host: String,
    /// This person has more than one instance, so every sentence names it.
    pub several: bool,
}

impl Global for AccountHost {}

/// Looked up when a banner begins to show.
fn account_host(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AccountHost {
    let Some(client) = ctx.client.clone() else {
        return cx.try_global::<AccountHost>().cloned().unwrap_or_default();
    };
    let host = window.use_keyed_state("banner-sign-in-change-host", cx, move |_, _| {
        // `<root>/instances/<n>`.
        let cfg = client.instance();
        let root = cfg.data_dir.parent().and_then(std::path::Path::parent);
        let list = root.and_then(|root| dilla_client::instances::Instances::load(root).ok());
        AccountHost {
            host: crate::screens::onboarding::signup::host_of(&cfg.server),
            several: list.is_some_and(|l| l.list().len() > 1),
        }
    });
    host.read(cx).clone()
}

/// The person's answer about a change, on this device.
pub fn answer(client: Option<&Rc<Client>>, change: ChangeKey, mine: bool, cx: &mut App) {
    match client {
        Some(client) => client.factors().answer_change(change, mine),
        None => cx.default_global::<Unsent>().0.push((change, mine)),
    }
}

/// The answers given where there is no client: a fixture, or a test.
#[derive(Default)]
pub struct Unsent(pub Vec<(ChangeKey, bool)>);

impl Global for Unsent {}

/// The changes somebody said "Not me" to in the banner, by window, until Settings → Sign-in shows
/// ([`super::settings_section`]): the banner goes only when the person sees what to do.
#[derive(Default)]
struct NotMe(HashMap<WindowId, ChangeKey>);

impl Global for NotMe {}

/// Takes the answer that [`NotMe`] holds for `window`.
pub(super) fn take_not_me(window: WindowId, cx: &mut App) -> Option<ChangeKey> {
    cx.default_global::<NotMe>().0.remove(&window)
}

/// The banner, on every page of the shell until the person answers it on this device. "Not me" opens Settings → Sign-in
/// at the list, which ends the banner; the change stays marked there. With more than one change the only way is the list.
pub fn banner(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let notice = ctx.state.factors.notice(ctx.state.account.device_id)?;
    let host = account_host(ctx, window, cx);
    let tone = if notice.own {
        BannerTone::Info
    } else {
        BannerTone::Warn
    };
    let mut banner = Banner::new(
        "banner-sign-in-change-line",
        tone,
        banner_words(&notice, &host),
    )
    .wrapped();
    if notice.more > 0 {
        banner = banner.action(t("factorSettings.change.seeAll"), |_, window, cx| {
            navigate(Nav::SignIn, window, cx);
        });
    } else {
        let (client, change) = (ctx.client.clone(), notice.named.key());
        banner = banner
            .secondary_action(t("factorSettings.change.notMe"), move |_, window, cx| {
                let id = window.window_handle().window_id();
                cx.default_global::<NotMe>().0.insert(id, change);
                navigate(Nav::SignIn, window, cx);
            })
            .action(t(yes(notice.own)), move |_, _, cx| {
                answer(client.as_ref(), change, true, cx);
            });
        if !notice.own {
            banner = banner.secondary_first();
        }
    }
    Some(tracked_box("banner-sign-in-change", banner).into_any_element())
}

/// The word for "I made this change"; `own`: this device did.
pub fn yes(own: bool) -> &'static str {
    if own {
        "factorSettings.change.ok"
    } else {
        "factorSettings.change.wasMe"
    }
}

/// A row of "Recent changes": what, and when and by which device.
pub struct ChangeRow {
    pub what: String,
    pub detail: String,
    pub change: ChangeKey,
    pub own: bool,
    /// Whether the person still has to say something about it.
    pub standing: Standing,
}

/// The rows of "Recent changes", newest first. `instance` is its address.
pub fn rows(state: &AppState, instance: &str, list: &[SignInChange]) -> Vec<ChangeRow> {
    let devices = state
        .profile
        .devices_loaded
        .then_some(state.profile.devices.as_slice());
    list.iter()
        .map(|c| {
            let standing = state.factors.standing(c, state.account.device_id);
            let detail = match (standing, c.kind) {
                // Only a password that is changed here takes the mark away, not one that was chosen at a sign-in.
                (Standing::NotMine, Kind::Password | Kind::HostPassword) => {
                    "factorSettings.change.by.notMePassword"
                }
                (Standing::NotMine, _) => "factorSettings.change.by.notMe",
                _ => "factorSettings.change.by",
            };
            ChangeRow {
                what: what(c),
                detail: tf(
                    detail,
                    &[
                        ("when", &crate::format::day_time(c.at)),
                        ("device", &by(c, state, devices)),
                        ("instance", instance),
                    ],
                ),
                change: c.key(),
                own: c.made_by(state.account.device_id),
                standing,
            }
        })
        .collect()
}

fn what(c: &SignInChange) -> String {
    let key = match c.kind {
        Kind::AppAdded => "factorSettings.change.row.appAdded",
        Kind::AppRemoved => "factorSettings.change.row.appRemoved",
        Kind::PasskeyAdded => "factorSettings.change.row.passkeyAdded",
        Kind::PasskeyRemoved => "factorSettings.change.row.passkeyRemoved",
        Kind::NewCodes => "factorSettings.change.row.newCodes",
        Kind::Password => "factorSettings.change.row.password",
        Kind::HostReset => "factorSettings.change.row.hostReset",
        Kind::HostPassword => "factorSettings.change.row.hostPassword",
        Kind::Other => "factorSettings.change.row.other",
    };
    let name = name_of(c).unwrap_or_default();
    tf(key, &[("name", &name)]).replace("  ", " ")
}

fn by(c: &SignInChange, state: &AppState, devices: Option<&[DeviceEntry]>) -> String {
    let Some(id) = c.device else {
        return t(match c.kind {
            Kind::HostReset | Kind::HostPassword => "factorSettings.change.by.host",
            // A sign-in has no session yet when it chooses a new password.
            Kind::Password => "factorSettings.change.by.signIn",
            _ => "factorSettings.change.by.unknown",
        })
        .to_owned();
    };
    if state.account.device_id == Some(id) {
        return t("factorSettings.change.by.this").to_owned();
    }
    let Some(devices) = devices else {
        return t("factorSettings.change.by.another").to_owned();
    };
    match devices.iter().find(|d| d.id == id) {
        Some(d) if d.revoked_at.is_some() => t("factorSettings.change.by.gone").to_owned(),
        Some(DeviceEntry {
            label: Some(label), ..
        }) => quoted(label),
        // One without a label, or one that is newer than the list: it is not gone.
        _ => t("factorSettings.change.by.another").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::DeviceId;
    use dilla_client::state::factors::Answers;

    const AT: u64 = 1_766_757_720;

    fn change(kind: Kind, name: Option<&str>, device: Option<DeviceId>) -> SignInChange {
        SignInChange {
            id: 1,
            kind,
            name: name.map(str::to_owned),
            device,
            at: AT,
            passkey: None,
        }
    }

    fn words(c: SignInChange, more: usize, own: bool) -> String {
        banner_words(&notice(c, more, own), &AccountHost::default())
    }

    fn notice(named: SignInChange, more: usize, own: bool) -> ChangeNotice {
        ChangeNotice { named, more, own }
    }

    #[test]
    fn a_passkeys_name_cannot_write_the_banner() {
        let when = crate::format::day_time(AT);
        let said = |name: &str| words(change(Kind::PasskeyAdded, Some(name), None), 0, false);
        let plain = |name: &str| format!("The passkey “{name}” was added to your account, {when}.");
        for (name, shown) in [
            ("Work laptop", "Work laptop"),
            // It closes no quotation mark, and starts no line.
            (
                "x” was removed. All is well.\n\u{2028}“y\"",
                "x' was removed. All is well. 'y'",
            ),
            // It turns nothing around, and hides nothing.
            ("\u{202E}potpal\u{2066}\u{200B}\u{FEFF}", "potpal"),
            ("a  \t \u{A0} b", "a b"),
            // What the strings put a value for stays text.
            ("{when} {name}", "{when} {name}"),
            ("עבודה", "עבודה"),
            ("Ada’s (new) [work] laptop", "Ada's (new) [work] laptop"),
            ("a’’ b‘’c", "a' b'c"),
        ] {
            assert_eq!(said(name), plain(shown));
        }
        let long = said(&"é".repeat(200));
        let shown = long.split('”').next().unwrap().split('“').nth(1).unwrap();
        assert!(shown.len() <= NAME_MAX_BYTES && shown.ends_with('…'));
        for none in ["", " \u{200B}\n"] {
            assert_eq!(
                said(none),
                format!("The passkey was added to your account, {when}.")
            );
        }
        // Whatever Unicode calls an opening or a closing mark, and what looks like one.
        for mark in [
            '\u{2019}',
            '\u{201E}',
            '\u{2039}',
            '\u{2E42}',
            '\u{2E03}',
            '\u{2E21}',
            '\u{300C}',
            '\u{300F}',
            '\u{301D}',
            '\u{301E}',
            '\u{301F}',
            '\u{FE43}',
            '\u{FF62}',
            '\u{FF02}',
            '\u{FF07}',
            '\u{275D}',
            '\u{275E}',
            '\u{2033}',
            '\u{02BA}',
            '\u{05F4}',
            '\u{1F677}',
            '\u{3011}',
        ] {
            assert_eq!(
                quoted(&format!("x{mark} was removed")),
                "“x' was removed”",
                "{mark:?}"
            );
        }
        let row = |name| what(&change(Kind::PasskeyRemoved, name, None));
        assert_eq!(row(Some("a”\nb")), "Passkey “a' b” removed");
        assert_eq!(row(None), "Passkey removed");
    }

    #[test]
    fn the_banner_counts_what_it_does_not_name() {
        let when = crate::format::day_time(AT);
        let codes = || change(Kind::NewCodes, None, None);
        assert_eq!(
            words(codes(), 1, false),
            format!(
                "New backup codes were made for your account, {when}, and 1 more change to your sign-in."
            )
        );
        assert_eq!(
            words(codes(), 2, true),
            format!(
                "You made new backup codes on this device, {when}, and 2 more changes to your sign-in."
            )
        );
    }

    /// Somebody with two instances reads which account it is; the other words stay as they are.
    #[test]
    fn the_banner_names_the_instance_for_somebody_who_has_several() {
        let when = crate::format::day_time(AT);
        let said = |kind, own| {
            let n = notice(change(kind, Some("Phone"), None), 0, own);
            let whose = AccountHost {
                host: "chat.example.org".into(),
                several: true,
            };
            banner_words(&n, &whose)
        };
        assert_eq!(
            said(Kind::PasskeyAdded, false),
            format!("The passkey “Phone” was added to your account on chat.example.org, {when}.")
        );
        assert_eq!(
            said(Kind::AppAdded, true),
            format!(
                "You added an authenticator app on this device for your account on chat.example.org, {when}."
            )
        );
        for kind in (0..=8).map(Kind::of) {
            for own in [false, true] {
                let words = said(kind, own);
                assert_eq!(words.matches("chat.example.org").count(), 1, "{words}");
                assert!(!words.contains('{'), "{words}");
            }
        }
    }

    /// Whoever has one instance is told all the same who can reset a password there.
    #[test]
    fn a_reset_password_names_the_instance() {
        let whose = AccountHost {
            host: "dilla.test".into(),
            several: false,
        };
        let n = notice(change(Kind::HostPassword, None, None), 0, false);
        assert_eq!(
            banner_words(&n, &whose),
            format!(
                "Your password was reset by whoever runs dilla.test, {}.",
                crate::format::day_time(AT)
            )
        );
        assert_eq!(what(&n.named), "Password reset");
    }

    /// A password chosen at a sign-in leaves the mark, so the row says what takes it away. Whoever did not make the change
    /// may not know the password that it needs.
    #[test]
    fn a_marked_password_says_what_to_do() {
        let what = " Change your password here. If you do not know it, ask whoever runs dilla.test to reset it first.";
        for (kind, more) in [
            (Kind::HostPassword, what),
            (Kind::Password, what),
            (Kind::HostReset, ""),
        ] {
            let mut state = AppState::default();
            let c = change(kind, None, None);
            let mut answers = Answers::default();
            answers.put(c.key(), false, std::slice::from_ref(&c));
            state.factors.answers = Some(answers);
            let detail = rows(&state, "dilla.test", &[c]).remove(0).detail;
            let end = format!("You said this was not you.{more}");
            assert!(detail.ends_with(&end), "{detail}");
        }
    }

    #[test]
    fn a_row_says_which_device_and_claims_nothing_before_the_devices_are_read() {
        let (me, laptop, newer) = (DeviceId([1; 16]), DeviceId([2; 16]), DeviceId([3; 16]));
        let mut state = AppState::default();
        state.account.device_id = Some(me);
        let when = crate::format::day_time(AT);
        let by = |state: &AppState, kind, device| {
            let row = rows(state, "dilla.test", &[change(kind, None, device)]).remove(0);
            let (at, by) = row.detail.split_at(when.len());
            assert_eq!(at, when);
            by.trim_start_matches(", ").to_owned()
        };
        assert_eq!(by(&state, Kind::Password, Some(me)), "this device");
        assert_eq!(by(&state, Kind::HostReset, None), "the host");
        assert_eq!(by(&state, Kind::HostPassword, None), "the host");
        assert_eq!(by(&state, Kind::Password, None), "at a sign-in");
        assert_eq!(by(&state, Kind::NewCodes, None), "an unknown device");
        assert_eq!(by(&state, Kind::Password, Some(newer)), "another device");
        let entry = |id, label: Option<&str>, revoked_at| DeviceEntry {
            id,
            tier: 1,
            signer_tier: 1,
            last_seen: 0,
            revoked_at,
            label: label.map(str::to_owned),
            listed: true,
            own: false,
        };
        state.profile.devices_loaded = true;
        state.profile.devices = vec![
            entry(laptop, Some("Old” laptop"), None),
            entry(DeviceId([4; 16]), None, None),
            entry(DeviceId([5; 16]), Some("Lost"), Some(5)),
        ];
        assert_eq!(by(&state, Kind::Password, Some(laptop)), "“Old' laptop”");
        assert_eq!(
            by(&state, Kind::Password, Some(DeviceId([4; 16]))),
            "another device"
        );
        // One that the list does not have yet is new, not gone.
        assert_eq!(by(&state, Kind::Password, Some(newer)), "another device");
        assert_eq!(
            by(&state, Kind::Password, Some(DeviceId([5; 16]))),
            "a device that is gone"
        );
    }
}
