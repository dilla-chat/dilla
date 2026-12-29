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

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use dilla_client::Client;
use dilla_client::features::role_panels::{PanelError, PanelOption, panel_valid};
use dilla_client::features::roles::{request_id, self_role_candidates};
use dilla_client::state::roles::{RoleId, RoleSummary};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use gpui::{
    AnyElement, App, AppContext as _, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window, WindowId, div,
};
use gpui_component::input::InputState;

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Layout, SettingsRow};
use dilla_desktop_ui::components::settings::states::{EmptyCard, SAVED_SHOWN, Skeleton};
use dilla_desktop_ui::components::text_field::SmallField;
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, settings, text};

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
    /// The newest state and client the section drew with: a change is built from them when it goes.
    state: Option<Arc<AppState>>,
    client: Option<Rc<Client>>,
    /// The page's own read after a change failed: the next change reads the list first.
    stale: bool,
    /// Changes asked while another was on its way: sent, in order, from the first draw after it answers (that draw has
    /// the newest list), one switch's latest ask only.
    queued: VecDeque<(CommunityId, Change)>,
    /// The change on its way answered: the next draw sends the oldest queued one.
    drain: bool,
    /// What Post role panel found missing, with the reactions and channel it was said for: shown in the Post row
    /// until either changes.
    missing: Option<(String, Vec<String>, Option<ChannelId>)>,
    /// When a panel was last published: "published" shows as long as "Saved" does elsewhere.
    published_at: Option<Instant>,
    /// Tests: the changes are written here instead of being sent.
    #[cfg(feature = "test-hooks")]
    calls: Option<Rc<std::cell::RefCell<Vec<String>>>>,
    /// Tests: the changes on their way, finished by [`answer_for_tests`].
    #[cfg(feature = "test-hooks")]
    answers: VecDeque<ChangeAnswer>,
    /// Tests: the panel publication on its way, finished by [`answer_publish_for_tests`].
    #[cfg(feature = "test-hooks")]
    publish_answer: Option<PublishAnswer>,
}

/// What finishes a change once its answer is in (`Ok(read)`: whether the page's own read after it landed).
#[cfg(feature = "test-hooks")]
type ChangeAnswer = Box<dyn FnOnce(Result<bool, String>, &mut App)>;

/// What finishes a panel publication once its answer is in.
#[cfg(feature = "test-hooks")]
type PublishAnswer = Box<dyn FnOnce(Result<(), PanelError>, &mut App)>;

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

/// A self-role change as the person asked it: one role offered or not, or my own choice of one role. The list a
/// configure sends is built when it goes, from the newest list (a retry too), so a change made meanwhile stays.
#[derive(Clone, Copy, Debug)]
enum Change {
    Offer(RoleId, bool),
    Select(RoleId, bool),
}

impl Change {
    fn row(self) -> settings_status::RowKey {
        match self {
            Change::Offer(id, _) => row_key("offer", &id),
            Change::Select(id, _) => row_key("mine", &id),
        }
    }

    fn on(self) -> bool {
        match self {
            Change::Offer(_, on) | Change::Select(_, on) => on,
        }
    }
}

/// The approved roles `approved` with `id` offered or not.
fn offered(approved: &[RoleId], id: RoleId, on: bool) -> Vec<RoleId> {
    let mut next: Vec<RoleId> = approved.iter().copied().filter(|x| *x != id).collect();
    if on {
        next.push(id);
    }
    next
}

/// Tests (feature `test-hooks`): window `w`'s self-role changes and panel publications are written to `calls`
/// (`configure <hex>,<hex>`, `select <hex> on|off`, `publish <n>`; `read` first when the list is read again) instead of being sent, each waiting for
/// [`answer_for_tests`] or [`answer_publish_for_tests`].
#[cfg(feature = "test-hooks")]
pub fn record_calls_for_tests(
    w: WindowId,
    calls: Rc<std::cell::RefCell<Vec<String>>>,
    cx: &mut App,
) {
    ui(w, cx).calls = Some(calls);
}

