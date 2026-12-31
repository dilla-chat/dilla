//! A dialog about one message keeps the words it drew, and a press hands them over with the request. When the client finds
//! that the message reads differently by now, nothing is sent: the dialog shows how it reads and asks anew. The report and
//! the removal for everyone both do it this way.

use std::sync::Arc;

use dilla_client::state::{AppState, ChannelId, MessageId, TimelineItem, TimelineItemState};
use gpui::{AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Window, div};

use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::tokens::color;

use super::ui::MessageUi;
use crate::screens::attachments::file_menu::{Picture, picture_now};

/// Whether the message was edited while the dialog was open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edited {
    No,
    /// The client said so, and the app's timeline still reads as before. Nothing can be sent until it does not.
    Waiting,
    /// The dialog shows the new text.
    Shown,
}

/// How a message reads in the app, when that is not what a dialog drew.
pub(super) enum Now<'a> {
    Reads(&'a TimelineItem),
    Gone,
}

/// The message `msg` as the app shows it now, in the channel's log or in a thread read so far. `None` while that is what
/// the dialog `drew`, or while the app does not show it.
pub(super) fn now<'a>(
    state: &'a AppState,
    channel: ChannelId,
    msg: MessageId,
    drew: &str,
) -> Option<Now<'a>> {
    let item = shown_message(state, channel, |i| i.msg_id == Some(msg))?;
    match item.state {
        TimelineItemState::Ok if item.body == drew => None,
        TimelineItemState::Ok => Some(Now::Reads(item)),
        _ => Some(Now::Gone),
    }
}

/// Whether the app shows that the file `index` of the message `msg` is gone, by itself or with the message.
pub(super) fn file_gone(state: &AppState, channel: ChannelId, msg: MessageId, index: u32) -> bool {
    let item = shown_message(state, channel, |i| i.msg_id == Some(msg));
    picture_now(item, index) != Picture::Here
}

/// The message of `channel` that `is` names, as the app shows it: in the channel's log, or in a thread read so far.
pub(crate) fn shown_message(
    state: &AppState,
    channel: ChannelId,
    is: impl Fn(&TimelineItem) -> bool,
) -> Option<&TimelineItem> {
    let log = state.timelines.get(&channel).map(|t| t.items.iter());
    let threads = state.threads.threads.values();
    let threads = threads
        .filter(|d| d.channel == channel)
        .flat_map(|d| d.root.iter().chain(&d.replies));
    (log.into_iter().flatten().chain(threads)).find(|i| is(i))
}

/// What a dialog says over the message, read out as it comes.
pub(super) fn note_line(id: impl Into<gpui::ElementId>, note: String) -> AnyElement {
    div()
        .id(id)
        .a11y(Role::Status, note.clone())
        .live(Live::Polite)
        .child(super::report::beside(
            IconName::Info,
            color::FG_STRONG,
            note,
            color::FG_STRONG,
        ))
        .into_any_element()
}

impl MessageUi {
    /// Whether a dialog waits for the timeline to show an edit, or asks about a message that may go, or has news of its files.
    pub fn follows_the_log(&self) -> bool {
        self.report_follows() || self.removal_asks() || self.news_of_the_end()
    }

    /// The newest state there is: the client's own may be past the last frame's.
    pub(super) fn latest(&self) -> Option<Arc<AppState>> {
        let ctx = self.ctx.as_ref()?;
        let live = ctx.client.as_ref().map(|c| c.state().borrow().clone());
        Some(live.unwrap_or_else(|| ctx.state.clone()))
    }

    /// Shows how the message reads now in the dialog that waits for it, once the timeline does.
    pub fn read_anew(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reread_report(window, cx);
        self.reread_removal(window, cx);
        self.note_the_end(cx);
    }
}
