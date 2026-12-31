//! The boot splash and the fatal screen (packages/web/src/screens/Boot.tsx, packages/ui/src/Splash).
//!
//! The full-window surface of the app while it starts and when it cannot: the brand, one status line (`› ` in the accent,
//! then the text) with an optional detail under it, and an optional action. The browser's `unsupported` and `other-tab`
//! phases have no counterpart here (the store is the OS keychain's, and an instance has no second tab).
//!
//! - [`loading`]: "Starting dilla" while `Client::start` runs.
//! - [`fatal`]: "dilla could not start" with the stable code of what failed and a Try again action. The code is
//!   [`fatal_code`], never the error's text: that can name a path or a server.
//! - `revoked` (Package 10d): the instance no longer accepts this device (its start was refused as revoked, unlisted or
//!   out of its session's scope). The web's words, and Forget this browser behind a confirmation, which wipes this
//!   device's data for the instance and leaves the account's device list alone (Boot.tsx `forgetBrowser`).
//! - `account-deleted`: the instance said that the account was deleted (`E_ACCOUNT_DELETED`). It never says who did it, so
//!   neither does the splash; nothing is wiped before Forget this device, and its confirmation offers no way back in.
//! - `host-restored`: the server was restored from an older backup that does not know this device. No removal, and never
//!   worded as one: Try again comes first, Forget this device (behind the same confirmation) second.
//! - `store-lost`: the key that opens the instance's store is gone from the keychain. Reset this browser behind a
//!   confirmation wipes the data the key opened (Boot.tsx `resetDevice`); `resetting` shows while it runs.
//!
//! A client that ends while it runs shows the splash its next start would show ([`ended`]). Where Forget this device is
//! offered, the unsent text it would delete can be copied first ([`unsent_text`]).
//!
//! The words are the web's (`boot.*`) except where they name the browser or a page reload: the desktop's own wording
//! (packages/web/src/strings/desktopOverrides.ts) says "Reload to try again, or switch to another instance". The action
//! restarts the client.

use std::collections::HashSet;
use std::rc::Rc;

use dilla_client::ClientError;
use dilla_client::features::diagnostics::stable_code;
use dilla_client::features::{drafts, sending};
use dilla_client::state::{
    AccountFailure, AccountPhase, AppState, ChannelId, Ended, MessageId, TimelineItem,
    TimelineItemState,
};
use gpui::{AnyElement, App, ElementId, IntoElement, ParentElement, Styled, Window, div};

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind};
use dilla_desktop_ui::metrics::LABEL_TRACKING_WIDE;
use dilla_desktop_ui::text::{MONO_ADVANCE, line, line_height, paragraph};
use dilla_desktop_ui::tokens::{color, font, radius, text};

use crate::strings::{t, tf};
use crate::tracked;

/// What the splash draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Boot {
    Loading,
    Fatal {
        code: String,
    },
    /// The store was written by a newer dilla (`E_STORE_NEWER`): explained, never offered a reset.
    StoreNewer {
        found: u32,
        supported: u32,
    },
    /// The instance no longer accepts this device: Forget this browser.
    Revoked,
    /// The account was deleted: Forget this device.
    AccountDeleted {
        host: String,
        username: String,
    },
    /// The server was restored from an older backup, which does not know this device.
    HostRestored {
        host: String,
    },
    /// The store's key is gone from the keychain: Reset this browser.
    StoreLost,
    /// A Forget or a Reset is wiping this device's data.
    Resetting,
}