/// Tests (feature `test-hooks`): window `w`'s Self-service roles hear `role` offered (`on`) or not, as a click on its
/// switch that lands before the switches are drawn off.
#[cfg(feature = "test-hooks")]
pub fn offer_for_tests(w: WindowId, community: CommunityId, role: RoleId, on: bool, cx: &mut App) {
    send_change(w, community, Change::Offer(role, on), cx);
}

/// Tests (feature `test-hooks`): answers window `w`'s oldest change on its way: `Ok(read)` landed (and whether the
/// page's read after it did), `Err(code)` failed. Returns whether one was waiting.
#[cfg(feature = "test-hooks")]
pub fn answer_for_tests(w: WindowId, answer: Result<bool, &str>, cx: &mut App) -> bool {
    let Some(finish) = ui(w, cx).answers.pop_front() else {
        return false;
    };
    finish(answer.map_err(str::to_owned), cx);
    true
}

/// Tests (feature `test-hooks`): answers window `w`'s panel publication on its way (`ok`, or refused as invalid).
#[cfg(feature = "test-hooks")]
pub fn answer_publish_for_tests(w: WindowId, ok: bool, cx: &mut App) -> bool {
    let Some(finish) = ui(w, cx).publish_answer.take() else {
        return false;
    };
    finish(if ok { Ok(()) } else { Err(PanelError::Invalid) }, cx);
    true
}

