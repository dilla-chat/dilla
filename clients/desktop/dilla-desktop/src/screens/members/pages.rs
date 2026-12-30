//! Server settings -> Members, Bans and Moderation log in the settings redesign (README §4, Task 17).
//!
//! - Members: a search field and the count, then the members by role and presence ("Crew — 2"), each row with a visible
//!   `⋯` ("Actions for {name}") and a right click that open the person menu, whose moderation items read Warn, Kick, Ban.
//! - Bans: search and count, then one group of standard rows (the name, how long, who and why) with Unban (an accent
//!   confirm); a skeleton while the list is read, Could not load with Try again when the read was refused.
//! - Moderation log: Automatic, Manual and Voice as one choice (Automatic loads on open, each kind as it is chosen), a
//!   table (When, Member, Action, By, Reason), each kind's empty state, and the footnote.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Entity, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, Window, div, relative,
};
use gpui_component::input::InputState;

use dilla_client::features::avatars::FetchPriority;
use dilla_client::state::CommunityId;
use dilla_client::state::bot_admin::VoiceAction;
use dilla_desktop_ui::a11y::{Accessible as _, Role};
use dilla_desktop_ui::components::avatar::Avatar;
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::members::{GroupKind, ListGroup};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::{Footnote, Note, SettingsGroup, card};
use dilla_desktop_ui::components::settings::row::{Layout, Leading, SettingsRow};
use dilla_desktop_ui::components::settings::search::SettingsSearch;
use dilla_desktop_ui::components::settings::states::{CouldNotLoad, EmptyCard, Skeleton};
use dilla_desktop_ui::components::tag::TagTone;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, settings, text};

use super::{
    ModDialog, ModKind, SlotCx, assign_dialog, ban_details_in, card_overlay, dialog_overlay,
    ensure_loaded, failure, groups, load_log, log_date, members_not_loaded, menu_overlay, modlog,
    people_failed, person_menu, person_menu_select, request_id, retry, ui, user_of,
};
use crate::router::ServerSection;
use crate::screens::settings_map;
use crate::slots::SectionId;
use crate::strings::{t, tf};

/// The search field's text as typed (trimmed), for the "no matches" line.
fn typed(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

/// Which section's search field.
#[derive(Clone, Copy)]
enum Search {
    Members,
    Bans,
}

/// The search field's input of window `w` (made on first use) and its text, lowercased.
fn search(
    w: gpui::WindowId,
    which: Search,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<InputState>, String) {
    let placeholder = t(match which {
        Search::Members => "settingsRedesign.members.search",
        Search::Bans => "settingsRedesign.bans.search",
    });
    let have = match which {
        Search::Members => ui(w, cx).member_search.clone(),
        Search::Bans => ui(w, cx).ban_search.clone(),
    };
    let input = have.unwrap_or_else(|| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let u = ui(w, cx);
        match which {
            Search::Members => u.member_search = Some(input.clone()),
            Search::Bans => u.ban_search = Some(input.clone()),
        }
        input
    });
    let query = input.read(cx).value().trim().to_lowercase();
    (input, query)
}

/// The search field with its count 12 to the right (the count a paragraph, so a screen reader finds it).
fn toolbar(id: &'static str, input: &Entity<InputState>, label: &str, count: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(settings::CARD_GAP)
        .child(SettingsSearch::new(id, input, label.to_owned()))
        .child(dilla_desktop_ui::a11y::paragraph(
            count.clone(),
            line(count, text::XS, root_line_height(text::XS), color::FG_2),
        ))
        .into_any_element()
}

fn server_name(ctx: &SlotCx, community: CommunityId) -> String {
    ctx.state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map_or_else(String::new, |c| c.name.clone())
}

fn title_of(section: ServerSection) -> &'static str {
    settings_map::label(SectionId::Server(section), false)
}

