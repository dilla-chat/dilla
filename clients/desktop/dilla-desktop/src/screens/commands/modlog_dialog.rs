//! `/modlog` (Decision D1; CommandHost.tsx:411): the moderation history in a dialog over the conversation the command was
//! typed in. Its body is [`crate::screens::members::moderation_log_section`], the web's `ModerationLog`; the title is
//! `admin.bot.moderationLog.title`.
//!
//! Escape and the close button dismiss it. It closes itself as the window leaves that conversation (CommandHost.tsx:130,
//! `setModlogOpen(false)` on a key change). Per window ([`crate::per_window`]), so one window's history never opens in
//! another. The members area's own `modlog` module holds what the history has loaded; this one only says whether, and for
//! which conversation, the dialog is open.

use dilla_client::state::CommunityId;
use dilla_client::state::bot::Conversation;
use dilla_desktop_ui::components::dialog::Dialog;
use gpui::{AnyElement, App, IntoElement, WindowId};

use crate::slots::SlotCx;
use crate::strings::t;

/// The window's open history: its community and the conversation it was asked for in.
#[derive(Default)]
struct OpenModlog(Option<(CommunityId, Conversation)>);

/// Opens `community`'s moderation history over `conversation` in `window` (the command's run). It stays open until it is
/// closed or the window leaves that conversation.
pub fn open(window: WindowId, community: CommunityId, conversation: Conversation, cx: &mut App) {
    crate::per_window::get_mut::<OpenModlog>(window, cx).0 = Some((community, conversation));
    cx.refresh_windows();
}

/// Closes `window`'s history.
pub fn close(window: WindowId, cx: &mut App) {
    crate::per_window::set::<OpenModlog>(window, None, cx);
    forget_loaded(window, cx);
    cx.refresh_windows();
}

/// What `window`'s open history shows, for tests and tools: its community and conversation.
pub fn open_of(window: WindowId, cx: &App) -> Option<(CommunityId, Conversation)> {
    crate::per_window::get::<OpenModlog>(window, cx).and_then(|o| o.0)
}

/// The web's `ModerationLog` keeps its rows in component state, so closing the dialog drops them (the settings page's
/// own log, which shares this window's store, starts over the next time it shows).
fn forget_loaded(window: WindowId, cx: &mut App) {
    crate::screens::members::modlog::with_log(window, cx, |log| log.clear());
}

/// Lets go of `windows`' histories (`commands::release_windows`: Forget, sign-out, an instance's Remove).
pub fn release_windows(windows: &[WindowId], cx: &mut App) {
    for &window in windows {
        crate::per_window::set::<OpenModlog>(window, None, cx);
        forget_loaded(window, cx);
    }
}

