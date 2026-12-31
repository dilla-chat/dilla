//! This area's entries of the message toolbar and context menu (`slots::message_actions`): edit, pin or unpin, delete,
//! remove for everyone. Edit and delete are the own message's; pin is offered to a reader whose channel bits (the one
//! resolver, `roles::viewer_channel_bits`) hold `pin_messages`, or while the bits are not known yet (MessageItem.tsx:
//! `p.bits == null || bits & PERM.pinMessages`); remove for everyone is another person's message, for a reader whose known
//! bits over it (`moderation::bits_over_message`: the channel's, and a rank above the author) hold `manage_messages`
//! (`moderation::may_remove_for_everyone`).

use std::rc::Rc;

use dilla_client::Area;
use dilla_client::features::moderation::may_remove_for_everyone;
use dilla_client::features::sending::Held;
use dilla_client::state::{TimelineItem, TimelineItemState, UserId};
use gpui::SharedString;

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::action_menu::MenuItem;
use dilla_desktop_ui::components::toast::{self, ToastAction, ToastKind};

use super::ui;
use crate::slots::MessageAction;
use crate::strings::{t, tf};

/// The code of a failed client command, `None` for success: the client's own refusal code (`Sync`), and per variant
/// `E_NETWORK` (`Network`), `E_STOPPED` (`Stopped`, or the client went away before it answered), `E_REVOKED`, `E_ACCOUNT_DELETED`,
/// `E_FACTOR_REQUIRED`, `E_NO_IDENTITY`, `E_UNKNOWN_CHANNEL`, `E_STORE` and `E_RUNTIME`, so a local failure never reads as
/// an unreachable server (the one mapping of Shell.tsx's `report`, shared by the load-earlier read and every command that
/// tells its person it failed).
pub fn failure_code<T, E>(r: &Result<Result<T, dilla_client::ClientError>, E>) -> Option<String> {
    match r {
        Ok(Ok(_)) => None,
        Ok(Err(dilla_client::ClientError::Sync(code))) => Some(code.clone()),
        Ok(Err(dilla_client::ClientError::Network(_))) => Some("E_NETWORK".to_owned()),
        Ok(Err(dilla_client::ClientError::Stopped)) => Some("E_STOPPED".to_owned()),
        Ok(Err(dilla_client::ClientError::Revoked)) => Some("E_REVOKED".to_owned()),
        Ok(Err(dilla_client::ClientError::AccountDeleted { .. })) => {
            Some("E_ACCOUNT_DELETED".to_owned())
        }
        Ok(Err(dilla_client::ClientError::ServerRestored)) => Some("E_SERVER_RESTORED".to_owned()),
        Ok(Err(dilla_client::ClientError::FactorRequired)) => Some("E_FACTOR_REQUIRED".to_owned()),
        Ok(Err(dilla_client::ClientError::NoIdentity)) => Some("E_NO_IDENTITY".to_owned()),
        Ok(Err(dilla_client::ClientError::UnknownChannel)) => Some("E_UNKNOWN_CHANNEL".to_owned()),
        Ok(Err(dilla_client::ClientError::Store(_))) => Some("E_STORE".to_owned()),
        Ok(Err(dilla_client::ClientError::Runtime(_))) => Some("E_RUNTIME".to_owned()),
        Err(_) => Some("E_STOPPED".to_owned()),
    }
}

/// Awaits a command's answer and tells `window` when it failed (`report_failure`): the one wiring of "a user action that
/// fails says so".
pub fn report_when_done<T: 'static, E: 'static>(
    window: gpui::WindowId,
    answered: impl std::future::Future<Output = Result<Result<T, dilla_client::ClientError>, E>>
    + 'static,
    cx: &mut gpui::App,
) {
    cx.spawn(async move |cx| {
        let code = failure_code(&answered.await);
        cx.update(|cx| report_failure(window, code, cx));
    })
    .detach();
}

/// What the person is told of a message that was refused before the outbox had it.
pub struct Refused {
    pub held: Held,
    /// Whether files went with it.
    pub files: bool,
    /// Whose message field has the text again (`#general`).
    pub place: gpui::SharedString,
}