impl Boot {
    /// The status line's `strings.rs` key.
    pub fn status_key(&self) -> &'static str {
        match self {
            Self::Loading => "boot.loading.status",
            Self::Fatal { .. } => "boot.error.status",
            Self::StoreNewer { .. } => "boot.storeNewer.status",
            Self::Revoked => "boot.revoked.status",
            Self::AccountDeleted { .. } => "boot.accountDeleted.status",
            Self::HostRestored { .. } => "boot.hostRestored.status",
            Self::StoreLost => "boot.storeLost.status",
            Self::Resetting => "boot.resetting.status",
        }
    }

    /// The detail under the status, if any.
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Loading | Self::Resetting => None,
            Self::Revoked => Some(t("boot.revoked.detail").to_owned()),
            Self::AccountDeleted { host, username } => Some(tf(
                "boot.accountDeleted.detail",
                &[("host", host), ("username", username)],
            )),
            Self::HostRestored { host } => Some(tf("boot.hostRestored.detail", &[("host", host)])),
            Self::StoreLost => Some(t("boot.storeLost.detail").to_owned()),
            Self::Fatal { code } => Some(tf("boot.error.detail", &[("code", code)])),
            Self::StoreNewer { found, supported } => Some(tf(
                "boot.storeNewer.detail",
                &[
                    ("found", &found.to_string()),
                    ("supported", &supported.to_string()),
                ],
            )),
        }
    }

    /// The action's label, if any.
    pub fn action_key(&self) -> Option<&'static str> {
        match self {
            Self::Loading | Self::Resetting => None,
            Self::Revoked | Self::AccountDeleted { .. } => Some("boot.revoked.action"),
            Self::HostRestored { .. } => Some("boot.hostRestored.action"),
            Self::StoreLost => Some("boot.storeLost.action"),
            Self::Fatal { .. } => Some("boot.error.action"),
            Self::StoreNewer { .. } => Some("boot.storeNewer.action"),
        }
    }

    /// The quieter second action's label: for the failure splash back to the instance picker and sign-in, as the mobile
    /// splash's `secondary` (`MobileBootError`); for a restored server Forget this device.
    pub fn secondary_key(&self) -> Option<&'static str> {
        match self {
            Self::Fatal { .. } => Some("mobile.switchInstance"),
            Self::HostRestored { .. } => Some("boot.revoked.action"),
            _ => None,
        }
    }

    /// The confirmation behind the action that wipes (Boot.tsx's dialogs): its title, body and confirm keys. Only the
    /// resets ask. The body names the `host`.
    pub fn confirm_keys(&self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Self::Revoked | Self::HostRestored { .. } => Some((
                "boot.revoked.confirmTitle",
                "boot.revoked.confirmBody",
                "boot.revoked.confirmAction",
            )),
            Self::AccountDeleted { .. } => Some((
                "boot.revoked.confirmTitle",
                "boot.accountDeleted.confirmBody",
                "boot.revoked.confirmAction",
            )),
            Self::StoreLost => Some((
                "boot.storeLost.confirmTitle",
                "boot.storeLost.confirmBody",
                "boot.storeLost.confirmAction",
            )),
            _ => None,
        }
    }
}

/// What a failed `Client::start` leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartFailure {
    /// No account here yet, or a factor owed: the sign-up or the sign-in screen answers it.
    SignIn,
    /// The instance no longer accepts this device, which the client made sure of ([`ClientError::Revoked`]).
    Revoked,
    /// The account was deleted ([`ClientError::AccountDeleted`]).
    AccountDeleted,
    /// The server was restored from an older backup, which does not know this device.
    HostRestored,
    /// The store's key is gone from the keychain: the web's `store-lost`.
    StoreLost,
    /// The store is newer than this build.
    StoreNewer,
    /// Anything else: the fatal splash with its stable code.
    Fatal,
}

/// Sorts a failed start. `E_STORE_NEWER` arrives as a `Sync` code until the store reports its schema versions.
pub fn classify(error: &ClientError) -> StartFailure {
    match error {
        ClientError::FactorRequired | ClientError::NoIdentity => StartFailure::SignIn,
        ClientError::Revoked => StartFailure::Revoked,
        ClientError::AccountDeleted { .. } => StartFailure::AccountDeleted,
        ClientError::ServerRestored => StartFailure::HostRestored,
        // dilla-client's `StoreError::KeyMissing`, as the start reports it.
        ClientError::Store(m) if m.contains("key is missing") => StartFailure::StoreLost,
        ClientError::Sync(code) => match code.as_str() {
            "E_STORE_NEWER" => StartFailure::StoreNewer,
            _ => StartFailure::Fatal,
        },
        _ => StartFailure::Fatal,
    }
}

/// What the instance said as it refused the device of `state`.
pub fn refused(state: &AppState) -> ClientError {
    match state.account.ended {
        Some(Ended::Deleted) => ClientError::AccountDeleted {
            username: dilla_client::ScreenName(state.account.username.clone()),
        },
        Some(Ended::Refused) | None => ClientError::Revoked,
    }
}