/// The people, the card, the person menu and the dialogs a section draws over itself.
fn with_overlays(
    id: &'static str,
    page: gpui::Div,
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = window.window_handle().window_id();
    let mut root = div().id(id).relative().flex().flex_col().child(page);
    if let Some(card) = card_overlay(ctx, community, window, cx) {
        root = root.child(card);
    }
    if let Some(menu) = menu_overlay(w, ctx, community, cx) {
        root = root.child(menu);
    }
    if let Some(dialog) = dialog_overlay(ctx, window, cx) {
        root = root.child(dialog);
    }
    if let Some(dialog) = assign_dialog(w, ctx, cx) {
        root = root.child(dialog);
    }
    root.into_any_element()
}

// ---- Members ----

pub(super) fn members_page(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = window.window_handle().window_id();
    ensure_loaded(w, "people", community, ctx.client.as_ref(), cx);
    let state = ctx.state.clone();
    let server = server_name(ctx, community);
    let head = section_head(
        t("settingsRedesign.nav.group.people"),
        title_of(ServerSection::Members),
        tf("settingsRedesign.members.intro", &[("server", &server)]),
    );
    let (input, query) = search(w, Search::Members, window, cx);
    let listed = groups(&state, community, None, &mut |u, bot| {
        crate::screens::avatars::person_picture(w, u, bot, FetchPriority::Visible, cx)
    });
    let mut section = Section::new(head);
    // Loading while a client reads the members and their presence. Without one (a fixture) nothing is coming: the list
    // is drawn from what the state holds, and the skeleton (which says "Loading members…") never shows.
    let unread = listed.is_none() || state.presence_in(community).is_none();
    let failed = unread && people_failed(w, &state, community, cx);
    let reading = ctx.client.is_some() && unread;
    match listed.filter(|_| !reading) {
        _ if failed => {
            section = section.block(members_not_loaded("members-error", w, community));
        }
        None if reading => {
            section = section.block(Skeleton::new(
                "members-loading",
                4,
                t("settingsRedesign.state.loading.members"),
            ));
        }
        None => {
            section = section.block(EmptyCard::new("members-empty", t("members.empty")));
        }
        Some(groups) => {
            let shown: Vec<ListGroup> = groups
                .into_iter()
                .map(|mut g| {
                    g.members
                        .retain(|m| query.is_empty() || m.name.to_lowercase().contains(&query));
                    g
                })
                .filter(|g| !g.members.is_empty())
                .collect();
            let n: usize = shown.iter().map(|g| g.members.len()).sum();
            let count = if n == 1 {
                t("settingsRedesign.members.count.one").to_owned()
            } else {
                tf(
                    "settingsRedesign.members.count.other",
                    &[("n", &n.to_string())],
                )
            };
            section = section.block(toolbar(
                "members-search",
                &input,
                t("settingsRedesign.members.search"),
                count,
            ));
            // An empty server says so; a search that matches no one says that.
            if shown.is_empty() {
                section = section.block(if query.is_empty() {
                    EmptyCard::new("members-empty", t("members.empty"))
                } else {
                    EmptyCard::new(
                        "members-no-match",
                        tf(
                            "settingsRedesign.members.noMatch",
                            &[("query", &typed(&input, cx))],
                        ),
                    )
                });
            }
            let mut blocks = div().flex().flex_col().gap(settings::GROUP_GAP);
            for group in shown {
                let heading = if group.kind == GroupKind::Unknown {
                    String::new()
                } else {
                    tf(
                        "settingsRedesign.members.group",
                        &[
                            ("role", group.title.as_ref()),
                            ("n", &group.members.len().to_string()),
                        ],
                    )
                };
                let mut rows: Vec<AnyElement> = Vec::new();
                for m in &group.members {
                    let Some(user) = user_of(&m.id) else {
                        continue;
                    };
                    let name = m.name.to_string();
                    let label = tf("settingsRedesign.row.actions", &[("name", &name)]);
                    let items = person_menu(ctx, community, user, true)
                        .map(|(items, _)| items)
                        .unwrap_or_default();
                    let username = state
                        .members
                        .get(&community)
                        .and_then(|all| all.iter().find(|x| x.user_id == user))
                        .map(|x| x.username.clone())
                        .unwrap_or_default();
                    let opening = ctx.clone();
                    // Where the menu opened and what opened it (the `⋯` button, or the row for Shift+F10 and a right
                    // click): the profile card anchors there and gives the focus back to it. It is kept in the
                    // window's members state, so a draw while the menu is open keeps it, and dropped as the menu closes.
                    let mut row = SettingsRow::new(
                        SharedString::from(format!("member-{}", m.id)),
                        name.clone(),
                    )
                    .layout(Layout::Tight)
                    .hint(m.status.clone())
                    .leading(Leading::Avatar(
                        Avatar::new(SharedString::from(format!("member-avatar-{}", m.id)), name)
                            .presence(m.presence)
                            .picture(m.picture.clone())
                            .into_any_element(),
                    ))
                    .on_menu_open(move |at, window, cx| {
                        let focus = window.focused(cx);
                        ui(w, cx).menu_opened.insert(user, (at, focus));
                    })
                    .on_menu_close(move |_, cx| {
                        ui(w, cx).menu_opened.remove(&user);
                    })
                    .menu(
                        label.clone(),
                        items,
                        Some(&label),
                        move |id, window, cx| {
                            let (at, opener) = ui(w, cx)
                                .menu_opened
                                .remove(&user)
                                .unwrap_or_else(|| (window.mouse_position(), window.focused(cx)));
                            person_menu_select(
                                w, &opening, community, user, &username, id, at, opener, window, cx,
                            );
                        },
                    );
                    if m.is_owner {
                        row = row
                            .tag(t("settingsRedesign.identity.role.owner"))
                            .tag_tone(TagTone::Warn);
                    }
                    if Some(user) == state.account.user_id {
                        row = if m.is_owner {
                            row.also_tag(t("settingsRedesign.audience.you"), TagTone::Neutral)
                        } else {
                            row.tag(t("settingsRedesign.audience.you"))
                                .tag_tone(TagTone::Neutral)
                        };
                    }
                    rows.push(row.into_any_element());
                }
                blocks = blocks.child(
                    SettingsGroup::new(
                        SharedString::from(format!("members-group-{}", group.id)),
                        heading,
                    )
                    .card(rows),
                );
            }
            section = section.block(crate::screens::settings_reveal::anchored_block(
                "members-list",
                blocks,
            ));
        }
    }
    with_overlays(
        "settings-members",
        section.into_div(),
        ctx,
        community,
        window,
        cx,
    )
}