/// Where the text of a refused message is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextIs {
    /// There was none, or its client ended and the next start has it.
    Unsaid,
    /// In the channel's message field.
    Back,
    /// In no field: the channel is not there any more.
    Nowhere,
}

/// `why` a message to `place` was not sent, then where its text is, then that its files are gone.
fn said(why: String, place: &str, text: TextIs, files: bool) -> String {
    let text = match text {
        TextIs::Unsaid => None,
        TextIs::Back => Some("shell.send.textBack"),
        TextIs::Nowhere => Some("shell.send.placeGone"),
    };
    let mut all = why;
    if let Some(text) = text {
        all = format!("{all} {}", tf(text, &[("place", place)]));
    }
    if files {
        all = format!("{all} {}", t("shell.send.filesGone"));
    }
    all
}

/// [`report_when_done`] for a message. A channel whose messages cannot be shown refuses the send with the same code: then it
/// says that nothing was sent and that sending again does not help.
pub fn report_send<T: 'static, E: 'static>(
    window: gpui::WindowId,
    client: &std::rc::Rc<dilla_client::Client>,
    refused: Refused,
    answered: impl std::future::Future<Output = Result<Result<T, dilla_client::ClientError>, E>>
    + 'static,
    cx: &mut gpui::App,
) {
    let client = std::rc::Rc::downgrade(client);
    cx.spawn(async move |cx| {
        let Some(code) = failure_code(&answered.await) else {
            return;
        };
        let channel = refused.held.channel();
        let (why, there) = client.upgrade().map_or((None, false), |c| {
            let states = c.state();
            let state = states.borrow();
            let why = state.messages.unavailable.get(&channel).cloned();
            (why, state.channel(channel).is_some())
        });
        let is = match (refused.held.comes_back(), there) {
            (false, _) => TextIs::Unsaid,
            (true, true) => TextIs::Back,
            (true, false) => TextIs::Nowhere,
        };
        let why = send_failure_text(&code, why.as_ref());
        let text = said(why, &refused.place, is, refused.files);
        cx.update(|cx| {
            if is == TextIs::Unsaid {
                return toast::show_error_toast_in(Some(window), text, cx);
            }
            // Also while the channel is there: it may be gone a moment later, and its field with it.
            let action = ToastAction {
                id: "refused-send-copy".into(),
                label: t("boot.unsent.copy").into(),
                on_press: Rc::new(move |_, cx| {
                    let unsent = refused.held.unsent();
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(unsent));
                }),
            };
            toast::show_toast_with_action_in(Some(window), text, ToastKind::Error, action, cx);
        });
    })
    .detach();
}

/// What a refused send says, `why` being the reason its channel cannot be shown, if it cannot.
fn send_failure_text(
    code: &str,
    why: Option<&dilla_client::state::messages::TimelineUnavailable>,
) -> String {
    if why.is_some_and(|w| w.code() == code) {
        t("shell.banner.channelUnavailable").to_owned()
    } else {
        failure_text(code)
    }
}

/// What a failed command says: the unreachable-server copy for `E_NETWORK` (the request could not be sent, or the
/// network failed), "try again in a moment" for `E_UNAVAILABLE` (the instance could not do it now, as a server mute or a
/// move while the call's room cannot be listed; the socket has already sent it again a few times. The words claim nothing
/// about what changed: the same request may still be running there), else the command error with the refusal's `code`.
/// One text for the toast and for a dialog's inline refusal.
pub fn failure_text(code: &str) -> String {
    if code == "E_NETWORK" {
        t("shell.banner.unreachable").to_owned()
    } else if code == "E_UNAVAILABLE" {
        t("shell.banner.unavailable").to_owned()
    } else {
        tf("shell.banner.commandError", &[("code", code)])
    }
}

/// What a moderator is told when the core takes no further removal (`E_CORE_LIMIT`: 32 have no answer yet), so that nothing
/// was sent: the removal dialog and `/delete`. The core refuses no warning for that.
pub(crate) fn too_many_removals(code: &str) -> Option<&'static str> {
    (code == "E_CORE_LIMIT").then(|| t("mod.error.waiting"))
}

