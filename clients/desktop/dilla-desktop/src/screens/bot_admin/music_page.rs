//! Server settings, Music (`BotSection` page `music`, `MusicProviderStatus.tsx`): who can DJ, the YouTube provider's status
//! with Check again, the last music starts, and the defaults that save as they are picked: the volume and how long the Bot
//! stays in voice when idle.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use dilla_client::features::bot_admin::{BotAdmin, provider_is_stale};
use dilla_client::state::CommunityId;
use dilla_client::state::bot_admin::{
    Installation, MUSIC_IDLE_MINUTES, MUSIC_VOLUMES, ProviderSetup, ProviderStatusState,
};
use dilla_client::{Client, ClientError};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::{Banner, BannerTone, SettingsGroup};
use dilla_desktop_ui::components::settings::row::{Layout, SettingsRow};
use dilla_desktop_ui::components::tag::{SettingsTag, TagTone};
use dilla_desktop_ui::components::{Button, ButtonSize};
use dilla_desktop_ui::tokens::settings;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div,
};

use super::bot_page::{DraftAsks, draft_failed, error_line, publish_draft, recorded, take_asks};
use crate::screens::settings_reveal::RevealTarget;
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use dilla_client::state::roles::{CommunityAccess, RoleId, RoleSummary};

/// The provider row's hint (`youtubeHint`): what the status is, as the person reads it.
pub fn provider_hint(
    state: &ProviderStatusState,
    authorised: bool,
    installation: bool,
    now_s: u64,
) -> &'static str {
    let stale =
        matches!(state, ProviderStatusState::Known(s) if provider_is_stale(s.observed_at, now_s));
    // No installation to ask (or no manager to ask for): the page never sends the read, so it stands "unavailable".
    if !authorised || !installation {
        return "workspace.providers.unavailable";
    }
    let busy = matches!(state, ProviderStatusState::Loading);
    if busy {
        return "workspace.providers.loading";
    }
    if stale {
        return "workspace.providers.stale";
    }
    match state {
        _ if !authorised || matches!(state, ProviderStatusState::Unavailable) => {
            "workspace.providers.unavailable"
        }
        ProviderStatusState::Partial => "workspace.providers.partial",
        ProviderStatusState::Known(s) => match s.youtube_playback {
            ProviderSetup::Configured => "serverSettings.music.youtubeReady",
            ProviderSetup::MissingRequirements => "serverSettings.music.youtubeMissing",
            ProviderSetup::Unknown => "serverSettings.music.youtubeUnknown",
        },
        _ => "serverSettings.music.youtubeUnknown",
    }
}

pub struct MusicPage {
    ctx: SlotCx,
    requested: Option<CommunityId>,
    error: Option<String>,
    /// The volume and idle minutes picked and not saved yet: one draft, saved by the settings footer.
    edited: Option<(u8, u8)>,
    /// The draft's save is on its way.
    saving: bool,
    asks: Rc<std::cell::RefCell<DraftAsks>>,
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl MusicPage {
    pub fn new(ctx: SlotCx) -> Self {
        Self {
            ctx,
            requested: None,
            error: None,
            edited: None,
            saving: false,
            asks: Rc::default(),
        }
    }

    pub fn set_ctx(&mut self, ctx: SlotCx) {
        self.ctx = ctx;
    }

    fn client(&self) -> Option<Rc<Client>> {
        self.ctx.client.clone()
    }

    fn admin(&self) -> Option<BotAdmin> {
        self.client().map(|c| c.bot_admin())
    }

    fn installation(&self) -> Option<Installation> {
        let community = self.ctx.community?;
        self.ctx
            .state
            .bot_admin
            .installation
            .get(&community)
            .cloned()
    }

    fn is_manager(&self) -> bool {
        super::is_manager(&self.ctx)
    }

    /// The clock the page reads: the fixture's frozen one, else the device's.
    fn now(&self) -> u64 {
        self.ctx.clock.now()
    }

    fn ensure_loaded(&mut self) {
        let Some(community) = self.ctx.community else {
            return;
        };
        if self.requested == Some(community) {
            return;
        }
        self.requested = Some(community);
        if let Some(admin) = self.admin() {
            drop(admin.refresh_installation(community));
            drop(admin.refresh_status(community));
        }
    }

    fn check_provider(&mut self) {
        let (Some(admin), Some(community), Some(installation)) =
            (self.admin(), self.ctx.community, self.installation())
        else {
            return;
        };
        drop(admin.refresh_provider_status(community, installation.id, now_s()));
    }

    /// The footer's Save: the volume and idle minutes in one call.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((volume, idle)) = self.edited else {
            return;
        };
        if let Some(answer) = recorded(|| format!("music {volume} {idle}"), cx) {
            self.saved(answer);
            return;
        }
        let (Some(admin), Some(community), Some(installation)) =
            (self.admin(), self.ctx.community, self.installation())
        else {
            self.saved(Err(ClientError::Stopped));
            return;
        };
        self.error = None;
        self.saving = true;
        let rx = admin.set_music_settings(community, installation.id, volume, idle);
        cx.spawn_in(window, async move |this, cx| {
            let answer: Result<Installation, ClientError> =
                rx.await.unwrap_or(Err(ClientError::Stopped));
            let _ = this.update(cx, |this, cx| {
                this.saved(answer.map(|_| ()));
                cx.notify();
            });
        })
        .detach();
    }

    fn saved(&mut self, answer: Result<(), ClientError>) {
        self.saving = false;
        match answer {
            Ok(()) => {
                self.edited = None;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(error_line(&e));
                draft_failed(&self.ctx);
            }
        }
    }
}

