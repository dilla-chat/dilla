//! The mentions inbox (`/activity`, the rail's `@` tile): everything that mentions this account across servers and DMs,
//! newest first ([`dilla_client::features::mentions`]). Each row names who wrote it, where, and the excerpt; an unread one
//! has the accent dot. A row opens its channel (or its thread) at that message, as the search palette's hit does, so the
//! channel then reads itself as opening it does. "Show older mentions" pages the inbox on.

use std::rc::Rc;

use dilla_client::state::{AppState, MentionHolds, MentionRow, MentionWhy};
use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};

use dilla_desktop_ui::a11y::{Accessible, Role, heading};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::empty_state::EmptyState;
use dilla_desktop_ui::text::{line, line_height, root_line_height};
use dilla_desktop_ui::tokens::{color, font, layout, text};

use crate::screens::dms::names::absent_name;
use crate::strings::{t, tf};

mod css {
    /// The inbox column: padding 0 20px (the channel header's), at most 760px wide.
    pub const PAD: f32 = 20.0;
    pub const MAX_W: f32 = 760.0;
    /// A row: padding 10px 20px, 3px between its lines, 10px between the dot and the text.
    pub const ROW_PAD_Y: f32 = 10.0;
    pub const ROW_GAP: f32 = 3.0;
    pub const DOT_GAP: f32 = 10.0;
    pub const DOT: f32 = 6.0;
}

/// Opens a mention's channel or thread at its message.
pub type OnOpen = Rc<dyn Fn(&MentionRow, &mut Window, &mut App)>;
/// Reads the next page of older mentions.
pub type OnMore = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the inbox does with a click.
#[derive(Clone)]
pub struct Handlers {
    pub on_open: OnOpen,
    pub on_more: OnMore,
}

/// One row's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    pub sender: String,
    /// `activity.where` (`Midgard · #general`) or `activity.dm`.
    pub place: String,
    /// Why it is here, with the excerpt or a word for what it holds instead of a text.
    pub what: String,
    pub unread: bool,
}

impl RowText {
    /// The row's accessible name: all three lines, then "unread" when it is.
    pub fn label(&self) -> String {
        let mut label = format!("{}, {}, {}", self.sender, self.place, self.what);
        if self.unread {
            label.push_str(", ");
            label.push_str(t("activity.unread"));
        }
        label
    }
}

/// The row as the inbox words it.
pub fn row_text(state: &AppState, row: &MentionRow) -> RowText {
    let sender = crate::screens::dms::home::member_anywhere(state, row.sender)
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| absent_name(state, row.community, row.sender));
    let place = match row.community {
        Some(community) => {
            let server = state
                .communities
                .iter()
                .find(|c| c.id == community)
                .map_or("", |c| c.name.as_str());
            let channel = state.channel(row.channel).map_or("", |c| c.name.as_str());
            tf(
                "activity.where",
                &[("server", server), ("channel", channel)],
            )
        }
        None => t("activity.dm").to_owned(),
    };
    let preview = crate::screens::messages::mentions::excerpt_text(
        state,
        Some(row.channel),
        row.community,
        &row.excerpt,
    );
    let n = |key: &str, n: u64| tf(key, &[("n", &n.to_string())]);
    let text = match row.holds {
        None => preview.trim().to_owned(),
        Some(MentionHolds::Pictures(1)) => t("activity.picture").to_owned(),
        Some(MentionHolds::Pictures(many)) => n("activity.pictures", many),
        Some(MentionHolds::Gifs(_)) => t("shell.attachment.gif").to_owned(),
        Some(MentionHolds::Files(1)) => t("activity.file").to_owned(),
        Some(MentionHolds::Files(many)) => n("activity.files", many),
        Some(MentionHolds::Poll) => t("activity.poll").to_owned(),
    };
    let (with_text, alone) = match row.why {
        MentionWhy::Named => ("activity.mention", "activity.mentionEmpty"),
        MentionWhy::Reply => ("activity.reply", "activity.replyEmpty"),
        MentionWhy::Everyone => ("activity.everyone", "activity.everyoneEmpty"),
        MentionWhy::Unknown => ("activity.wrote", "activity.wroteEmpty"),
    };
    let what = if text.is_empty() {
        t(alone).to_owned()
    } else {
        tf(with_text, &[("text", &text)])
    };
    RowText {
        sender,
        place,
        what,
        unread: row.unread,
    }
}