/// A failed command (`failure_code` said `Some`) is its `failure_text` toast in `window`; `None` shows nothing.
pub fn report_failure(window: gpui::WindowId, code: Option<String>, cx: &mut gpui::App) {
    if let Some(code) = code {
        dilla_desktop_ui::components::toast::show_error_toast_in(
            Some(window),
            failure_text(&code),
            cx,
        );
    }
}

/// The id of the "copy text" action (`message-action-copy-text-<n>`, `menu-item-copy-text`).
pub const COPY_TEXT: &str = "copy-text";

/// Copies `item`'s whole body as the log shows it (`timeline::item_copy_text`, `body::copy_text`) and announces "Copied"
/// (`selection::copy_and_announce`: no toast, no primary selection). An empty copy does nothing.
fn copy_text(
    ctx: &crate::slots::SlotCx,
    item: &TimelineItem,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let revealed = crate::screens::timeline::log_revealed(&item.key, cx);
    if let Some(text) = crate::screens::timeline::item_copy_text(ctx, item, revealed) {
        super::selection::copy_and_announce(text, window, cx);
    }
}

/// The id of the "mark unread" action (`message-action-mark-unread-<n>`).
pub const MARK_UNREAD: &str = "mark-unread";

/// The `pin_messages` bit of a channel's permission bits (internal/server/permissions.go, `roles::perm::PIN_MESSAGES`).
const PIN_MESSAGES: u64 = dilla_client::features::roles::perm::PIN_MESSAGES as u64;

/// The actions of `item` for a reader with the permission `bits` over it (`moderation::bits_over_message`; `None`: not
/// resolved yet). The author, `viewer` from any of their devices, edits and deletes it. `copyable` is the caller's fact that
/// the row has text to copy (not a collapsed row, the gap marker or an empty body): then **Copy text** is the first entry.
pub fn message_actions(
    item: &TimelineItem,
    viewer: Option<UserId>,
    bits: Option<u64>,
    copyable: bool,
) -> Vec<MessageAction> {
    let (Some(msg), Some(seq)) = (item.msg_id, item.seq) else {
        return Vec::new();
    };
    if item.state != TimelineItemState::Ok {
        return Vec::new();
    }
    let mine = item.mine(viewer);
    let mut out = Vec::new();
    if copyable {
        let item = item.clone();
        out.push(MessageAction {
            id: SharedString::from(COPY_TEXT),
            label: "messages.menu.copyText",
            icon: IconName::Copy,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| copy_text(ctx, &item, window, cx)),
        });
    }
    if mine {
        let item = item.clone();
        out.push(MessageAction {
            id: SharedString::from("edit"),
            label: "shell.message.edit",
            icon: IconName::Pencil,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| {
                if let Some(h) = ui::handle(window, cx) {
                    h.update(cx, |ui, cx| ui.begin_edit(ctx, &item, window, cx));
                }
            }),
        });
    }
    let pinned = item.pinned;
    // Pin and unpin need the channel's pin_messages bit (Task 28: hidden from a reader without it, as the web does).
    let may_pin = bits.is_none_or(|b| b & PIN_MESSAGES != 0);
    if may_pin {
        out.push(MessageAction {
            id: SharedString::from("pin"),
            label: if pinned {
                "shell.message.unpin"
            } else {
                "shell.message.pin"
            },
            icon: IconName::Pin,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| {
                if let (Some(client), Some(channel)) = (&ctx.client, ctx.channel) {
                    let done = client.messages().pin(channel, msg, !pinned);
                    let id = window.window_handle().window_id();
                    report_when_done(id, done, cx);
                }
            }),
        });
    }
    if mine {
        out.push(MessageAction {
            id: SharedString::from("delete"),
            label: "shell.message.delete",
            icon: IconName::Trash2,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| {
                if let (Some(channel), Some(h)) = (ctx.channel, ui::handle(window, cx)) {
                    h.update(cx, |ui, cx| ui.ask_delete(channel, msg, cx));
                }
            }),
        });
    }
    // Task 28 wave 2 (lane A): another person's message is removed for everyone by a reader whose channel bits are known
    // and hold manage_messages (MessageItem.tsx), with a reason, a signed proof and its evidence (`moderation`).
    if may_remove_for_everyone(mine, item.seq.is_some(), bits) {
        let item = item.clone();
        out.push(MessageAction {
            id: SharedString::from(MODERATE_REMOVE),
            label: "shell.message.moderateRemove",
            icon: IconName::Trash2,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| {
                let row = row_of(&item, window, cx);
                ask_moderate_remove(ctx, &item, row, window, cx);
            }),
        });
    }
    // Mark unread, last in the menu: the channel's read marker goes to just before this message (own messages included), and the channel is
    // not read again until focus moves away. Offered on every readable stored message.
    out.push(MessageAction {
        id: SharedString::from(MARK_UNREAD),
        label: "shell.message.markUnread",
        icon: IconName::Eye,
        area: Area::Messages,
        run: Rc::new(move |ctx, window, cx| {
            if let (Some(client), Some(channel)) = (&ctx.client, ctx.channel) {
                let done = client.mark_unread(channel, seq);
                let id = window.window_handle().window_id();
                report_when_done(id, done, cx);
            }
        }),
    });
    out
}