// ---- Bans ----

pub(super) fn bans_page(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = window.window_handle().window_id();
    ensure_loaded(w, "people", community, ctx.client.as_ref(), cx);
    ensure_loaded(w, "bans", community, ctx.client.as_ref(), cx);
    let state = ctx.state.clone();
    let server = server_name(ctx, community);
    let head = section_head(
        t("settingsRedesign.nav.group.moderation"),
        title_of(ServerSection::Bans),
        tf("settingsRedesign.bans.intro", &[("server", &server)]),
    );
    let mut section = Section::new(head);
    let failed = failure(w, "bans", community, cx).is_some();
    match (failed, state.people.bans.get(&community)) {
        (true, _) => {
            section = section.block(CouldNotLoad::new(
                "bans-error",
                t("settingsRedesign.state.couldNotLoad.bans"),
                t("settingsRedesign.state.retry"),
                move |_w, cx| retry(w, "bans", community, cx),
            ));
        }
        (false, None) => {
            section = section.block(Skeleton::new(
                "bans-loading",
                2,
                t("settingsRedesign.state.loading.bans"),
            ));
        }
        (false, Some(bans)) => {
            let (input, query) = search(w, Search::Bans, window, cx);
            let members = state.members.get(&community).map(Vec::as_slice);
            let clock = ctx.clock;
            let now = clock.now();
            let shown: Vec<_> = bans
                .iter()
                .filter(|b| query.is_empty() || b.name.to_lowercase().contains(&query))
                .collect();
            let count = if shown.len() == 1 {
                t("settingsRedesign.bans.count.one").to_owned()
            } else {
                tf(
                    "settingsRedesign.bans.count.other",
                    &[("n", &shown.len().to_string())],
                )
            };
            section = section.block(toolbar(
                "bans-search",
                &input,
                t("settingsRedesign.bans.search"),
                count,
            ));
            let group = SettingsGroup::new("bans-group", t("settingsRedesign.bans.group"));
            if bans.is_empty() {
                section = section.block(div().flex().flex_col().child(group).child(
                    EmptyCard::new("bans-empty", tf("admin.bans.empty", &[("server", &server)])),
                ));
            } else {
                let mut rows: Vec<AnyElement> = Vec::new();
                for b in shown {
                    let name = if b.name.is_empty() {
                        t("admin.bans.unknownUser").to_owned()
                    } else {
                        b.name.clone()
                    };
                    let hex = b.user_id.hex();
                    // `ban_details`: who and when (once the members are read), how long, why. How long is the tag.
                    let mut details = ban_details_in(b, members, now, &|s| clock.offset(s));
                    let lasts = if members.is_some() {
                        details.remove(1)
                    } else {
                        details.remove(0)
                    };
                    let (user, name2, server2) = (b.user_id, name.clone(), server.clone());
                    let unban = Button::new(
                        SharedString::from(format!("unban-{hex}")),
                        t("settingsRedesign.bans.unban"),
                    )
                    .size(ButtonSize::SettingsRow)
                    .on_click(move |_, _w, cx| {
                        let u = ui(w, cx);
                        u.error = None;
                        u.busy = false;
                        u.reason = None;
                        u.dialog = Some(ModDialog {
                            kind: ModKind::Unban,
                            community,
                            target: user,
                            name: name2.clone(),
                            server: server2.clone(),
                            request: request_id(),
                        });
                        cx.refresh_windows();
                    });
                    rows.push(
                        SettingsRow::new(SharedString::from(format!("ban-{hex}")), name)
                            .tag(lasts)
                            .tag_tone(TagTone::Neutral)
                            .hint(details.join(" · "))
                            .child(unban)
                            .into_any_element(),
                    );
                }
                // A search that matches no ban says so, in the group's place (the list is not empty here, so the
                // rows are empty only while a query is typed).
                if rows.is_empty() && !query.is_empty() {
                    section = section.block(EmptyCard::new(
                        "bans-no-match",
                        tf(
                            "settingsRedesign.bans.noMatch",
                            &[("query", &typed(&input, cx))],
                        ),
                    ));
                } else if !rows.is_empty() {
                    section = section.block(crate::screens::settings_reveal::anchored_block(
                        "bans-list",
                        group.card(rows),
                    ));
                }
            }
        }
    }
    with_overlays(
        "settings-bans",
        section.into_div(),
        ctx,
        community,
        window,
        cx,
    )
}