/// Sends one self-role change: while another is on its way it waits its turn (the switches are off meanwhile); its
/// row then says Saved, or that it is back to on or off with Try again.
fn send_change(w: WindowId, community: CommunityId, change: Change, cx: &mut App) {
    // A change for a server these settings no longer show goes nowhere.
    if ui(w, cx).community != Some(community) {
        return;
    }
    // The queue waiting for its draw goes first (checked before `begin_roles`, which would mark the roles busy).
    if ui(w, cx).drain || !begin_roles(w, cx) {
        let row = change.row();
        let queue = &mut ui(w, cx).queued;
        queue.retain(|(_, c)| c.row() != row);
        queue.push_back((community, change));
        return;
    }
    cx.refresh_windows();
    let approved = live_approved(w, community, cx);
    let stale = ui(w, cx).stale;
    let finish = move |answer: Result<bool, String>, cx: &mut App| {
        finish_change(w, community, change, answer, cx);
    };
    #[cfg(feature = "test-hooks")]
    if let Some(calls) = ui(w, cx).calls.clone() {
        if stale {
            calls.borrow_mut().push("read".to_owned());
        }
        calls.borrow_mut().push(match change {
            Change::Offer(id, on) => format!(
                "configure {}",
                offered(&approved, id, on)
                    .iter()
                    .map(|r| hex(r))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            Change::Select(id, on) => {
                format!("select {} {}", hex(&id), if on { "on" } else { "off" })
            }
        });
        ui(w, cx).answers.push_back(Box::new(finish));
        return;
    }
    let Some(client) = ui(w, cx).client.clone() else {
        end_roles(w, cx);
        return;
    };
    let job = client.roles().run(move |r| async move {
        // The page's last read failed: read the list again before building on it.
        let approved = if stale {
            r.load_self_roles(community)
                .await?
                .iter()
                .map(|s| s.id)
                .collect()
        } else {
            approved
        };
        match change {
            Change::Offer(id, on) => {
                r.configure_self_roles(community, &offered(&approved, id, on))
                    .await?;
            }
            Change::Select(id, on) => {
                r.select_self_role(community, id, on, request_id()).await?;
            }
        }
        // The client reads the list after a change but does not say whether that read landed: the page reads it
        // itself, and a failed read marks the page stale.
        Ok(r.load_self_roles(community).await.is_ok())
    });
    cx.spawn(async move |cx| {
        let answer = job.await.map_err(|e| e.code);
        cx.update(|cx| finish(answer, cx));
    })
    .detach();
}

/// The approved list as it is now: the client's own state when there is a client, else the newest the section drew.
fn live_approved(w: WindowId, community: CommunityId, cx: &mut App) -> Vec<RoleId> {
    let state = match ui(w, cx).client.clone() {
        Some(client) => Some(client.state().borrow().clone()),
        None => ui(w, cx).state.clone(),
    };
    state
        .as_ref()
        .and_then(|s| s.roles.self_roles.get(&community))
        .map(|l| l.iter().map(|r| r.id).collect())
        .unwrap_or_default()
}

/// Sends the oldest queued change, from a draw after the last one answered (so `ui.state` is the newest list).
fn drain_queue(w: WindowId, cx: &mut App) {
    if !std::mem::take(&mut ui(w, cx).drain) {
        return;
    }
    if let Some((c, next)) = ui(w, cx).queued.pop_front() {
        send_change(w, c, next, cx);
    }
}

/// A change answered: its row says so, and a change asked meanwhile goes on the next draw.
fn finish_change(
    w: WindowId,
    community: CommunityId,
    change: Change,
    answer: Result<bool, String>,
    cx: &mut App,
) {
    end_roles(w, cx);
    match answer {
        Ok(read) => {
            ui(w, cx).stale = !read;
            settings_status::mark_saved(w, change.row(), cx);
        }
        Err(_) => {
            let previous = t(if change.on() {
                "settingsRedesign.row.off"
            } else {
                "settingsRedesign.row.on"
            });
            let again: settings_status::Retry =
                Rc::new(move |_w, cx| send_change(w, community, change, cx));
            settings_status::mark_failed(w, change.row(), previous.into(), again, cx);
        }
    }
    if !ui(w, cx).queued.is_empty() {
        ui(w, cx).drain = true;
    }
    cx.refresh_windows();
}

/// A role's colour dot before its name: the role's colour, `--fg-2` for none.
fn dot(colour: u32) -> gpui::Hsla {
    if colour == 0 {
        color::FG_2
    } else {
        gpui::rgb(colour).into()
    }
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
    group: &'static str,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let key = row_key(list, &id);
    SettingsRow::new(key.1.clone(), name.to_owned())
        .dot(dot(colour))
        .status(settings_status::status(w, key.clone(), cx))
        .child(
            Toggle::new(
                SharedString::from(format!("{}-switch", key.1)),
                name.to_owned(),
                on,
            )
            .disabled(disabled)
            // A row switch: its target padding hangs outside the row, so the track ends on the row's edge (server-06).
            .fit(Fit::Row)
            // The same role is in both lists: its group tells the two switches apart.
            .description(group)
            .on_change(on_change),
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
    ui(w, cx).state = Some(state.clone());
    ui(w, cx).client = ctx.client.clone();
    drain_queue(w, cx);
    let access = state.roles.access_of(community);
    let head = section_head(
        t("settingsRedesign.nav.group.people"),
        crate::screens::settings_map::label(SectionId::Server(ServerSection::SelfRoles), false),
        t("settingsRedesign.selfRoles.intro"),
    );
    let mut page = Section::new(head);
    let Some(list) = state.roles.self_roles.get(&community).cloned() else {
        let page = match super::roles_not_loaded("self-roles-error", w, "self", community, cx) {
            Some(failed) => page.block(failed),
            None => page.block(Skeleton::new(
                "self-roles-loading",
                2,
                t("admin.bot.loading"),
            )),
        };
        return page.into_div().id("settings-self-roles").into_any_element();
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
                let id = r.id;
                role_row(
                    w,
                    "mine",
                    r.id,
                    &r.name,
                    colour_of(&r.id),
                    r.self_selected,
                    busy,
                    t("settingsRedesign.selfRoles.group.yours"),
                    move |on, _w, cx| send_change(w, community, Change::Select(id, on), cx),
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
                let id = r.id;
                role_row(
                    w,
                    "offer",
                    r.id,
                    &r.name,
                    r.color,
                    approved.contains(&r.id),
                    busy,
                    t("settingsRedesign.selfRoles.group.offer"),
                    move |on, _w, cx| send_change(w, community, Change::Offer(id, on), cx),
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
    let known = state.roles.roles_of(community);
    let colour_of = |id: &RoleId| known.iter().find(|k| k.id == *id).map_or(0, |k| k.color);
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
        // server-06-selfroles.png: a row with its reaction says what the field is; an empty one, that it is skipped.
        let hint = if input.read(cx).value().trim().is_empty() {
            t("settingsRedesign.selfRoles.reactionHint")
        } else {
            t("settingsRedesign.selfRoles.reaction")
        };
        rows.push(
            SettingsRow::new(
                SharedString::from(format!("panel-emoji-{}", hex(&role.id))),
                role.name.clone(),
            )
            .dot(dot(colour_of(&role.id)))
            .hint(hint)
            .child(
                div()
                    .debug_selector({
                        let selector = format!("self-roles-reaction-{}", hex(&role.id));
                        move || selector.clone()
                    })
                    .w(settings::SMALL_FIELD_W)
                    .child(
                        SmallField::new(
                            SharedString::from(format!("panel-emoji-{}-field", hex(&role.id))),
                            &input,
                            tf(
                                "botCommand.rolepanel.emojiFor",
                                &[("role", role.name.as_str())],
                            ),
                            settings::SMALL_FIELD_W,
                        )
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
    rows.push(crate::screens::settings_reveal::anchored(
        "self-roles-channel",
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
            ),
    ));
    let (busy, pending, notice, published_at) = {
        let u = ui(w, cx);
        (u.busy, u.pending.clone(), u.notice.clone(), u.published_at)
    };
    // What Post found missing shows until the reactions or the channel change.
    let now_typed = typed(w, list, cx);
    let missing = ui(w, cx)
        .missing
        .clone()
        .filter(|(_, typed_then, channel_then)| {
            *typed_then == now_typed && *channel_then == ui(w, cx).channel
        })
        .map(|(text, ..)| text);
    if missing.is_none() {
        ui(w, cx).missing = None;
    }
    let published = published_at
        .filter(|at| {
            cx.background_executor()
                .now()
                .saturating_duration_since(*at)
                < SAVED_SHOWN
        })
        .map(|_| t("admin.bot.rolePanel.published").to_owned());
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
    // The publication on its way, then a fresh "published", then what is missing, then the setup caveat.
    let progress = notice.filter(|_| pending.is_some());
    if let Some(hint) = progress.or(published).or(missing).or(caveat) {
        post = post.hint(hint);
    }
    rows.push(post.into_any_element());
    SettingsGroup::new(
        "self-roles-panel",
        t("settingsRedesign.selfRoles.group.panel"),
    )
    .note(t("settingsRedesign.selfRoles.panelNote"))
    .card(rows)
    .into_any_element()
}

/// The reactions typed for `list`'s roles, in its order.
fn typed(w: WindowId, list: &[dilla_client::state::roles::SelfRole], cx: &mut App) -> Vec<String> {
    list.iter()
        .map(|r| {
            ui(w, cx)
                .emojis
                .get(&r.id)
                .cloned()
                .map(|i| i.read(cx).value().trim().to_owned())
                .unwrap_or_default()
        })
        .collect()
}

/// SelfRolesSection.tsx `publishPanel`: the roles with a reaction, into the chosen channel; a Retry resends the pending
/// request with its own id. What is missing is said in the Post row first: the channel, then a reaction.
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
            let channel = ui(w, cx).channel;
            let problem = if channel.is_none() {
                Some("settingsRedesign.selfRoles.missing.channel")
            } else if options.is_empty() {
                Some("settingsRedesign.selfRoles.missing.reaction")
            } else if !panel_valid(&options) {
                Some("admin.bot.rolePanel.invalid")
            } else {
                None
            };
            if let Some(key) = problem {
                let typed_now: Vec<String> = roles
                    .iter()
                    .map(|(id, _)| {
                        ui(w, cx)
                            .emojis
                            .get(id)
                            .cloned()
                            .map(|i| i.read(cx).value().trim().to_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                ui(w, cx).missing = Some((t(key).to_owned(), typed_now, channel));
                cx.refresh_windows();
                return;
            }
            let Some(channel) = channel else { return };
            Pending {
                request_id: request_id(),
                channel,
                options,
                uncertain: false,
            }
        }
    };
    #[cfg(feature = "test-hooks")]
    let testing = ui(w, cx).calls.clone();
    #[cfg(not(feature = "test-hooks"))]
    let testing: Option<()> = None;
    if client.is_none() && testing.is_none() {
        return;
    }
    {
        let u = ui(w, cx);
        u.busy = true;
        u.error = None;
        u.missing = None;
        u.published_at = None;
        u.pending = Some(Pending {
            uncertain: false,
            ..current.clone()
        });
        u.notice = Some(t("admin.bot.rolePanel.pending").to_owned());
    }
    cx.refresh_windows();
    let finish = {
        let current = current.clone();
        move |answer: Result<(), PanelError>, cx: &mut App| {
            published(w, community, current, answer, cx);
        }
    };
    #[cfg(feature = "test-hooks")]
    if let Some(calls) = testing {
        calls
            .borrow_mut()
            .push(format!("publish {}", current.options.len()));
        ui(w, cx).publish_answer = Some(Box::new(finish));
        return;
    }
    let Some(client) = client else { return };
    let job = client.role_panels().publish_job(
        community,
        current.channel,
        current.options.clone(),
        current.request_id,
    );
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| finish(answer, cx));
    })
    .detach();
}

/// A panel publication answered: "published" for as long as "Saved" shows elsewhere, Retry for an answer that did not
/// come, or why it was refused.
fn published(
    w: WindowId,
    community: CommunityId,
    current: Pending,
    answer: Result<(), PanelError>,
    cx: &mut App,
) {
    let now = cx.background_executor().now();
    let u = ui(w, cx);
    if u.community != Some(community) {
        return;
    }
    u.busy = false;
    match answer {
        Ok(()) => {
            u.pending = None;
            u.notice = None;
            u.published_at = Some(now);
            // Drawn again once it has faded.
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SAVED_SHOWN).await;
                cx.update(|cx| cx.refresh_windows());
            })
            .detach();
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// w2-bot-review I-B3: while a configure or select is in flight both boxes are disabled and a second one waits its
    /// turn (`send_change` queues it), so no click is built from the approved list the first one is changing; its answer
    /// enables them again.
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

    /// Review (Task 19, 2): a change asked while another is on its way waits its turn and goes on the first draw after
    /// the first answers, its list built from the list as it is then.
    #[cfg(feature = "test-hooks")]
    #[gpui::test]
    fn a_change_asked_while_busy_waits_its_turn(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::roles::SelfRole;
        let w = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let community = CommunityId([1; 16]);
        let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
        let list = |ids: &[RoleId]| {
            let mut s = AppState::default();
            s.roles.self_roles.insert(
                community,
                ids.iter()
                    .map(|id| SelfRole {
                        id: *id,
                        name: String::new(),
                        position: 0,
                        self_selected: false,
                    })
                    .collect(),
            );
            Some(Arc::new(s))
        };
        cx.update(|cx| {
            ui(w, cx).community = Some(community);
            ui(w, cx).calls = Some(calls.clone());
            ui(w, cx).state = list(&[[1; 16]]);
            send_change(w, community, Change::Offer([2; 16], true), cx);
            send_change(w, community, Change::Offer([3; 16], true), cx);
            assert_eq!(calls.borrow().len(), 1, "the second waits");
            // The first landed and the list now holds it.
            ui(w, cx).state = list(&[[1; 16], [2; 16]]);
            assert!(answer_for_tests(w, Ok(true), cx));
            assert_eq!(calls.borrow().len(), 1, "it goes on the next draw");
            drain_queue(w, cx);
            assert_eq!(
                calls.borrow().last().cloned(),
                Some(format!(
                    "configure {},{},{}",
                    hex(&[1; 16]),
                    hex(&[2; 16]),
                    hex(&[3; 16])
                )),
                "built from the list as it is then"
            );
        });
    }
}