/// Remove for everyone on `item` of `ctx`'s channel (the channel's log, or the thread pane's): the messages area's
/// dialog opens. `back` is the message's row, which gets the focus when it closes.
pub fn ask_moderate_remove(
    ctx: &crate::slots::SlotCx,
    item: &TimelineItem,
    back: Option<gpui::FocusHandle>,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let Some(h) = ui::handle(window, cx) else {
        return;
    };
    h.update(cx, |ui, cx| ui.ask_moderate(ctx, item, back, window, cx));
}

/// The moderated removal's action id (a danger entry of the menu, as delete is).
pub const MODERATE_REMOVE: &str = "moderateRemove";
/// The id of "report", which is under a rule and not red: it does nothing to the message.
pub const REPORT: &str = "report";

/// The menu's entry for the action `id`, in the row's menu and in the toolbar's.
pub fn menu_item(id: &str, label: &str) -> MenuItem {
    let item = MenuItem::new(id.to_owned(), t(label));
    match id {
        "delete" | MODERATE_REMOVE => item.danger(),
        REPORT => item.sep(),
        _ => item,
    }
}

/// The row of `item` in the log. The toolbar's button goes when its menu closes, so a dialog gives the focus to this.
fn row_of(item: &TimelineItem, window: &gpui::Window, cx: &gpui::App) -> Option<gpui::FocusHandle> {
    ui::handle(window, cx)?
        .read(cx)
        .row_focus
        .get(&item.key)
        .cloned()
}