/// The dialog over the window (`slots::overlays`), while one is open.
pub fn overlay(ctx: &SlotCx, window: &mut gpui::Window, cx: &mut App) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    let (community, conversation) = open_of(w, cx)?;
    // The window left the conversation the command was typed in: the dialog goes (CommandHost.tsx:130).
    if ctx.channel != Some(conversation.channel) {
        close(w, cx);
        return None;
    }
    let body = crate::screens::members::moderation_log_section(ctx, community, window, cx);
    Some(
        Dialog::new(
            "command-modlog-dialog",
            t("admin.bot.moderationLog.title"),
            t("dialog.close"),
        )
        .body(body)
        .on_close(move |window, cx| {
            close(w, cx);
            window.refresh();
        })
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::members::modlog::{self, Source};
    use crate::screens::messages::removal::tests::{nodes, shell_of};
    use dilla_client::state::bot_admin::{ModerationCase, ModerationPage};
    use dilla_client::state::{AppState, ChannelId, Member, UserId};
    use gpui::VisualTestContext;
    use gpui::accesskit::Role;

    const GENERAL: ChannelId = ChannelId([2; 16]);
    const RANDOM: ChannelId = ChannelId([3; 16]);
    const MIDGARD: CommunityId = CommunityId([1; 16]);

    /// #random beside #general, and Bea.
    fn two_channels(s: &mut AppState) {
        let mut random = s.channels[0].clone();
        (random.id, random.name) = (RANDOM, "random".into());
        s.channels.push(random);
        let bea = Member {
            user_id: UserId([6; 16]),
            username: "bea".into(),
            display: "Bea".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members.insert(MIDGARD, vec![bea]);
    }

    /// `/modlog` over #general, with one case of `source` about a message in `channel`. The Bot sent its words with it.
    fn case_of(source: Source, channel: ChannelId, vcx: &mut VisualTestContext) {
        cases_of(source, channel, &["k"], vcx);
    }

    /// [`case_of`], once for each of `keys`.
    fn cases_of(source: Source, channel: ChannelId, keys: &[&str], vcx: &mut VisualTestContext) {
        let page = ModerationPage {
            status: 0,
            cases: Vec::from_iter(keys.iter().map(|key| ModerationCase {
                key: (*key).into(),
                channel_id: channel.hex(),
                actor_id: "06".repeat(16),
                message_id: "09".repeat(16),
                revision: String::new(),
                reason: "blocked word".into(),
                action: "delete".into(),
                excerpt: "buy now".into(),
                received_at: "1794481738".into(),
            })),
            voice: Vec::new(),
            next_cursor: None,
        };
        vcx.update(|window, cx| {
            let w = window.window_handle().window_id();
            let over = Conversation {
                channel: GENERAL,
                thread: None,
            };
            open(w, MIDGARD, over, cx);
            modlog::with_log(w, cx, |log| {
                log.show(MIDGARD);
                let (load, _) = log.begin(source, None).unwrap();
                log.land(load, Ok(page));
            });
        });
        vcx.run_until_parked();
    }

    fn says(words: &str, vcx: &mut VisualTestContext) -> bool {
        nodes(vcx).iter().any(|(_, name, _)| name.contains(words))
    }

    #[gpui::test]
    fn modlog_shows_no_excerpt_even_when_the_bot_sends_one(cx: &mut gpui::TestAppContext) {
        let (.., vcx) = shell_of(cx, two_channels);
        for source in [Source::Automatic, Source::Manual] {
            case_of(source, GENERAL, vcx);
            assert!(says("blocked word", vcx), "{source:?}: the case is drawn");
            assert!(!says("buy now", vcx), "{source:?}");
        }
    }

    /// Two cases that read alike are two for a screen reader.
    #[gpui::test]
    fn cases_that_read_alike_are_each_read(cx: &mut gpui::TestAppContext) {
        let (.., vcx) = shell_of(cx, two_channels);
        for source in [Source::Automatic, Source::Manual] {
            cases_of(source, GENERAL, &["k", "l"], vcx);
            let all = nodes(vcx);
            let read = all
                .iter()
                .filter(|(_, name, _)| name.contains("blocked word"));
            assert_eq!(read.count(), 2, "{source:?}");
        }
    }

    #[gpui::test]
    fn an_automatic_case_names_person_and_channel_and_opens_the_message(
        cx: &mut gpui::TestAppContext,
    ) {
        const GO: &str = "Go to the message by Bea in #random";
        let (_, shell, ui, vcx) = shell_of(cx, two_channels);
        case_of(Source::Automatic, RANDOM, vcx);
        assert!(says("Bea in #random", vcx));
        let go = vcx.debug_bounds("modlog-go").expect("the way to it");
        assert!(
            nodes(vcx)
                .iter()
                .any(|(r, name, _)| *r == Role::Button && name == GO)
        );
        vcx.simulate_click(go.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            shell.read_with(vcx, |s, _| s.slot_cx().channel),
            Some(RANDOM)
        );
        let left = vcx.update(|w, cx| open_of(w.window_handle().window_id(), cx));
        assert_eq!(left, None, "the log is closed");
        // No log holds the message here, and the conversation says so. It speaks of no reply.
        vcx.run_until_parked();
        assert_eq!(
            ui.read_with(vcx, |ui, _| ui.notice_in(RANDOM)),
            Some("shell.message.caseNotFound")
        );
    }

    /// A channel that is gone, or that this account cannot see: no way there, and no word of which it is or its name.
    #[gpui::test]
    fn a_case_in_a_channel_out_of_sight_has_no_button_and_no_name(cx: &mut gpui::TestAppContext) {
        let out_of_sight = |vcx: &mut VisualTestContext| {
            assert!(says("Bea in a hidden or deleted channel", vcx));
            assert!(!says("Go to the message", vcx) && !says("#random", vcx));
        };
        let (.., vcx) = shell_of(cx, two_channels);
        case_of(Source::Automatic, ChannelId([8; 16]), vcx);
        out_of_sight(vcx);
        // The state lists this one, and nothing says that this account may view it.
        let (.., vcx) = shell_of(cx, |s| {
            two_channels(s);
            s.communities[0].owner = UserId([7; 16]);
        });
        case_of(Source::Automatic, RANDOM, vcx);
        out_of_sight(vcx);
    }

    /// Decision D1: the history opens in the window that asked, over the conversation it was typed in; closing it, and a
    /// release of the window's client, end it, and another window's stays.
    #[gpui::test]
    fn the_history_is_per_window_and_ends_on_close_and_release(cx: &mut gpui::TestAppContext) {
        let id = |cx: &mut gpui::TestAppContext| {
            cx.add_empty_window()
                .update(|w, _| w.window_handle().window_id())
        };
        let (a, b) = (id(cx), id(cx));
        let asked = (
            CommunityId([1; 16]),
            Conversation {
                channel: ChannelId([2; 16]),
                thread: None,
            },
        );
        cx.update(|cx| {
            open(a, asked.0, asked.1, cx);
            open(b, asked.0, asked.1, cx);
            assert_eq!(open_of(a, cx), Some(asked));
            close(a, cx);
            assert_eq!(open_of(a, cx), None, "closed");
            assert_eq!(open_of(b, cx), Some(asked), "the other window's stays");
            release_windows(&[b], cx);
            assert_eq!(open_of(b, cx), None, "released");
        });
    }
}