/// Why the running client of `state` cannot go on, as its next start would report it; `None` while it can. A device that
/// signs itself out is refused too, but goes its own way.
pub fn ended(state: &AppState) -> Option<ClientError> {
    if state.profile.signing_out || state.profile.signed_out {
        return None;
    }
    match (state.account.phase, state.account.failure) {
        (AccountPhase::Revoked, _) => Some(refused(state)),
        (AccountPhase::Failed, Some(AccountFailure::ServerRestored)) => {
            Some(ClientError::ServerRestored)
        }
        (AccountPhase::Failed, cause) => {
            let cause = cause.unwrap_or(AccountFailure::Broken);
            Some(ClientError::Sync(cause.code().to_owned()))
        }
        _ => None,
    }
}

/// A text the person wrote on an instance that the instance does not hold. Its order is the one the screen copies them in:
/// by channel, then by thread, and in each the messages that wait or failed, oldest first, before the draft. The order
/// among channels is a steady one and says nothing: nothing kept tells which is newer.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Unsent {
    thread: bool,
    /// The channel's id, or that of the thread's first message.
    place: String,
    step: Step,
    /// Its place among those of its step.
    at: u64,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    /// In the outbox.
    Queued,
    /// On its way there: a send opens its channel first, which can wait for the connection.
    Sending,
    Draft,
}

/// The messages in the outbox of a client in `state` that its instance has not stored. A mention reads as its name. Those
/// the outbox does not hold yet are with the drafts ([`unsent_text`]).
pub fn unsent_messages(state: &AppState) -> Vec<Unsent> {
    use crate::screens::messages::mentions::{SpoilerMode, body_text_spoilers};
    let message = |channel, thread: Option<MessageId>, step, at: usize, body: &str| {
        let spoilers = dilla_client::features::notify::spoiler_spans(body).len();
        let shown = (0..=u16::MAX).take(spoilers).collect();
        let mode = SpoilerMode::Copy(&shown);
        Unsent {
            thread: thread.is_some(),
            place: thread.map_or_else(|| ChannelId::hex(&channel), |root| root.hex()),
            step,
            at: at as u64,
            text: body_text_spoilers(state, Some(channel), None, body, &mode).0,
        }
    };
    let waits = |i: &TimelineItem| {
        use TimelineItemState::{Failed, Pending};
        i.own && matches!(i.state, Pending | Failed)
    };
    let mut found = Vec::new();
    let mut in_threads = HashSet::new();
    for (root, thread) in &state.threads.threads {
        for (at, i) in thread.replies.iter().enumerate().filter(|(_, i)| waits(i)) {
            in_threads.insert(&i.key);
            found.push(message(
                thread.channel,
                Some(*root),
                Step::Queued,
                at,
                &i.body,
            ));
        }
    }
    for (channel, timeline) in &state.timelines {
        for (at, i) in timeline.items.iter().enumerate() {
            // After a restart the outbox no longer says which of its messages are replies in a thread.
            if waits(i) && !in_threads.contains(&i.key) {
                found.push(message(*channel, None, Step::Queued, at, &i.body));
            }
        }
    }
    found
}

/// `messages` ([`unsent_messages`]) and what an instance keeps, by key ([`drafts::Drafts`]), every draft and every message that was on its way
/// to the outbox, with a blank line between; `None` when there is none.
pub fn unsent_text(kept: Vec<(String, String)>, messages: &[Unsent]) -> Option<String> {
    let kept = kept.into_iter().filter_map(|(key, text)| {
        let (thread, place, step, at) = match drafts::place(&key) {
            Some(drafts::Place::Channel(place)) => (false, place, Step::Draft, 0),
            Some(drafts::Place::Thread(place)) => (true, place, Step::Draft, 0),
            None => {
                let (channel, at) = sending::place(&key)?;
                (false, channel, Step::Sending, at)
            }
        };
        Some(Unsent {
            thread,
            place: place.to_owned(),
            step,
            at,
            text,
        })
    });
    let mut all: Vec<Unsent> = messages.iter().cloned().chain(kept).collect();
    all.retain(|u| !u.text.trim().is_empty());
    all.sort();
    let text: Vec<String> = all.into_iter().map(|u| u.text).collect();
    (!text.is_empty()).then(|| text.join("\n\n"))
}