/// Report, the last entry of all ([`crate::slots::message_actions`]), where the message can be reported.
pub fn report_action(item: &TimelineItem, ctx: &crate::slots::SlotCx) -> Option<MessageAction> {
    super::report::may_report(item, ctx).then(|| {
        let item = item.clone();
        MessageAction {
            id: SharedString::from(REPORT),
            label: "report.menu",
            icon: IconName::Flag,
            area: Area::Messages,
            run: Rc::new(move |ctx, window, cx| {
                let row = row_of(&item, window, cx);
                super::report::ask_report(ctx, &item, row, window, cx);
            }),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{DeviceId, MessageId};

    fn item(own: bool, pinned: bool, state: TimelineItemState) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "k".into(),
            state,
            reason: String::new(),
            sender_user: Some(UserId([1; 16])),
            sender_device: Some(DeviceId([1; 16])),
            own,
            bot: false,
            ts: 1,
            body: "hi".into(),
            msg_id: Some(MessageId([2; 16])),
            seq: Some(1),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    #[test]
    fn failure_code_maps_like_load_earlier() {
        use dilla_client::ClientError;
        type Canceled = ();
        let ok: Result<Result<(), ClientError>, Canceled> = Ok(Ok(()));
        assert_eq!(failure_code(&ok), None);
        let sync: Result<Result<(), ClientError>, Canceled> =
            Ok(Err(ClientError::Sync("E_FORBIDDEN".into())));
        assert_eq!(failure_code(&sync), Some("E_FORBIDDEN".to_owned()));
        let other: Result<Result<(), ClientError>, Canceled> = Ok(Err(ClientError::Revoked));
        assert_eq!(failure_code(&other), Some("E_REVOKED".to_owned()));
        let net: Result<Result<(), ClientError>, Canceled> =
            Ok(Err(ClientError::Network("down".into())));
        assert_eq!(failure_code(&net), Some("E_NETWORK".to_owned()));
        let store: Result<Result<(), ClientError>, Canceled> =
            Ok(Err(ClientError::Store("disk".into())));
        assert_ne!(
            failure_text(&failure_code(&store).unwrap()),
            failure_text("E_NETWORK"),
            "a local failure never reads as an unreachable server"
        );
        let gone: Result<Result<(), ClientError>, Canceled> = Err(());
        assert_eq!(failure_code(&gone), Some("E_STOPPED".to_owned()));
    }

    #[test]
    fn failure_text_names_an_unreachable_server() {
        assert_eq!(
            failure_text("E_NETWORK"),
            "Couldn’t reach the server. Try again."
        );
        assert_eq!(
            failure_text("E_UNAVAILABLE"),
            "The server can’t do this right now. Try again in a moment."
        );
        assert_eq!(
            failure_text("E_FORBIDDEN"),
            tf("shell.banner.commandError", &[("code", "E_FORBIDDEN")])
        );
    }

    #[test]
    fn a_send_to_a_channel_that_cannot_be_shown_says_so() {
        use dilla_client::state::messages::TimelineUnavailable;
        let said = t("shell.banner.channelUnavailable");
        for why in [
            TimelineUnavailable::FeedRefused {
                status: 403,
                code: "E_FORBIDDEN".into(),
            },
            TimelineUnavailable::FeedInvalid {
                code: "E_CORE_INPUT".into(),
            },
        ] {
            assert_eq!(send_failure_text(why.code(), Some(&why)), said);
            // The network failed instead, and trying again may help.
            assert_eq!(
                send_failure_text("E_NETWORK", Some(&why)),
                t("shell.banner.unreachable")
            );
            assert_eq!(
                send_failure_text(why.code(), None),
                failure_text(why.code())
            );
        }
        assert!(!said.contains("Try again"));
    }

    #[test]
    fn a_refused_message_says_where_its_text_is() {
        let why = || "Why.".to_owned();
        let back = tf("shell.send.textBack", &[("place", "#general")]);
        let gone = t("shell.send.filesGone");
        let nowhere = tf("shell.send.placeGone", &[("place", "#general")]);
        let said = |text, files| said(why(), "#general", text, files);
        assert_eq!(said(TextIs::Back, false), format!("Why. {back}"));
        assert_eq!(said(TextIs::Back, true), format!("Why. {back} {gone}"));
        assert_eq!(said(TextIs::Nowhere, false), format!("Why. {nowhere}"));
        assert_eq!(said(TextIs::Unsaid, true), format!("Why. {gone}"));
        assert_eq!(said(TextIs::Unsaid, false), "Why.");
    }

    #[gpui::test]
    fn report_failure_toasts_in_its_window(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, _| gpui::Empty);
        let id = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| report_failure(id, None, cx));
        assert_eq!(
            vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx)),
            None
        );
        vcx.update(|_, cx| report_failure(id, Some("E_FORBIDDEN".into()), cx));
        let shown = vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx));
        assert_eq!(
            shown.as_deref(),
            Some(tf("shell.banner.commandError", &[("code", "E_FORBIDDEN")]).as_str())
        );
    }

    /// A send (text, reply or files) refused before the outbox took it answers `Err(MessageId)`'s error: the toast, not
    /// silence (the shell's send hands its answer to `report_when_done`).
    #[gpui::test]
    fn a_send_refused_before_the_outbox_toasts(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, _| gpui::Empty);
        let id = vcx.update(|window, _| window.window_handle().window_id());
        let answered = async {
            Ok::<Result<MessageId, dilla_client::ClientError>, ()>(Err(
                dilla_client::ClientError::Sync("E_ATTACHMENT_COUNT".into()),
            ))
        };
        vcx.update(|_, cx| report_when_done(id, answered, cx));
        vcx.run_until_parked();
        let shown = vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx));
        assert_eq!(
            shown.as_deref(),
            Some(
                tf(
                    "shell.banner.commandError",
                    &[("code", "E_ATTACHMENT_COUNT")]
                )
                .as_str()
            )
        );
        let sent: Result<Result<MessageId, dilla_client::ClientError>, ()> =
            Ok(Ok(MessageId([1; 16])));
        assert_eq!(failure_code(&sent), None);
    }

    /// The entries of a row the caller did not mark copyable (the older tests' view).
    fn message_actions(item: &TimelineItem, bits: Option<u64>) -> Vec<MessageAction> {
        super::message_actions(item, None, bits, false)
    }

    #[test]
    fn copy_text_is_the_first_action_of_a_readable_message() {
        for own in [false, true] {
            let a =
                super::message_actions(&item(own, false, TimelineItemState::Ok), None, None, true);
            assert_eq!(a[0].id, COPY_TEXT);
            assert_eq!(a[0].label, "messages.menu.copyText");
            assert_eq!(a[0].icon, IconName::Copy);
            assert_eq!(a[0].area, Area::Messages);
        }
    }

    #[test]
    fn a_collapsed_or_gap_row_offers_no_copy_text() {
        // The caller (`slots::message_actions`) says `copyable: false` for a gap or an empty body; none is offered then.
        let a = message_actions(&item(false, false, TimelineItemState::Ok), None);
        assert!(a.iter().all(|a| a.id != COPY_TEXT));
        // An unreadable or unstored message offers nothing at all, copyable or not.
        let pending = item(false, false, TimelineItemState::Pending);
        assert!(super::message_actions(&pending, None, None, true).is_empty());
        // The caller's own rule: an empty body is not copyable.
        let mut empty = item(false, false, TimelineItemState::Ok);
        empty.body.clear();
        let offered = crate::slots::message_actions(&empty, &Default::default());
        assert!(offered.iter().all(|a| a.id != COPY_TEXT));
    }

    fn ids(item: &TimelineItem) -> Vec<String> {
        message_actions(item, None)
            .iter()
            .map(|a| a.id.to_string())
            .collect()
    }

    #[test]
    fn an_own_message_can_be_edited_pinned_and_deleted() {
        assert_eq!(
            ids(&item(true, false, TimelineItemState::Ok)),
            ["edit", "pin", "delete", MARK_UNREAD]
        );
    }

    /// Moderation Task 5: the author's message sent from another of their devices is edited and deleted from this one, in
    /// the log and in the thread pane, and never removed "for everyone" as someone else's. Another person's and a Bot's
    /// are neither.
    #[test]
    fn my_message_from_another_device_can_be_edited_and_deleted() {
        use dilla_client::state::{
            AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId,
        };
        let me = UserId([1; 16]);
        let community = CommunityId([5; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        // The owner: every bit is held, so "remove for everyone" is only withheld because the message is theirs.
        s.communities.push(Community {
            id: community,
            name: String::new(),
            owner: me,
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: ChannelId([6; 16]),
            community_id: community,
            kind: 0,
            mode: 0,
            name: String::new(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        });
        let ctx = crate::slots::SlotCx {
            state: std::sync::Arc::new(s),
            channel: Some(ChannelId([6; 16])),
            ..Default::default()
        };
        let offered = |item: &TimelineItem| {
            let log: Vec<String> = crate::slots::message_actions(item, &ctx)
                .iter()
                .map(|a| a.id.to_string())
                .collect();
            let pane: Vec<String> = crate::screens::threads::pane_entries(item, &ctx, None)
                .iter()
                .map(|e| e.item.id.to_string())
                .collect();
            [log, pane]
                .map(|ids| ["edit", "delete", MODERATE_REMOVE].map(|a| ids.iter().any(|i| i == a)))
        };
        let from_phone = item(false, false, TimelineItemState::Ok);
        assert_eq!(offered(&from_phone), [[true, true, false]; 2]);
        let mut theirs = from_phone.clone();
        theirs.sender_user = Some(UserId([2; 16]));
        assert_eq!(offered(&theirs), [[false, false, true]; 2]);
        theirs.bot = true;
        assert_eq!(offered(&theirs), [[false, false, true]; 2], "a Bot's");
    }

    #[test]
    fn someone_elses_message_can_only_be_pinned() {
        assert_eq!(
            ids(&item(false, false, TimelineItemState::Ok)),
            ["pin", MARK_UNREAD]
        );
    }

    /// "Mark unread" is on every readable stored message, own included, whatever the reader's bits; one that is pending,
    /// deleted or not stored yet has none.
    #[test]
    fn mark_unread_is_offered_on_every_readable_message() {
        for own in [true, false] {
            for bits in [None, Some(1 | (1 << 1))] {
                let a = message_actions(&item(own, false, TimelineItemState::Ok), bits);
                let mark = a.iter().find(|a| a.id == MARK_UNREAD).expect("offered");
                assert_eq!(mark.label, "shell.message.markUnread");
            }
        }
        for state in [
            TimelineItemState::Pending,
            TimelineItemState::Failed,
            TimelineItemState::Deleted,
        ] {
            assert!(ids(&item(true, false, state)).is_empty());
        }
    }

    #[test]
    fn a_pinned_message_offers_unpin() {
        let a = message_actions(&item(false, true, TimelineItemState::Ok), None);
        assert_eq!(a[0].label, "shell.message.unpin");
    }

    #[test]
    fn a_message_that_is_not_readable_or_not_stored_has_no_actions() {
        assert!(ids(&item(true, false, TimelineItemState::Pending)).is_empty());
        assert!(ids(&item(true, false, TimelineItemState::Deleted)).is_empty());
        let mut unstored = item(true, false, TimelineItemState::Ok);
        unstored.seq = None;
        assert!(message_actions(&unstored, None).is_empty());
    }

    /// Task 28 (docs lane, T14's deferral): pin and unpin follow the reader's pin_messages bit; unknown bits (a slice still
    /// loading) offer it, as the web does.
    #[test]
    fn pin_is_offered_only_with_the_pin_messages_bit() {
        let pick = |own: bool, bits: Option<u64>| -> Vec<String> {
            message_actions(&item(own, false, TimelineItemState::Ok), bits)
                .iter()
                .map(|a| a.id.to_string())
                .collect()
        };
        let read_send = 1 | (1 << 1);
        assert_eq!(pick(false, Some(read_send)), [MARK_UNREAD]);
        assert_eq!(pick(true, Some(read_send)), ["edit", "delete", MARK_UNREAD]);
        assert_eq!(
            pick(false, Some(read_send | PIN_MESSAGES)),
            ["pin", MARK_UNREAD]
        );
        assert_eq!(pick(false, None), ["pin", MARK_UNREAD]);
    }

    /// Honest labels Task 9, review M6: the log's row and the thread pane's ask for the rank over the author, not for the
    /// permission alone. A moderator is offered "remove for everyone" on a message of someone without a role, and not on a
    /// peer's.
    #[test]
    fn the_log_and_the_thread_pane_offer_remove_for_everyone_only_above_the_author() {
        use dilla_client::features::roles::{perm, rank};
        use dilla_client::state::channels::{Channel, ChannelGroupState, Community};
        use dilla_client::state::roles::{CommunityAccess, RoleSummary};
        use dilla_client::state::{AppState, ChannelId, CommunityId, Member};
        let (community, channel) = (CommunityId([1; 16]), ChannelId([2; 16]));
        let (me, author) = (UserId([3; 16]), UserId([1; 16]));
        let (everyone, mods) = ([10; 16], [11; 16]);
        let allow = perm::VIEW_CHANNEL | perm::MANAGE_MESSAGES;
        let role = |id, position, allow| RoleSummary {
            id,
            name: String::new(),
            color: 0,
            position,
            hoist: false,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        };
        let person = |user_id, role_ids| Member {
            user_id,
            username: String::new(),
            display: String::new(),
            kind: 0,
            role_ids,
            status_msg: String::new(),
            bio: String::new(),
        };
        let offered = |theirs: Vec<[u8; 16]>| {
            let mut s = AppState::default();
            s.account.user_id = Some(me);
            s.communities.push(Community {
                id: community,
                name: String::new(),
                owner: UserId([4; 16]),
                policy_version: 0,
            });
            s.channels.push(Channel {
                id: channel,
                community_id: community,
                kind: 0,
                mode: 0,
                name: String::new(),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: ChannelGroupState::Active,
                private: false,
            });
            s.roles.roles.insert(
                community,
                vec![role(everyone, 0, perm::VIEW_CHANNEL), role(mods, 5, allow)],
            );
            s.roles.access.insert(
                community,
                CommunityAccess {
                    everyone_id: Some(everyone),
                    ..rank::access_of(u64::from(allow), 5, false)
                },
            );
            s.roles.overwrites.entry(community).or_default();
            s.members.insert(
                community,
                vec![person(me, vec![mods]), person(author, theirs)],
            );
            let ctx = crate::slots::SlotCx {
                state: std::sync::Arc::new(s),
                channel: Some(channel),
                ..Default::default()
            };
            let item = item(false, false, TimelineItemState::Ok);
            let log = crate::slots::message_actions(&item, &ctx)
                .iter()
                .any(|a| a.id == MODERATE_REMOVE);
            let pane = crate::screens::threads::pane_entries(&item, &ctx, None)
                .iter()
                .any(|e| e.item.id == MODERATE_REMOVE);
            [log, pane]
        };
        assert_eq!(offered(Vec::new()), [true, true], "above the author");
        assert_eq!(offered(vec![mods]), [false, false], "an equal rank");
    }

    /// Task 28 wave 2 (lane A), MessageItem.tsx: "remove for everyone" is another person's stored message, offered to a
    /// reader whose known channel bits (the one resolver) hold manage_messages; never the own message, never while the
    /// bits are unknown.
    #[test]
    fn remove_for_everyone_follows_the_manage_messages_bit() {
        const MANAGE: u64 = dilla_client::features::roles::perm::MANAGE_MESSAGES as u64;
        let pick = |own: bool, bits: Option<u64>| -> Vec<String> {
            message_actions(&item(own, false, TimelineItemState::Ok), bits)
                .iter()
                .map(|a| a.id.to_string())
                .collect()
        };
        let read_send = 1 | (1 << 1);
        assert_eq!(
            pick(false, Some(read_send | MANAGE)),
            [MODERATE_REMOVE, MARK_UNREAD]
        );
        assert_eq!(
            pick(false, Some(read_send | PIN_MESSAGES | MANAGE)),
            ["pin", MODERATE_REMOVE, MARK_UNREAD]
        );
        assert_eq!(pick(false, Some(read_send)), [MARK_UNREAD]);
        assert_eq!(pick(false, None), ["pin", MARK_UNREAD]);
        assert_eq!(
            pick(true, Some(read_send | MANAGE)),
            ["edit", "delete", MARK_UNREAD]
        );
        let a = message_actions(&item(false, false, TimelineItemState::Ok), Some(MANAGE));
        assert_eq!(a[0].label, "shell.message.moderateRemove");
        // A message not stored (no seq) or not readable offers nothing.
        let mut unstored = item(false, false, TimelineItemState::Ok);
        unstored.seq = None;
        assert!(message_actions(&unstored, Some(MANAGE)).is_empty());
        assert!(
            message_actions(
                &item(false, false, TimelineItemState::Deleted),
                Some(MANAGE)
            )
            .is_empty()
        );
    }
}