/// BotSection.tsx `djRoles`: the roles whose allow holds Control music, in the order the roles slice lists them.
pub fn dj_roles(roles: &[RoleSummary]) -> Vec<&RoleSummary> {
    roles
        .iter()
        .filter(|r| r.allow & dilla_client::features::roles::perm::CONTROL_MUSIC != 0)
        .collect()
}

/// The Who-can-DJ row's hint: the DJ roles by name (@everyone as `roles.everyone`), or that none has the permission.
pub fn dj_hint(roles: &[RoleSummary], access: &CommunityAccess) -> String {
    hint_of(&dj_names(roles, access))
}

/// The DJ roles with the names their chips show (@everyone as `roles.everyone`).
fn dj_names(roles: &[RoleSummary], access: &CommunityAccess) -> Vec<(RoleId, String)> {
    dj_roles(roles)
        .iter()
        .map(|r| {
            let name = if Some(r.id) == access.everyone_id {
                t("roles.everyone").to_owned()
            } else {
                r.name.clone()
            };
            (r.id, name)
        })
        .collect()
}

/// The Who-can-DJ hint for these DJ roles.
fn hint_of(dj: &[(RoleId, String)]) -> String {
    if dj.is_empty() {
        return t("serverSettings.music.djNone").to_owned();
    }
    let names = dj
        .iter()
        .map(|(_, name)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    tf("serverSettings.music.djRoles", &[("roles", &names)])
}

/// BotSection.tsx `editDjRoles`: the role Edit in Roles opens, the first DJ role that is not @everyone (else @everyone).
pub fn dj_role_to_open(roles: &[RoleSummary], access: &CommunityAccess) -> Option<RoleId> {
    let dj = dj_roles(roles);
    dj.iter()
        .find(|r| Some(r.id) != access.everyone_id)
        .or(dj.first())
        .map(|r| r.id)
}

impl Render for MusicPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let _ = window;
        self.ensure_loaded();
        let community = self.ctx.community;
        let manager = self.is_manager();
        let installation = self.installation();
        let bot = community.map_or_else(
            || t("serverSettings.bot.fallbackName").to_owned(),
            |id| super::community_bot_name(&self.ctx.state, id),
        );

        // The settings guard's asks first, so the flags published below are the page's after them.
        let (save_asked, reset_asked) = take_asks(&self.asks);
        if reset_asked {
            self.edited = None;
            self.error = None;
        }
        if save_asked {
            self.save(window, cx);
        }
        let saved_volume = installation.as_ref().map_or(50, |i| i.music_volume);
        let saved_idle = installation.as_ref().map_or(15, |i| i.music_idle_minutes);
        let (volume, idle) = self.edited.unwrap_or((saved_volume, saved_idle));
        let dirty = self.edited.is_some_and(|e| e != (saved_volume, saved_idle));
        publish_draft(
            &self.ctx,
            &self.asks,
            dirty,
            self.saving,
            manager && installation.is_some(),
        );

        let provider = community
            .and_then(|id| self.ctx.state.bot_admin.provider.get(&id))
            .cloned()
            .unwrap_or_default();
        let now = self.now();
        let known_now = match &provider {
            ProviderStatusState::Known(s) if !provider_is_stale(s.observed_at, now) => {
                Some(s.youtube_playback)
            }
            _ => None,
        };
        let hint = provider_hint(&provider, manager, installation.is_some(), now);
        let busy =
            manager && matches!(provider, ProviderStatusState::Loading) && installation.is_some();
        let starts = community
            .and_then(|id| self.ctx.state.bot_admin.music_starts.get(&id))
            .cloned();

        // Who can DJ: the roles with Control music as chips, edited in Roles.
        let (dj_hint, dj_open, dj_names) = community.map_or_else(
            || {
                (
                    t("serverSettings.music.djNone").to_owned(),
                    None,
                    Vec::new(),
                )
            },
            |id| {
                let roles = self.ctx.state.roles.roles_of(id);
                let access = self.ctx.state.roles.access_of(id);
                let names = dj_names(roles, &access);
                (hint_of(&names), dj_role_to_open(roles, &access), names)
            },
        );
        let chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(settings::CONTROL_GAP)
            .children(dj_names.into_iter().map(|(role, name)| {
                // Keyed by the role's id: two roles may share a name.
                let key = format!("music-dj-chip-{}", super::bot_page::hex(&role));
                let selector = key.clone();
                div()
                    .debug_selector(move || selector.clone())
                    .child(SettingsTag::new(
                        SharedString::from(key),
                        name,
                        TagTone::Neutral,
                    ))
            }));
        let dj =
            SettingsGroup::new("music-dj-group", t("settingsRedesign.music.group.dj")).card(vec![
                crate::screens::settings_reveal::anchored(
                    "music-dj",
                    SettingsRow::new("music-dj", t("settingsRedesign.music.djLabel"))
                        .hint(dj_hint)
                        .child(chips)
                        .child(
                            Button::new("music-dj-edit", t("settingsRedesign.bot.editInRoles"))
                                .size(ButtonSize::SettingsRow)
                                .on_click(move |_, window, cx| {
                                    // Roles, with the first DJ role open in its editor; a draft here asks first.
                                    if let Some(role) = dj_open {
                                        crate::screens::members::roles::select_role(
                                            window.window_handle().window_id(),
                                            role,
                                            cx,
                                        );
                                    }
                                    crate::screens::server_settings::open_section(
                                        crate::router::ServerSection::Roles,
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                ),
            ]);

        // Playback: the volume and the idle minutes, one draft.
        // Held until the Bot is ready (state 3): the settings go to a running Bot.
        let held = !manager || installation.as_ref().is_none_or(|i| i.state != 3) || self.saving;
        let volume_options: Vec<(String, String)> = MUSIC_VOLUMES
            .iter()
            .map(|v| {
                (
                    v.to_string(),
                    t(&format!("settingsRedesign.music.volume.{v}")).to_owned(),
                )
            })
            .collect();
        let idle_options: Vec<(String, String)> = MUSIC_IDLE_MINUTES
            .iter()
            .map(|v| {
                (
                    v.to_string(),
                    t(&format!("settingsRedesign.music.idle.{v}")).to_owned(),
                )
            })
            .collect();
        let pick = |options: Vec<(String, String)>,
                    id: &'static str,
                    value: u8,
                    volume_row: bool,
                    label: &'static str| {
            let this = cx.entity();
            let pairs: Vec<(&str, &str)> = options
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            Segmented::new(id, &pairs, value.to_string())
                .settings()
                // Named by its row's label for a screen reader.
                .label(t(label))
                .disabled(held)
                .on_change(move |value, _, cx| {
                    let Ok(v) = value.parse::<u8>() else { return };
                    this.update(cx, |page, cx| {
                        let (vol, idle) = page.edited.unwrap_or_else(|| {
                            page.installation()
                                .map_or((50, 15), |i| (i.music_volume, i.music_idle_minutes))
                        });
                        page.edited = Some(if volume_row { (v, idle) } else { (vol, v) });
                        cx.notify();
                    });
                })
        };
        let mut playback =
            SettingsGroup::new("music-playback", t("settingsRedesign.music.group.playback")).card(
                vec![
                    crate::screens::settings_reveal::anchored(
                        "music-volume",
                        SettingsRow::new("music-volume", t("serverSettings.music.volume"))
                            .hint(t("serverSettings.music.volumeHint"))
                            .child(pick(
                                volume_options,
                                "music-volume-choice",
                                volume,
                                true,
                                "serverSettings.music.volume",
                            )),
                    ),
                    crate::screens::settings_reveal::anchored(
                        "music-idle",
                        SettingsRow::new("music-idle", t("serverSettings.music.idle"))
                            .hint(tf("settingsRedesign.music.idleHint", &[("bot", &bot)]))
                            .child(pick(
                                idle_options,
                                "music-idle-choice",
                                idle,
                                false,
                                "serverSettings.music.idle",
                            )),
                    ),
                ],
            );
        if let Some(error) = &self.error {
            playback = playback.footnote(error.clone());
        }

        // Sources: YouTube and the last music starts.
        let mut sources: Vec<AnyElement> = Vec::new();
        {
            let this = cx.entity();
            let mut row =
                SettingsRow::new("music-provider-youtube", t("serverSettings.music.youtube"))
                    .hint(t(hint));
            if known_now == Some(ProviderSetup::Configured) {
                row = row.tag(t("serverSettings.music.youtubeTag"));
            }
            sources.push(
                row.child(
                    Button::new("music-provider-check", t("serverSettings.music.checkAgain"))
                        .size(ButtonSize::SettingsRow)
                        .disabled(!manager || installation.is_none() || busy)
                        .on_click(move |_: &ClickEvent, _, cx| {
                            this.update(cx, |page, _| page.check_provider());
                        }),
                )
                .into_any_element(),
            );
        }
        if let Some(starts) = starts {
            let mut row = SettingsRow::new("music-start-timings", t("bot.music.timings"))
                .layout(Layout::Stacked);
            if starts.is_empty() {
                row = row.hint(t("bot.music.noStarts"));
            } else {
                row = row.child(
                    div()
                        .flex()
                        .flex_col()
                        .children(starts.iter().enumerate().map(|(i, s)| {
                            let key = if s.cold {
                                "bot.music.startCold"
                            } else {
                                "bot.music.start"
                            };
                            div().id(("music-start", i)).child(SharedString::from(tf(
                                key,
                                &[("ms", &s.first_frame_ms.to_string())],
                            )))
                        })),
                );
            }
            sources.push(crate::screens::settings_reveal::anchored(
                "music-starts",
                row,
            ));
        }
        let sources = RevealTarget::block(
            "music-providers",
            SettingsGroup::new("music-sources", t("settingsRedesign.music.group.sources"))
                .card(sources),
        );

        let mut page = Section::new(section_head(
            t("settingsRedesign.nav.group.bot"),
            crate::screens::settings_map::label(
                crate::slots::SectionId::Server(crate::router::ServerSection::Music),
                false,
            ),
            tf("settingsRedesign.music.intro", &[("bot", &bot)]),
        ));
        if installation.as_ref().is_none_or(|i| i.state != 3) {
            page = page.block(
                Banner::new(
                    "music-not-ready",
                    BannerTone::Warn,
                    tf("settingsRedesign.bot.notReady", &[("bot", &bot)]),
                )
                .action(crate::tracked_box(
                    "music-open-bot",
                    Button::new("music-open-bot-b", t("settingsRedesign.bot.openBot"))
                        .size(ButtonSize::SettingsRow)
                        .on_click(|_: &ClickEvent, window, cx| {
                            crate::screens::server_settings::open_section(
                                crate::router::ServerSection::Bot,
                                window,
                                cx,
                            );
                        }),
                )),
            );
        }
        page.block(dj)
            .block(playback)
            .block(sources)
            .into_div()
            .id("settings-music")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::features::roles::perm::CONTROL_MUSIC;

    fn role(id: u8, name: &str, allow: u32) -> RoleSummary {
        RoleSummary {
            id: [id; 16],
            name: name.into(),
            color: 0,
            position: u32::from(id),
            hoist: false,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        }
    }

    /// BotSection.tsx `djRoles`, `djNames` and `editDjRoles`: the hint names every role with Control music (@everyone as
    /// "@everyone"), says none has it otherwise, and Edit in Roles opens the first DJ role that is not @everyone.
    #[test]
    fn the_dj_row_names_the_roles_with_control_music() {
        let access = CommunityAccess {
            everyone_id: Some([0; 16]),
            ..CommunityAccess::default()
        };
        let none = [role(0, "@everyone", 1), role(1, "crew", 1)];
        assert_eq!(dj_hint(&none, &access), t("serverSettings.music.djNone"));
        assert_eq!(dj_role_to_open(&none, &access), None);
        let some = [
            role(0, "@everyone", CONTROL_MUSIC),
            role(1, "crew", 1),
            role(2, "djs", CONTROL_MUSIC | 1),
        ];
        assert_eq!(
            dj_hint(&some, &access),
            tf(
                "serverSettings.music.djRoles",
                &[("roles", &format!("{}, djs", t("roles.everyone")))]
            )
        );
        assert_eq!(dj_role_to_open(&some, &access), Some([2; 16]));
        assert_eq!(dj_role_to_open(&some[..1], &access), Some([0; 16]));
    }
}