/// The splash a failed start on `host` shows. The versions are not reported by the client yet, so they read 0 as the web's
/// `?? 0` does.
pub fn failure_boot(error: &ClientError, host: &str) -> Boot {
    if let ClientError::AccountDeleted { username } = error {
        return Boot::AccountDeleted {
            host: host.to_owned(),
            username: username.0.clone(),
        };
    }
    match classify(error) {
        StartFailure::StoreNewer => Boot::StoreNewer {
            found: 0,
            supported: 0,
        },
        StartFailure::Revoked => Boot::Revoked,
        StartFailure::HostRestored => Boot::HostRestored {
            host: host.to_owned(),
        },
        StartFailure::StoreLost => Boot::StoreLost,
        _ => Boot::Fatal {
            code: fatal_code(error),
        },
    }
}

/// The stable code a failed start shows: the client's own code where it has one, else a fixed one per kind. Never the
/// error's text.
pub fn fatal_code(error: &ClientError) -> String {
    let code = match error {
        ClientError::Store(_) => "E_STORE",
        ClientError::NoIdentity => "E_NO_IDENTITY",
        ClientError::Revoked => "E_REVOKED",
        ClientError::AccountDeleted { .. } => "E_ACCOUNT_DELETED",
        ClientError::ServerRestored => "E_SERVER_RESTORED",
        ClientError::FactorRequired => "E_FACTOR_REQUIRED",
        ClientError::Network(_) => "E_NETWORK",
        ClientError::Sync(code) => code.as_str(),
        ClientError::Runtime(_) => "E_RUNTIME",
        _ => "E_UNKNOWN",
    };
    stable_code(code).to_owned()
}

/// The detail's `max-width` in characters (Splash.css `46ch`).
const DETAIL_COLUMNS: f32 = 46.0;

pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;
/// Opens (`true`) or closes a confirmation.
pub type Toggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The button that copies the drafts, while there are any.
pub struct Copy {
    /// Pressed a moment ago: it reads "Copied".
    pub copied: bool,
    pub on_copy: Press,
}

/// The splash: the brand, the status and detail, what the last try of its action ended with (`note`), and the actions
/// there are. It fills its parent.
pub fn splash(
    boot: &Boot,
    on_action: Option<Press>,
    note: Option<String>,
    copy: Option<Copy>,
    on_secondary: Option<Press>,
    cx: &App,
) -> AnyElement {
    let status = div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex()
                .child(line(
                    "› ",
                    text::MD,
                    dilla_desktop_ui::text::root_line_height(text::MD),
                    color::ACCENT,
                ))
                .child(line(
                    t(boot.status_key()),
                    text::MD,
                    dilla_desktop_ui::text::root_line_height(text::MD),
                    color::FG,
                )),
        )
        .children([boot.detail(), note].into_iter().flatten().map(|detail| {
            // `max-width: 46ch` at the detail's size, centred.
            let width = DETAIL_COLUMNS * f32::from(text::SM) * MONO_ADVANCE;
            div().flex().flex_col().items_center().children(
                paragraph(
                    &detail,
                    text::SM,
                    dilla_desktop_ui::text::root_line_height(text::SM),
                    color::FG_2,
                    width,
                )
                .into_iter()
                .map(IntoElement::into_any_element),
            )
        }));
    let action = boot.action_key().zip(on_action).map(|(key, on_action)| {
        crate::tracked_box(
            "boot-action",
            Button::new(ElementId::from("boot-action-button"), t(key))
                .variant(ButtonVariant::Accent)
                .on_click(move |_, window, cx| on_action(window, cx)),
        )
    });
    let copy = copy.map(|Copy { copied, on_copy }| {
        let label = match copied {
            true => "shell.code.copied",
            false => "boot.unsent.copy",
        };
        crate::tracked_box(
            "boot-copy",
            Button::new(ElementId::from("boot-copy-button"), t(label))
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| on_copy(window, cx)),
        )
    });
    let secondary = boot.secondary_key().zip(on_secondary).map(|(key, press)| {
        Button::new(ElementId::from("boot-secondary"), t(key))
            .variant(ButtonVariant::Ghost)
            .on_click(move |_, window, cx| press(window, cx))
    });
    // Splash.css:1: the splash fades in (`d-splash-in` over `--duration-slow`, `--ease-out`) when it opens, and not under
    // reduced motion (Splash.css:7).
    let page = dilla_desktop_ui::motion::splash_in(
        div()
            .size_full()
            .bg(color::BG)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_5()
            .p_6()
            .child(brand())
            .child(status)
            .children(action)
            .children(copy)
            .children(secondary),
        "boot-splash-enter",
        dilla_desktop_ui::tokens::motion::SLOW,
        cx,
    );
    tracked("boot-splash", page).into_any_element()
}