/// The inbox: its title bar over the rows, or the empty state.
pub fn view(
    state: &AppState,
    handlers: &Handlers,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    let inbox = &state.mentions;
    let title = t("activity.title");
    let bar = div()
        .flex_none()
        .h(layout::CHANNEL_HEADER_H)
        .bg(color::BG)
        .border_b_1()
        .border_color(color::HAIRLINE)
        .flex()
        .items_center()
        .px(Pixels::from(css::PAD))
        .child(
            heading(
                1,
                title,
                line(title, text::BASE, root_line_height(text::BASE), color::FG)
                    .weight(font::WEIGHT_DISPLAY),
            )
            .flex(),
        );

    let body = if inbox.rows.is_empty() && !inbox.loading && inbox.loaded {
        crate::tracked(
            "activity-empty",
            EmptyState::new(
                "activity-empty-state",
                t("activity.emptyTitle"),
                t("activity.empty"),
            ),
        )
        .into_any_element()
    } else {
        let rows = inbox.rows.iter().enumerate().map(|(i, row)| {
            let words = row_text(state, row);
            let (on_open, opened) = (handlers.on_open.clone(), row.clone());
            let height = line_height(text::SM, 1.4);
            div()
                .id(SharedString::from(format!("activity-row-{i}")))
                .a11y(Role::Button, words.label())
                .flex_none()
                .flex()
                .items_start()
                .gap(Pixels::from(css::DOT_GAP))
                .px(Pixels::from(css::PAD))
                .py(Pixels::from(css::ROW_PAD_Y))
                .border_b_1()
                .border_color(color::HAIRLINE)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .on_click(move |_: &ClickEvent, window, cx| on_open(&opened, window, cx))
                .child(
                    // The unread dot's slot is always there, so the text lines up with and without it.
                    div()
                        .flex_none()
                        .w(Pixels::from(css::DOT))
                        .h(Pixels::from(height))
                        .flex()
                        .items_center()
                        .when(words.unread, |slot| {
                            slot.child(
                                div()
                                    .size(Pixels::from(css::DOT))
                                    .rounded_full()
                                    .bg(color::ACCENT),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(Pixels::from(css::ROW_GAP))
                        .child(
                            div()
                                .flex()
                                .gap(Pixels::from(css::DOT_GAP))
                                .child(
                                    line(words.sender.clone(), text::SM, height, color::FG)
                                        .weight(font::WEIGHT_DISPLAY)
                                        .ellipsis(),
                                )
                                .child(
                                    line(words.place.clone(), text::SM, height, color::FG_3)
                                        .ellipsis(),
                                ),
                        )
                        .child(line(words.what.clone(), text::SM, height, color::FG_2).ellipsis()),
                )
        });
        let more = inbox.more.then(|| {
            let on_more = handlers.on_more.clone();
            div().flex_none().p(Pixels::from(css::PAD)).child(
                Button::new("activity-more", t("activity.more"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Md)
                    .on_click(move |_, window, cx| on_more(window, cx)),
            )
        });
        div()
            .id("activity-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(Pixels::from(css::MAX_W))
                    .flex()
                    .flex_col()
                    .children(rows)
                    .children(more),
            )
            .into_any_element()
    };

    div()
        .id("activity")
        .size_full()
        .flex()
        .flex_col()
        .bg(color::BG)
        .child(bar)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use dilla_client::state::members::Member;
    use dilla_client::state::{
        Channel, ChannelId, Community, CommunityId, MentionRow, MentionsInbox, MessageId, UserId,
    };

    use super::*;

    fn row(seq: u64, unread: bool, excerpt: &str) -> MentionRow {
        MentionRow {
            channel: ChannelId([2; 16]),
            community: Some(CommunityId([1; 16])),
            seq,
            msg_id: MessageId([seq as u8; 16]),
            thread_root: None,
            sender: UserId([7; 16]),
            ts: seq,
            unread,
            why: MentionWhy::Named,
            excerpt: excerpt.to_owned(),
            holds: None,
        }
    }

    /// The reported case: the excerpt carries `<@id>` markup; the row shows the person's name, not the id.
    #[test]
    fn the_activity_row_shows_a_mention_as_a_name() {
        let mut s = AppState::default();
        let me = UserId([0x25; 16]);
        s.account.user_id = Some(me);
        s.account.username = "thim".into();
        let r = row(
            1,
            true,
            &format!("man syns inte i afk kanalen <@{}>", me.hex()),
        );
        assert_eq!(
            row_text(&s, &r).what,
            "mentioned you: man syns inte i afk kanalen @thim"
        );
        assert!(!row_text(&s, &r).label().contains("<@"));
    }

    /// A row says why it is there, and what a message that is no text holds.
    #[test]
    fn a_row_says_why_it_is_there() {
        let s = AppState::default();
        use MentionHolds::{Files, Gifs, Pictures, Poll};
        use MentionWhy::{Everyone, Named, Reply, Unknown};
        for (why, excerpt, holds, what) in [
            (Named, "lunch?", None, "mentioned you: lunch?"),
            (Reply, "lunch?", None, "replied to you: lunch?"),
            (Everyone, "lunch?", None, "mentioned everyone: lunch?"),
            (Unknown, "lunch?", None, "wrote to you: lunch?"),
            (Unknown, "", None, "wrote to you"),
            (Reply, "", Some(Pictures(1)), "replied to you: a picture"),
            (Reply, "", Some(Pictures(2)), "replied to you: 2 pictures"),
            (Reply, "", Some(Gifs(1)), "replied to you: GIF"),
            (Reply, "", Some(Files(1)), "replied to you: a file"),
            (Reply, "", Some(Files(3)), "replied to you: 3 files"),
            (Everyone, "", Some(Poll), "mentioned everyone: a poll"),
            (Reply, "", None, "replied to you"),
            (Everyone, "", None, "mentioned everyone"),
        ] {
            let r = MentionRow {
                why,
                holds,
                ..row(1, true, excerpt)
            };
            assert_eq!(row_text(&s, &r).what, what);
        }
    }

    #[test]
    fn the_inbox_lists_newest_first_and_offers_older() {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([8; 16]),
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: ChannelId([2; 16]),
            community_id: CommunityId([1; 16]),
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        s.members.insert(
            CommunityId([1; 16]),
            vec![Member {
                user_id: UserId([7; 16]),
                username: "mira".into(),
                display: "Mira".into(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        s.mentions = MentionsInbox::default();
        s.mentions.rows = vec![row(9, true, "lunch?"), row(4, false, "")];
        s.mentions.more = true;
        let words: Vec<RowText> = s.mentions.rows.iter().map(|r| row_text(&s, r)).collect();
        assert_eq!(
            words[0],
            RowText {
                sender: "Mira".into(),
                place: "Midgard · #general".into(),
                what: "mentioned you: lunch?".into(),
                unread: true,
            }
        );
        assert_eq!(
            words[0].label(),
            "Mira, Midgard · #general, mentioned you: lunch?, unread"
        );
        assert_eq!(words[1].what, "mentioned you", "no excerpt");
        assert!(!words[1].unread);
        assert!(!words[1].label().ends_with("unread"));
        let seqs: Vec<u64> = s.mentions.rows.iter().map(|r| r.seq).collect();
        assert!(seqs.windows(2).all(|w| w[0] > w[1]), "newest first");
        assert!(s.mentions.more, "older mentions are offered");
        // A DM is placed as one.
        let mut dm = row(3, false, "hi");
        dm.community = None;
        assert_eq!(row_text(&s, &dm).place, "Direct message");
    }
}
