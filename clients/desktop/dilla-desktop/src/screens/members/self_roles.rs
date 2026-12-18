//! Server settings → Self-service roles, as the settings redesign draws it (README §4, Task 19):
//!
//! - "Your roles": every member switches the offered roles on and off for themselves;
//! - for managers, "Roles members can give themselves": a switch per eligible role, with its note;
//! - for managers, "Role panel": a reaction per offered role, a Bot channel, and the action row "Post role panel" (sealed
//!   operation 31, then `register_role_panel`: [`dilla_client::features::role_panels`]). No answer in time keeps the
//!   request, and Retry sends the same request id (the Bot answers it again and never posts twice).
//!
//! A switch saves at once and says so in its row (`settings_status`); a failure puts it back with Try again. While a
//! change is in flight every switch is off (w2-bot-review I-B3), so no change is built from a list about to change.

use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::role_panels::{PanelError, PanelOption, panel_valid};
use dilla_client::features::roles::{request_id, self_role_candidates};
use dilla_client::state::roles::{RoleId, RoleSummary};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use gpui::{
    AnyElement, App, AppContext as _, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window, WindowId, div,
};
use gpui_component::input::{Input, InputState};

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Layout, SettingsRow};
use dilla_desktop_ui::components::settings::states::{EmptyCard, Skeleton};
use dilla_desktop_ui::components::toggle::Toggle;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, radius, settings, text};

use super::{ensure_loaded, hex, sorted_roles};
use crate::router::ServerSection;
use crate::screens::settings_status;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

/// A panel publication waiting for its answer (SelfRolesSection.tsx `PendingPanel`).
#[derive(Clone, Debug)]
struct Pending {
    request_id: [u8; 16],
    channel: ChannelId,
    options: Vec<PanelOption>,
    uncertain: bool,
}

/// The section's state in one window.
#[derive(Default)]
struct PanelUi {
    community: Option<CommunityId>,
    channel: Option<ChannelId>,
    emojis: HashMap<RoleId, Entity<InputState>>,
    pending: Option<Pending>,
    notice: Option<String>,
    error: Option<String>,
    busy: bool,
    /// A configure or select is in flight (w2-bot-review I-B3): both boxes are disabled until it answers, as
    /// SelfRolesSection.tsx's `busy` disables both fieldsets, so no click is built from a list that is about to change.
    roles_busy: bool,
    installation_asked: bool,
    /// Tests: the changes are written here instead of being sent.
    #[cfg(feature = "test-hooks")]
    calls: Option<Rc<std::cell::RefCell<Vec<String>>>>,
}

fn ui(w: WindowId, cx: &mut App) -> &mut PanelUi {
    crate::per_window::get_mut::<PanelUi>(w, cx)
}

/// Whether the self-role checkboxes take clicks in `w`: neither a panel publish nor a configure or select in flight.
fn boxes_disabled(w: WindowId, cx: &mut App) -> bool {
    let u = ui(w, cx);
    u.busy || u.roles_busy
}

/// Starts a configure or select in `w`: `false` while one is in flight (the click is dropped).
fn begin_roles(w: WindowId, cx: &mut App) -> bool {
    let u = ui(w, cx);
    if u.roles_busy {
        return false;
    }
    u.roles_busy = true;
    true
}

/// A configure or select of `w` answered (or failed): the boxes take clicks again.
fn end_roles(w: WindowId, cx: &mut App) {
    ui(w, cx).roles_busy = false;
    cx.refresh_windows();
}

/// SelfRolesSection.tsx `panelEnabled`: a ready installation (state 3) with the Roles capability (4).
fn panel_enabled(state: &AppState, community: CommunityId) -> bool {
    state
        .bot_admin
        .installation
        .get(&community)
        .is_some_and(|i| i.state == 3 && i.capabilities & 4 != 0)
}

/// The text channels the Bot may post into (Bot v2 Task 22: a panel goes into a Bot channel only).
fn panel_channels(state: &AppState, community: CommunityId) -> Vec<(ChannelId, String)> {
    let bot = state
        .bot
        .catalogs
        .get(&community)
        .and_then(|c| c.bot_channels.clone())
        .unwrap_or_default();
    state
        .channels
        .iter()
        .filter(|c| c.community_id == community && c.kind == 0 && bot.contains(&c.id))
        .map(|c| (c.id, c.name.clone()))
        .collect()
}