/// "Starting dilla".
pub fn loading(cx: &App) -> AnyElement {
    splash(&Boot::Loading, None, None, None, None, cx)
}

/// What the failure splash's buttons do: the action (Try again, or open the reset's confirmation), the secondary (back
/// to the sign-in), and the confirmation's own buttons.
pub struct FailureActions {
    pub on_retry: Press,
    pub on_sign_in: Press,
    /// Opens (`true`) or closes the reset's confirmation.
    pub on_confirming: Toggle,
    /// The confirmed Forget or Reset.
    pub on_reset: Press,
    /// Why a Forget or a Reset did not go through.
    pub note: Option<String>,
    /// Copies the drafts a Forget would delete, if there are any.
    pub copy: Option<Copy>,
}

/// The splash for a failed start: "dilla could not start" with Try again, the revoked device's Forget this browser, or the
/// lost store's Reset this browser, each reset behind its confirmation (open while `confirming`). `host` is the server's
/// name for a person.
pub fn fatal(
    error: &ClientError,
    host: &str,
    confirming: bool,
    viewport_width: f32,
    actions: FailureActions,
    cx: &App,
) -> AnyElement {
    let boot = failure_boot(error, host);
    let FailureActions {
        on_retry,
        on_sign_in,
        on_confirming,
        on_reset,
        note,
        copy,
    } = actions;
    let Some((title, body, confirm)) = boot.confirm_keys() else {
        return splash(&boot, Some(on_retry), note, copy, Some(on_sign_in), cx);
    };
    let open = on_confirming.clone();
    let ask: Press = Rc::new(move |window, cx| open(true, window, cx));
    // A restored server may know this device again: trying comes first, the wipe second.
    let page = match boot {
        Boot::HostRestored { .. } => splash(&boot, Some(on_retry), note, copy, Some(ask), cx),
        _ => splash(&boot, Some(ask), note, copy, None, cx),
    };
    let close = on_confirming;
    let dialog = Dialog::new("boot-confirm", t(title), t("dialog.close"))
        .open(confirming)
        .body(
            div().flex().flex_col().children(
                paragraph(
                    &tf(body, &[("host", host)]),
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_2,
                    DialogKind::Form.body_width(viewport_width),
                )
                .into_iter()
                .map(IntoElement::into_any_element),
            ),
        )
        .footer(
            Button::new(ElementId::from("boot-confirm-action"), t(confirm))
                .variant(ButtonVariant::Danger)
                .size(ButtonSize::Dialog)
                .on_click(move |_, window, cx| on_reset(window, cx)),
        )
        .on_close(move |window, cx| close(false, window, cx));
    div()
        .size_full()
        .relative()
        .child(page)
        .child(dialog)
        .into_any_element()
}

/// "Clearing this browser's data", while a Forget or a Reset wipes the instance's data.
pub fn resetting(cx: &App) -> AnyElement {
    splash(&Boot::Resetting, None, None, None, None, cx)
}