// ---- Moderation log ----

fn source_key(source: modlog::Source) -> &'static str {
    match source {
        modlog::Source::Automatic => "auto",
        modlog::Source::Manual => "manual",
        modlog::Source::Voice => "voice",
    }
}

fn voice_action(action: VoiceAction, to: &str) -> String {
    match action {
        VoiceAction::Mute => t("voiceMod.mute").to_owned(),
        VoiceAction::Unmute => t("voiceMod.unmute").to_owned(),
        VoiceAction::Deafen => t("voiceMod.deafen").to_owned(),
        VoiceAction::Undeafen => t("voiceMod.undeafen").to_owned(),
        VoiceAction::Move => tf("voiceMod.move", &[("room", to)]),
        VoiceAction::Disconnect => t("voiceMod.disconnect").to_owned(),
    }
}

/// The table's columns, by share of its width, in the prototype's order: Action, Member, By, Reason, When.
const COLUMNS: [(&str, f32); 5] = [
    ("settingsRedesign.modlog.col.action", 0.16),
    ("settingsRedesign.modlog.col.member", 0.18),
    ("settingsRedesign.modlog.col.by", 0.16),
    ("settingsRedesign.modlog.col.reason", 0.32),
    ("settingsRedesign.modlog.col.when", 0.18),
];
/// The When column: right aligned.
const WHEN: usize = 4;