/// A role's row key for its Saved or failed status (`self-<list>-<hex>`).
fn row_key(list: &str, role: &RoleId) -> settings_status::RowKey {
    (
        SectionId::Server(ServerSection::SelfRoles),
        SharedString::from(format!("self-{list}-{}", hex(role))),
    )
}

/// Tests (feature `test-hooks`): window `w`'s self-role changes are written to `calls` (`configure <hex>,<hex>`,
/// `select <hex> on|off`) instead of being sent.
#[cfg(feature = "test-hooks")]
pub fn record_calls_for_tests(
    w: WindowId,
    calls: Rc<std::cell::RefCell<Vec<String>>>,
    cx: &mut App,
) {
    ui(w, cx).calls = Some(calls);
}

/// One self-role change, sent at once: its row says Saved, or that it is back to on or off with Try again.
fn send_change(
    w: WindowId,
    client: Option<Rc<Client>>,
    community: CommunityId,
    change: Change,
    row: settings_status::RowKey,
    was: bool,
    cx: &mut App,
) {
    #[cfg(feature = "test-hooks")]
    if let Some(calls) = ui(w, cx).calls.clone() {
        calls.borrow_mut().push(match &change {
            Change::Configure(next) => format!(
                "configure {}",
                next.iter().map(|r| hex(r)).collect::<Vec<_>>().join(",")
            ),
            Change::Select(id, on) => {
                format!("select {} {}", hex(id), if *on { "on" } else { "off" })
            }
        });
        settings_status::mark_saved(w, row, cx);
        cx.refresh_windows();
        return;
    }
    let Some(client) = client else { return };
    if !begin_roles(w, cx) {
        return;
    }
    cx.refresh_windows();
    let job = {
        let change = change.clone();
        client.roles().run(move |r| {
            Box::pin(async move {
                match change {
                    Change::Configure(next) => r.configure_self_roles(community, &next).await,
                    Change::Select(id, on) => {
                        r.select_self_role(community, id, on, request_id()).await
                    }
                }
            })
        })
    };
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| {
            end_roles(w, cx);
            if answer.is_ok() {
                settings_status::mark_saved(w, row, cx);
            } else {
                let previous = t(if was {
                    "settingsRedesign.row.on"
                } else {
                    "settingsRedesign.row.off"
                });
                let again_row = row.clone();
                let again: settings_status::Retry = Rc::new(move |_w, cx| {
                    send_change(
                        w,
                        Some(client.clone()),
                        community,
                        change.clone(),
                        again_row.clone(),
                        was,
                        cx,
                    )
                });
                settings_status::mark_failed(w, row, previous.into(), again, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A self-role change: the approved set, or my own choice of one role.
#[derive(Clone)]
enum Change {
    Configure(Vec<RoleId>),
    Select(RoleId, bool),
}

/// A role's colour dot before its name.
fn dot(colour: u32) -> AnyElement {
    let c: gpui::Hsla = if colour == 0 {
        color::FG_2
    } else {
        gpui::rgb(colour).into()
    };
    div()
        .flex_none()
        .size(settings::ROLE_DOT)
        .rounded(radius::PILL)
        .bg(c)
        .into_any_element()
}

/// One role row with its switch: `on_change(next)` hears the switch.
#[allow(clippy::too_many_arguments)]
fn role_row(
    w: WindowId,
    list: &'static str,
    id: RoleId,
    name: &str,
    colour: u32,
    on: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let key = row_key(list, &id);
    SettingsRow::new(key.1.clone(), name.to_owned())
        .status(settings_status::status(w, key.clone(), cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(settings::ROLE_HEAD_GAP)
                .child(dot(colour))
                .child(
                    Toggle::new(
                        SharedString::from(format!("{}-switch", key.1)),
                        name.to_owned(),
                        on,
                    )
                    .disabled(disabled)
                    .on_change(on_change),
                ),
        )
        .into_any_element()
}

/// The section (`slots::settings_sections`' Self-service roles), as the settings redesign draws it (README §4): "Your
/// roles", then for managers "Roles members can give themselves" and "Role panel", each with its note. Every choice
/// saves at once and says so in its row.
pub fn section(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    ensure_loaded(w, "people", community, ctx.client.as_ref(), cx);
    ensure_loaded(w, "self", community, ctx.client.as_ref(), cx);
    if ui(w, cx).community != Some(community) {
        #[cfg(feature = "test-hooks")]
        let calls = ui(w, cx).calls.take();
        *ui(w, cx) = PanelUi {
            community: Some(community),
            #[cfg(feature = "test-hooks")]
            calls,
            ..PanelUi::default()
        };
    }
    if !ui(w, cx).installation_asked
        && let Some(client) = &ctx.client
    {
        ui(w, cx).installation_asked = true;
        drop(client.bot_admin().refresh_installation(community));
    }
    let state = ctx.state.clone();
    let access = state.roles.access_of(community);
    let head = section_head(
        t("settingsRedesign.nav.group.people"),
        crate::screens::settings_map::label(SectionId::Server(ServerSection::SelfRoles), false),
        t("settingsRedesign.selfRoles.intro"),
    );
    let mut page = Section::new(head);
    let Some(list) = state.roles.self_roles.get(&community).cloned() else {
        return page
            .block(Skeleton::new(
                "self-roles-loading",
                2,
                t("admin.bot.loading"),
            ))
            .into_div()
            .id("settings-self-roles")
            .into_any_element();
    };
    let busy = boxes_disabled(w, cx);
    let manages = access.loaded && access.manage_roles;
    let approved: Vec<RoleId> = list.iter().map(|r| r.id).collect();
    let known = state.roles.roles_of(community);
    let colour_of = |id: &RoleId| known.iter().find(|k| k.id == *id).map_or(0, |k| k.color);

    // Your roles.
    let yours = SettingsGroup::new(
        "self-roles-yours",
        t("settingsRedesign.selfRoles.group.yours"),
    );
    if list.is_empty() {
        page = page.block(div().flex().flex_col().child(yours).child(
            div().mt(settings::HEADING_GAP).child(EmptyCard::new(
                "self-roles-empty",
                t("settingsRedesign.selfRoles.empty"),
            )),
        ));
    } else {
        let rows = list
            .iter()
            .map(|r| {
                let (client, id, was) = (ctx.client.clone(), r.id, r.self_selected);
                role_row(
                    w,
                    "mine",
                    r.id,
                    &r.name,
                    colour_of(&r.id),
                    r.self_selected,
                    busy,
                    move |on, _w, cx| {
                        send_change(
                            w,
                            client.clone(),
                            community,
                            Change::Select(id, on),
                            row_key("mine", &id),
                            was,
                            cx,
                        );
                    },
                    cx,
                )
            })
            .collect();
        page = page.block(yours.card(rows));
    }

    if manages {
        // Roles members can give themselves.
        let sorted = sorted_roles(&state, community);
        let candidates: Vec<RoleSummary> = self_role_candidates(&sorted, &access)
            .into_iter()
            .cloned()
            .collect();
        let rows = candidates
            .iter()
            .map(|r| {
                let (client, id, now) = (ctx.client.clone(), r.id, approved.clone());
                let was = approved.contains(&r.id);
                role_row(
                    w,
                    "offer",
                    r.id,
                    &r.name,
                    r.color,
                    was,
                    busy,
                    move |on, _w, cx| {
                        let mut next: Vec<RoleId> =
                            now.iter().copied().filter(|x| *x != id).collect();
                        if on {
                            next.push(id);
                        }
                        send_change(
                            w,
                            client.clone(),
                            community,
                            Change::Configure(next),
                            row_key("offer", &id),
                            was,
                            cx,
                        );
                    },
                    cx,
                )
            })
            .collect();
        page = page.block(crate::tracked_box(
            "self-roles-approve",
            SettingsGroup::new(
                "self-roles-offer",
                t("settingsRedesign.selfRoles.group.offer"),
            )
            .note(t("settingsRedesign.selfRoles.offerNote"))
            .card(rows),
        ));
        page = page.block(panel_group(w, ctx, community, &list, window, cx));
    }
    if let Some(e) = ui(w, cx).error.clone() {
        page = page.block(dilla_desktop_ui::a11y::paragraph(
            e.clone(),
            line(e, text::UI, root_line_height(text::UI), color::DANGER),
        ));
    }
    page.into_div().id("settings-self-roles").into_any_element()
}

/// The Role panel group: a reaction per offered role, the Bot channel, and Post role panel.
fn panel_group(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    list: &[dilla_client::state::roles::SelfRole],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = &ctx.state;
    let enabled = panel_enabled(state, community);
    let channels = panel_channels(state, community);
    let locked = !enabled || ui(w, cx).pending.is_some();
    let mut rows: Vec<AnyElement> = Vec::new();
    for role in list {
        let input = ui(w, cx).emojis.get(&role.id).cloned();
        let input = match input {
            Some(i) => i,
            None => {
                let i = cx.new(|cx| InputState::new(window, cx));
                ui(w, cx).emojis.insert(role.id, i.clone());
                i
            }
        };
        rows.push(
            SettingsRow::new(
                SharedString::from(format!("panel-emoji-{}", hex(&role.id))),
                role.name.clone(),
            )
            .hint(t("settingsRedesign.selfRoles.reaction"))
            .child(
                div()
                    .debug_selector({
                        let selector = format!("self-roles-reaction-{}", hex(&role.id));
                        move || selector.clone()
                    })
                    .w(settings::SMALL_FIELD_W)
                    .child(
                        Input::new(&input)
                            .aria_label(tf(
                                "botCommand.rolepanel.emojiFor",
                                &[("role", role.name.as_str())],
                            ))
                            .disabled(locked),
                    ),
            )
            .into_any_element(),
        );
    }
    let chosen = ui(w, cx)
        .channel
        .filter(|c| channels.iter().any(|(id, _)| id == c));
    let options: Vec<(String, String)> = std::iter::once((
        String::new(),
        t("admin.bot.rolePanel.chooseChannel").to_owned(),
    ))
    .chain(channels.iter().map(|(id, name)| (id.hex(), name.clone())))
    .collect();
    let pairs: Vec<(&str, &str)> = options
        .iter()
        .map(|(v, l)| (v.as_str(), l.as_str()))
        .collect();
    let picked = chosen.map(|c| c.hex()).unwrap_or_default();
    let ids: Vec<ChannelId> = channels.iter().map(|(id, _)| *id).collect();
    rows.push(
        SettingsRow::new("panel-channel", t("settingsRedesign.selfRoles.channel"))
            .hint(t("settingsRedesign.selfRoles.channelHint"))
            .child(
                Select::new(
                    "panel-channel-select",
                    t("settingsRedesign.selfRoles.channel"),
                    &pairs,
                    picked,
                )
                .settings(settings::SELECT_W_CHANNEL)
                .disabled(locked)
                .on_change(move |v, _w, cx| {
                    ui(w, cx).channel = ids.iter().copied().find(|c| c.hex() == v);
                    cx.refresh_windows();
                }),
            )
            .into_any_element(),
    );
    let (busy, pending, notice) = {
        let u = ui(w, cx);
        (u.busy, u.pending.clone(), u.notice.clone())
    };
    let client = ctx.client.clone();
    let roles: Vec<(RoleId, String)> = list.iter().map(|r| (r.id, r.name.clone())).collect();
    let button = if pending.as_ref().is_some_and(|p| p.uncertain) {
        Button::new("panel-retry", t("admin.bot.rolePanel.retry"))
            .size(ButtonSize::SettingsRow)
            .disabled(busy)
            .on_click(move |_, _w, cx| publish(w, community, client.clone(), &roles, true, cx))
    } else {
        Button::new(
            "panel-publish",
            if busy {
                t("admin.bot.rolePanel.publishing")
            } else {
                t("settingsRedesign.selfRoles.post")
            },
        )
        .size(ButtonSize::SettingsRow)
        .variant(ButtonVariant::Accent)
        .disabled(!enabled || pending.is_some() || busy)
        .on_click(move |_, _w, cx| publish(w, community, client.clone(), &roles, false, cx))
    };
    // The setup caveat is the action row's hint, the first that applies (a panel needs the Bot before a channel); a
    // publication's progress takes its place.
    let caveat = if !enabled {
        Some(t("admin.bot.rolePanel.requiresBot").to_owned())
    } else if channels.is_empty() {
        Some(t("admin.bot.rolePanel.noChannels").to_owned())
    } else {
        None
    };
    let mut post = SettingsRow::new("panel-post", t("settingsRedesign.selfRoles.post"))
        .layout(Layout::ActionOnly)
        .child(crate::tracked_box("panel-publish", button));
    if let Some(hint) = notice.or(caveat) {
        post = post.hint(hint);
    }
    rows.push(post.into_any_element());
    SettingsGroup::new(
        "self-roles-panel",
        t("settingsRedesign.selfRoles.group.panel"),
    )
    .note(t("settingsRedesign.selfRoles.panelNote"))
    .card(rows)
    .footnote(t("settingsRedesign.selfRoles.reactionHint"))
    .into_any_element()
}

/// SelfRolesSection.tsx `publishPanel`: the roles with an emoji, into the chosen channel; a Retry resends the pending
/// request with its own id.
fn publish(
    w: WindowId,
    community: CommunityId,
    client: Option<Rc<Client>>,
    roles: &[(RoleId, String)],
    retry: bool,
    cx: &mut App,
) {
    if ui(w, cx).busy || (ui(w, cx).pending.is_some() && !retry) {
        return;
    }
    let current = match ui(w, cx).pending.clone() {
        Some(p) if retry => p,
        _ => {
            let options: Vec<PanelOption> = roles
                .iter()
                .filter_map(|(id, name)| {
                    let input = ui(w, cx).emojis.get(id)?.clone();
                    let emoji = input.read(cx).value().trim().to_owned();
                    (!emoji.is_empty()).then(|| PanelOption {
                        emoji,
                        role: *id,
                        name: name.clone(),
                    })
                })
                .collect();
            let Some(channel) = ui(w, cx).channel else {
                ui(w, cx).error = Some(t("admin.bot.rolePanel.invalid").to_owned());
                cx.refresh_windows();
                return;
            };
            if !panel_valid(&options) {
                ui(w, cx).error = Some(t("admin.bot.rolePanel.invalid").to_owned());
                cx.refresh_windows();
                return;
            }
            Pending {
                request_id: request_id(),
                channel,
                options,
                uncertain: false,
            }
        }
    };
    // What is missing is said before anything goes; without a client nothing goes.
    let Some(client) = client else { return };
    {
        let u = ui(w, cx);
        u.busy = true;
        u.error = None;
        u.pending = Some(Pending {
            uncertain: false,
            ..current.clone()
        });
        u.notice = Some(t("admin.bot.rolePanel.pending").to_owned());
    }
    cx.refresh_windows();
    let job = client.role_panels().publish_job(
        community,
        current.channel,
        current.options.clone(),
        current.request_id,
    );
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| {
            let u = ui(w, cx);
            if u.community != Some(community) {
                return;
            }
            u.busy = false;
            match answer {
                Ok(()) => {
                    u.pending = None;
                    u.notice = Some(t("admin.bot.rolePanel.published").to_owned());
                }
                Err(PanelError::Uncertain { .. }) => {
                    u.pending = Some(Pending {
                        uncertain: true,
                        ..current
                    });
                    u.notice = Some(t("admin.bot.rolePanel.uncertain").to_owned());
                }
                Err(PanelError::Invalid) => {
                    u.pending = None;
                    u.notice = None;
                    u.error = Some(t("admin.bot.rolePanel.invalid").to_owned());
                }
                Err(PanelError::Refused(code) | PanelError::Status(code)) => {
                    u.pending = None;
                    u.notice = None;
                    u.error = Some(tf("admin.bot.rolePanel.error", &[("code", &code)]));
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// w2-bot-review I-B3: while a configure or select is in flight both boxes are disabled and a second one is
    /// dropped, so no click is built from the approved list the first one is changing; its answer enables them again.
    #[gpui::test]
    fn the_boxes_are_disabled_while_a_save_is_in_flight(cx: &mut gpui::TestAppContext) {
        let w = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        cx.update(|cx| {
            assert!(!boxes_disabled(w, cx));
            assert!(begin_roles(w, cx));
            assert!(boxes_disabled(w, cx), "in flight");
            assert!(!begin_roles(w, cx), "a second save waits for the first");
            end_roles(w, cx);
            assert!(!boxes_disabled(w, cx), "answered");
            ui(w, cx).busy = true;
            assert!(boxes_disabled(w, cx), "a panel publish");
        });
    }
}