/// The wordmark, page size: the 20px tile, DILLA and the caret (`BrandMark`, `size="page"`).
fn brand() -> impl IntoElement {
    let tile = div()
        .flex_none()
        .size_5()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .bg(color::BRAND)
        .child(
            line("D", text::UI, line_height(text::UI, 1.0), color::BRAND_INK)
                .weight(font::WEIGHT_DISPLAY),
        );
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(tile)
        .child(
            line(
                "DILLA",
                text::XS,
                dilla_desktop_ui::text::root_line_height(text::XS),
                color::FG,
            )
            .weight(font::WEIGHT_DISPLAY)
            .tracking(LABEL_TRACKING_WIDE),
        )
        .child(div().flex_none().w_1p5().h_3().bg(color::BRAND))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fatal_code_is_stable_and_never_the_errors_text() {
        let path_error =
            ClientError::Store("/home/ada/.local/share/dilla: permission denied".into());
        assert_eq!(fatal_code(&path_error), "E_STORE");
        assert_eq!(
            fatal_code(&ClientError::Network(
                "https://secret.example refused".into()
            )),
            "E_NETWORK"
        );
        assert_eq!(
            fatal_code(&ClientError::Sync("E_COMMIT_REQUIRED".into())),
            "E_COMMIT_REQUIRED"
        );
        assert_eq!(
            fatal_code(&ClientError::Sync("some detail text".into())),
            "E_UNKNOWN"
        );
    }

    #[test]
    fn failed_starts_are_sorted_like_the_webs_boot() {
        use StartFailure::*;
        let sync = |c: &str| ClientError::Sync(c.into());
        assert_eq!(classify(&ClientError::Revoked), Revoked);
        assert_eq!(classify(&ClientError::ServerRestored), HostRestored);
        assert_eq!(
            fatal_code(&ClientError::ServerRestored),
            dilla_client::state::AccountFailure::ServerRestored.code()
        );
        assert_eq!(classify(&ClientError::FactorRequired), SignIn);
        assert_eq!(classify(&ClientError::NoIdentity), SignIn);
        // A code can be any answer's: it is no verdict about this device.
        for code in ["E_SESSION_SCOPE", "E_DEVICE_UNLISTED", "E_DEVICE_REVOKED"] {
            assert_eq!(classify(&sync(code)), Fatal, "{code}");
        }
        assert_eq!(
            classify(&ClientError::Store(
                "the database key is missing from the keychain".into()
            )),
            StoreLost
        );
        assert_eq!(classify(&ClientError::Store("disk full".into())), Fatal);
        assert_eq!(classify(&sync("E_STORE_NEWER")), StoreNewer);
        assert_eq!(classify(&sync("E_COMMIT_REQUIRED")), Fatal);
        assert_eq!(classify(&ClientError::Network("x".into())), Fatal);
        assert!(matches!(
            failure_boot(&sync("E_STORE_NEWER"), "h"),
            Boot::StoreNewer { .. }
        ));
    }

    #[test]
    fn the_failure_splashes_have_their_words_and_a_way_out() {
        let fatal = Boot::Fatal { code: "E_X".into() };
        assert_eq!(fatal.secondary_key(), Some("mobile.switchInstance"));
        let newer = Boot::StoreNewer {
            found: 9,
            supported: 7,
        };
        assert!(newer.detail().unwrap().contains("data version 9"));
        assert_eq!(newer.secondary_key(), None);
        for key in [
            newer.status_key(),
            newer.action_key().unwrap(),
            "mobile.switchInstance",
        ] {
            assert!(crate::strings::try_t(key).is_some(), "{key}");
        }
    }

    /// Boot.tsx: the revoked and store-lost splashes say what happened and offer their reset, each behind its
    /// confirmation; neither offers Try again, and every word is the web's.
    #[test]
    fn the_reset_splashes_explain_and_ask_first() {
        for (boot, action) in [
            (Boot::Revoked, "boot.revoked.action"),
            (Boot::StoreLost, "boot.storeLost.action"),
        ] {
            assert!(boot.detail().is_some());
            assert_eq!(boot.action_key(), Some(action));
            assert_eq!(boot.secondary_key(), None);
            let (title, body, confirm) = boot.confirm_keys().unwrap();
            for key in [boot.status_key(), action, title, body, confirm] {
                assert!(crate::strings::try_t(key).is_some(), "{key}");
            }
        }
        assert_eq!(Boot::Resetting.action_key(), None);
        assert_eq!(Boot::Resetting.detail(), None);
        assert_eq!(Boot::Fatal { code: "E_X".into() }.confirm_keys(), None);
    }

    /// Nobody may have removed the device, and the device may hold the only copy of its messages: the splash says neither
    /// more nor less, and the wipe is the second button, behind its confirmation.
    #[test]
    fn a_restored_server_is_never_worded_as_a_removal() {
        let boot = failure_boot(&ClientError::ServerRestored, "dilla.example");
        let words = format!("{} {}", t(boot.status_key()), boot.detail().unwrap());
        assert!(words.contains("dilla.example was restored from an older backup"));
        assert!(words.contains("That does not mean that somebody removed it."));
        assert!(words.contains("sign in with your password and your recovery key"));
        assert!(!words.contains("signed out") && !words.contains("no longer accepts"));
        assert_eq!(boot.action_key(), Some("boot.hostRestored.action"));
        assert_eq!(boot.secondary_key(), Some("boot.revoked.action"));
        assert_eq!(boot.confirm_keys(), Boot::Revoked.confirm_keys());
        // Nor does the other one say who refused the device.
        let revoked = Boot::Revoked.detail().unwrap();
        assert!(revoked.starts_with("The server no longer accepts this device."));
    }

    /// The words say what happened and no more: not who did it, and no way to sign in again.
    #[test]
    fn a_deleted_account_is_told_so_and_offered_no_way_back() {
        let mut s = state_of(AccountPhase::Revoked, None);
        s.account.username = "ada".into();
        s.account.ended = Some(Ended::Refused);
        assert!(matches!(ended(&s), Some(ClientError::Revoked)));
        s.account.ended = Some(Ended::Deleted);
        let error = ended(&s).unwrap();
        assert_eq!(classify(&error), StartFailure::AccountDeleted);
        assert_eq!(fatal_code(&error), "E_ACCOUNT_DELETED");
        let boot = failure_boot(&error, "dilla.example");
        assert_eq!(t(boot.status_key()), "This account was deleted");
        assert_eq!(
            boot.detail().unwrap(),
            "The account ada on dilla.example was deleted. It cannot be brought back, and nobody can sign in to it. To \
             clear Dilla’s data for this host from this device, forget this device."
        );
        assert_eq!(boot.action_key(), Some("boot.revoked.action"));
        assert_eq!(boot.secondary_key(), None);
        let body = |b: &Boot| tf(b.confirm_keys().unwrap().1, &[("host", "dilla.example")]);
        assert_eq!(
            body(&boot),
            "This deletes Dilla’s data for dilla.example from this device."
        );
        // Nobody who was refused without a reason is promised that the account is there.
        assert!(body(&Boot::Revoked).contains("If your account still exists, you can use it here"));
    }

    fn state_of(phase: AccountPhase, failure: Option<AccountFailure>) -> AppState {
        let mut s = AppState::default();
        s.account.phase = phase;
        s.account.failure = failure;
        s
    }

    /// The splash of a client that ends while it runs is the one its next start shows.
    #[test]
    fn a_running_client_ends_like_a_failed_start() {
        let boot = |phase, failure| {
            ended(&state_of(phase, failure)).map(|e| failure_boot(&e, "dilla.example"))
        };
        assert_eq!(boot(AccountPhase::Revoked, None), Some(Boot::Revoked));
        let host = "dilla.example".to_owned();
        assert_eq!(
            boot(AccountPhase::Failed, Some(AccountFailure::ServerRestored)),
            Some(Boot::HostRestored { host })
        );
        for cause in [AccountFailure::Broken, AccountFailure::OtherHost] {
            let code = cause.code().to_owned();
            assert_eq!(
                boot(AccountPhase::Failed, Some(cause)),
                Some(Boot::Fatal { code })
            );
        }
        assert!(matches!(
            boot(AccountPhase::Failed, None),
            Some(Boot::Fatal { .. })
        ));
        for phase in [
            AccountPhase::Ready,
            AccountPhase::Loading,
            AccountPhase::VersionRefused {
                upgrade: true,
                instance: false,
            },
            AccountPhase::FactorSetup,
        ] {
            assert_eq!(boot(phase, None), None, "{phase:?}");
        }
    }

    /// The server refuses a device that signs itself out too, often before its answer to the sign-out is here.
    #[test]
    fn a_sign_out_made_here_is_not_a_removal() {
        let mut s = state_of(AccountPhase::Revoked, None);
        s.profile.signing_out = true;
        assert!(ended(&s).is_none());
        s.profile.signing_out = false;
        s.profile.signed_out = true;
        assert!(ended(&s).is_none());
        // Shown all the same when there is unsent text to keep, and then with what the host said.
        assert!(matches!(refused(&s), ClientError::Revoked));
        s.account.ended = Some(Ended::Deleted);
        assert!(matches!(refused(&s), ClientError::AccountDeleted { .. }));
        s.account.ended = None;
        s.profile.signed_out = false;
        assert!(ended(&s).is_some(), "the sign-out did not go through");
    }

    #[test]
    fn unsent_text_joins_every_kept_draft() {
        let kept = |texts: &[(&str, &str)]| {
            let texts = texts.iter().map(|(k, t)| (k.to_string(), t.to_string()));
            unsent_text(texts.collect(), &[])
        };
        assert_eq!(kept(&[]), None);
        assert_eq!(
            kept(&[("drafts.11", "  \n")]),
            None,
            "nothing worth a button"
        );
        assert_eq!(
            kept(&[
                ("theme", "dark"),
                ("threads.draft.00", "to a thread"),
                ("drafts.22", "to a channel\nin two lines"),
            ])
            .as_deref(),
            Some("to a channel\nin two lines\n\nto a thread")
        );
    }

    /// A message that the instance has not stored is the person's only copy, wherever it was written: it stands before the
    /// draft of its channel or thread, oldest first, with names for its tokens. What others wrote, what is stored and what
    /// was deleted is not unsent.
    #[test]
    fn unsent_text_holds_the_messages_that_wait() {
        use TimelineItemState::{CannotRead, Deleted, Failed, Ok, Pending};
        use dilla_client::state::UserId;
        use dilla_client::state::messages::Timeline;
        use dilla_client::state::threads::ThreadData;
        let item = |state, own, n: u8, body: &str| TimelineItem {
            key: format!("o{n}"),
            state,
            reason: String::new(),
            sender_user: Some(UserId([1; 16])),
            sender_device: None,
            own,
            bot: false,
            ts: 7,
            body: body.into(),
            msg_id: Some(MessageId([n; 16])),
            seq: None,
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
            provenance: Default::default(),
            previews: Vec::new(),
        };
        let (channel, dm, root) = (
            ChannelId([0x11; 16]),
            ChannelId([0x22; 16]),
            MessageId([0x33; 16]),
        );
        let mut s = AppState::default();
        let timeline = |channel_id, items| Timeline {
            channel_id,
            group: Default::default(),
            items,
            has_earlier: false,
        };
        let nobody = "ab".repeat(16);
        let items = vec![
            item(Ok, true, 1, "stored"),
            item(Pending, true, 2, "z first"),
            item(Failed, true, 3, "a second"),
            item(Pending, false, 4, "not mine"),
            item(Deleted, true, 5, ""),
            item(CannotRead, true, 6, ""),
            item(Pending, true, 7, " "),
            item(Pending, true, 8, "in the thread"),
        ];
        s.timelines.insert(channel, timeline(channel, items));
        let to_somebody = format!("hi <@{nobody}> ||secret||");
        let items = vec![item(Pending, true, 9, &to_somebody)];
        s.timelines.insert(dm, timeline(dm, items));
        let thread = ThreadData {
            channel,
            root: None,
            replies: vec![item(Pending, true, 8, "in the thread")],
            has_earlier: false,
            count: 1,
        };
        s.threads.threads.insert(root, thread);

        let mut kept = vec![
            (format!("drafts.{}", channel.hex()), "a draft".to_owned()),
            (
                format!("threads.draft.{}", root.hex()),
                "a reply's draft".to_owned(),
            ),
        ];
        for (id, text) in [("0b", "still on its way"), ("0a", "on its way")] {
            let key = format!("{}{}.{id}", sending::PREFIX, channel.hex());
            kept.push((key, text.to_owned()));
        }
        let text = unsent_text(kept, &unsent_messages(&s)).unwrap();
        let told: Vec<&str> = text.split("\n\n").collect();
        let direct = told[5];
        assert!(
            direct.starts_with("hi @") && direct.ends_with(" ||secret||"),
            "{direct}"
        );
        assert!(!text.contains(&nobody), "never an id");
        let rest = [&told[..5], &told[6..]].concat();
        assert_eq!(
            rest,
            [
                "z first",
                "a second",
                "on its way",
                "still on its way",
                "a draft",
                "in the thread",
                "a reply's draft"
            ]
        );
        assert!(unsent_messages(&AppState::default()).is_empty());
    }

    #[test]
    fn loading_has_no_detail_or_action_and_fatal_names_its_code() {
        assert_eq!(Boot::Loading.detail(), None);
        assert_eq!(Boot::Loading.action_key(), None);
        let fatal = Boot::Fatal {
            code: "E_NETWORK".into(),
        };
        assert_eq!(
            fatal.detail().as_deref(),
            Some("Error E_NETWORK. Reload to try again, or switch to another instance.")
        );
        assert_eq!(fatal.action_key(), Some("boot.error.action"));
        for key in [Boot::Loading.status_key(), fatal.status_key()] {
            assert!(crate::strings::try_t(key).is_some());
        }
    }
}