fn table_row(index: usize, cells: [String; 5], header: bool) -> AnyElement {
    let mut row = div()
        .id(("modlog-row", index))
        .a11y(Role::Row, cells.join(", "))
        .flex()
        .items_center()
        .min_h(settings::TIGHT_MIN)
        .px(settings::ROW_PAD_X)
        .gap(settings::CONTROL_GAP);
    for (i, cell) in cells.into_iter().enumerate() {
        // The action and the member lead, in `fg`; who, why and when are `fg-2`.
        let ink = if header || i == 0 || i == 1 {
            color::FG
        } else {
            color::FG_2
        };
        let size = if header { text::XS } else { text::UI };
        row = row.child(
            div()
                .id(SharedString::from(format!("modlog-cell-{index}-{i}")))
                .a11y(
                    if header {
                        Role::ColumnHeader
                    } else {
                        Role::Cell
                    },
                    cell.clone(),
                )
                .w(relative(COLUMNS[i].1))
                .min_w_0()
                .flex()
                .when(i == WHEN, |c| c.justify_end())
                .child(line(cell, size, root_line_height(size), ink).ellipsis()),
        );
    }
    row.into_any_element()
}

pub(super) fn moderation_log_page(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let wid = window.window_handle().window_id();
    let access = ctx.state.roles.access_of(community);
    modlog::with_log(wid, cx, |log| log.show(community));
    // Automatic loads on open (once per window and server).
    let open_now = modlog::with_log(wid, cx, |log| !std::mem::replace(&mut log.opened, true));
    if open_now {
        let ctx = ctx.clone();
        cx.defer(move |cx| load_log(wid, &ctx, modlog::Source::Automatic, None, cx));
    }
    let log = modlog::log_of(wid, cx);
    let sending = log.phase == modlog::Phase::Sending;
    let head = section_head(
        t("settingsRedesign.nav.group.moderation"),
        title_of(ServerSection::ModerationLog),
        t("settingsRedesign.modlog.intro"),
    );
    let mut kinds = vec![
        ("auto", t("settingsRedesign.modlog.tab.auto")),
        ("manual", t("settingsRedesign.modlog.tab.manual")),
    ];
    if !log.voice_hidden {
        kinds.push(("voice", t("settingsRedesign.modlog.tab.voice")));
    }
    let choice = Segmented::new("modlog-kind", &kinds, source_key(log.source))
        .settings()
        .label(t("admin.bot.moderationLog.title"))
        .disabled(sending)
        .on_change({
            let ctx = ctx.clone();
            move |value, _w, cx| {
                let source = match value {
                    "auto" => modlog::Source::Automatic,
                    "voice" => modlog::Source::Voice,
                    _ => modlog::Source::Manual,
                };
                load_log(wid, &ctx, source, None, cx);
            }
        });
    let mut section = Section::new(head).block(choice);
    let mut body = div().flex().flex_col().gap(settings::NOTE_TO_CARD);
    let rows_shown = !log.cases.is_empty() || !log.voice.is_empty();
    match log.phase {
        modlog::Phase::Idle if access.loaded && !access.view_audit_log => {
            body = body.child(Note::new(
                "modlog-denied",
                t("admin.bot.moderationLog.denied"),
            ));
        }
        modlog::Phase::Denied => {
            body = body.child(Note::new(
                "modlog-denied",
                t("admin.bot.moderationLog.denied"),
            ));
        }
        modlog::Phase::Error | modlog::Phase::Unavailable => {
            let (ctx, source) = (ctx.clone(), log.source);
            body = body.child(CouldNotLoad::new(
                "modlog-error",
                t("settingsRedesign.state.couldNotLoad.log"),
                t("settingsRedesign.state.retry"),
                move |_w, cx| load_log(wid, &ctx, source, None, cx),
            ));
        }
        modlog::Phase::Idle | modlog::Phase::Sending if !rows_shown => {
            body = body.child(Skeleton::new(
                "modlog-loading",
                3,
                t("settingsRedesign.state.loading.log"),
            ));
        }
        _ if log.empty() => {
            body = body.child(EmptyCard::new(
                "modlog-empty",
                t(match log.source {
                    modlog::Source::Automatic => "settingsRedesign.modlog.empty.auto",
                    modlog::Source::Manual => "settingsRedesign.modlog.empty.manual",
                    modlog::Source::Voice => "settingsRedesign.modlog.empty.voice",
                }),
            ));
        }
        _ => {}
    }
    if rows_shown {
        let state = &ctx.state;
        let name = |hex: &str| {
            user_of(hex).map_or_else(String::new, |u| {
                crate::screens::threads::name_of(state, Some(community), Some(u))
            })
        };
        let mut rows = vec![table_row(
            0,
            COLUMNS.map(|(key, _)| t(key).to_owned()),
            true,
        )];
        if log.source == modlog::Source::Voice {
            for row in &log.voice {
                let channel = |c| modlog::channel_label(state.channel(c).map(|c| c.name.as_str()));
                let to = row.to_channel.map(channel).unwrap_or_default();
                rows.push(table_row(
                    rows.len(),
                    [
                        voice_action(row.action, &to),
                        name(&row.target.hex()),
                        name(&row.actor.hex()),
                        channel(row.channel),
                        log_date(&row.at.to_string()),
                    ],
                    false,
                ));
            }
        } else {
            // Automatic cases are the Bot's own; manual evidence does not say who filed it.
            let by = if log.source == modlog::Source::Automatic {
                crate::screens::bot_admin::community_bot_name(state, community)
            } else {
                String::new()
            };
            for row in &log.cases {
                rows.push(table_row(
                    rows.len(),
                    [
                        row.action.clone(),
                        name(&row.actor_id),
                        by.clone(),
                        row.reason.clone(),
                        log_date(&row.received_at),
                    ],
                    false,
                ));
            }
        }
        body = body.child(
            div()
                .id("modlog-table-a11y")
                .a11y(Role::Table, t("admin.bot.moderationLog.title"))
                .child(card("modlog-table", rows)),
        );
    }
    if let Some(cursor) = log.more() {
        let (cursor, source, ctx) = (cursor.to_owned(), log.source, ctx.clone());
        body = body.child(
            div().flex().child(
                Button::new("modlog-more", t("admin.bot.moderationLog.more"))
                    .size(ButtonSize::SettingsRow)
                    .disabled(sending)
                    .on_click(move |_, _w, cx| {
                        load_log(wid, &ctx, source, Some(cursor.clone()), cx)
                    }),
            ),
        );
    }
    if log.phase == modlog::Phase::Ready && log.automatic_more {
        body = body.child(Note::new(
            "modlog-more-note",
            t("admin.bot.moderationLog.automaticMore"),
        ));
    }
    body = body.child(Footnote::new(
        "modlog-footnote",
        t("settingsRedesign.modlog.footnote"),
    ));
    section = section.block(crate::screens::settings_reveal::anchored_block(
        "moderation-log",
        body,
    ));
    with_overlays(
        "settings-moderation-log",
        section.into_div(),
        ctx,
        community,
        window,
        cx,
    )
}
