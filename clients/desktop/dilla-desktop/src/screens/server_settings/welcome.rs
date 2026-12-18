//! The Welcome settings page (packages/web/src/screens/admin/WelcomeSettingsPanel.tsx): the channel the Bot greets new
//! members in and the greeting's template, read from and saved to the Bot as sealed operations 1 and 2.
//!
//! [`WelcomeDraft`] is the page's model (every rule of the panel, with its tests); [`Body::welcome_panel`] draws it and
//! [`Body::flush_welcome`] sends its save. The desktop is the web's `managed` mode: there is no Save button in the panel, the
//! settings footer saves (through the workspace's [`crate::edit_state::Section`], see `view.rs`).

use dilla_client::features::bot_admin::{WelcomeAnswer, WelcomeOp};
use dilla_client::state::server_admin::{WelcomeSettings, access_in};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::input::Textarea;

use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::server_settings::layout;
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Layout, SettingsRow};
use dilla_desktop_ui::components::settings::states::{CouldNotLoad, Skeleton};
use dilla_desktop_ui::metrics::OPACITY_MUTED;
use dilla_desktop_ui::tokens::{color, font, radius, settings, text};
use gpui::SharedString;

use super::body::Body;
use super::body::draw::{act, act_click, act_value, alert, parse_id};
use crate::strings::t;

/// The template a server that never configured one starts from (`'Welcome {member} to {server}!'`, a literal in the panel).
pub const DEFAULT_TEMPLATE: &str = "Welcome {member} to {server}!";
/// The longest template the Bot takes, in UTF-8 bytes.
pub const TEMPLATE_MAX_BYTES: usize = 2000;

/// The most the template field takes while typing: the web's `maxLength={2000}`, which counts UTF-16 code units (the Save
/// guard counts [`TEMPLATE_MAX_BYTES`] UTF-8 bytes, so a template of wide characters can still be refused there).
pub const TEMPLATE_MAX_UNITS: usize = 2000;

/// `value` cut to [`TEMPLATE_MAX_UNITS`] UTF-16 code units (never inside a character), or `None` when it fits.
pub fn capped_typing(value: &str) -> Option<&str> {
    let mut units = 0;
    for (at, c) in value.char_indices() {
        units += c.len_utf16();
        if units > TEMPLATE_MAX_UNITS {
            return Some(&value[..at]);
        }
    }
    None
}

const REQUIRES_CAPABILITY: &str = "admin.bot.welcomeSettings.requiresCapability";
const INVALID: &str = "admin.bot.welcomeSettings.invalid";

/// What the page depends on besides its own draft (BotSection.tsx).
pub struct WelcomeInputs<'a> {
    /// The installation is ready (`state == 3`) and holds the welcome capability (bit 1).
    pub enabled: bool,
    /// The permissions are read and this person may manage the server.
    pub can_manage: bool,
    /// The Bot channels the Bot may post in: the text channels the catalog marks, in channel-list order.
    pub channels: &'a [(ChannelId, String)],
    pub server_name: &'a str,
}

/// The page's state (`useBotDraftState` and the request state of the panel).
#[derive(Clone, Debug, Default)]
pub struct WelcomeDraft {
    /// The configuration the Bot last answered (`None`: it has none).
    pub config: Option<WelcomeSettings>,
    /// The revision a save must quote, from the last read or save.
    pub revision: Option<u64>,
    /// The select's value (`None`: "Choose a channel").
    pub channel: Option<ChannelId>,
    pub template: String,
    /// The draft a read of a server with no configuration filled in: it is what the form starts from, so it is not a
    /// change until the person edits it.
    pub untouched: Option<(Option<ChannelId>, String)>,
    /// A read landed: the form shows instead of the Load button.
    pub loaded: bool,
    /// A conflict says the settings changed: a read must come before any save.
    pub must_reload: bool,
    /// The operation (1 read, 2 save) of the request in flight.
    pub pending: Option<u64>,
    /// The request id and operation of an unanswered request, which Retry sends again.
    pub uncertain: Option<([u8; 16], u64)>,
    /// What the save in flight, or the last uncertain one, sent: the settings a `Saved` answer lands.
    pub saving: Option<WelcomeSettings>,
    /// What the save that went unanswered sent: a Retry lands this, whatever a later Save sent meanwhile
    /// (`pending.saved` of the web's request).
    pub uncertain_saved: Option<WelcomeSettings>,
    pub error: Option<&'static str>,
    /// The error came back for a draft bar Save (not a Retry): the bar's failed state says it, no alert (README §4).
    pub bar_failure: bool,
    pub notice: Option<&'static str>,
    /// Set by the workspace's save; [`Body::flush_welcome`] sends it.
    pub save_requested: bool,
    /// The newest request's ticket: an answer to an older one is late and changes nothing.
    pub ticket: u64,
}

impl WelcomeDraft {
    /// `unavailable`: no ready Bot with the capability, no right to manage, or no Bot channel to post in.
    pub fn unavailable(i: &WelcomeInputs) -> bool {
        !i.enabled || !i.can_manage || i.channels.is_empty()
    }

    /// `configuredDraft`: the draft is what the Bot has, under the server's current name.
    pub fn configured_draft(&self, server_name: &str) -> bool {
        self.config.as_ref().is_some_and(|c| {
            Some(c.channel) == self.channel
                && c.template == self.template
                && c.server_name == server_name
        })
    }

    /// `dirty`: loaded, and the draft is not what the Bot has. A server with no configuration starts from a filled-in
    /// draft that is clean until the person edits it.
    pub fn dirty(&self, server_name: &str) -> bool {
        if !self.loaded {
            return false;
        }
        match (&self.config, &self.untouched) {
            (None, Some((channel, template))) => {
                *channel != self.channel || *template != self.template
            }
            (None, None) => true,
            (Some(_), _) => !self.configured_draft(server_name),
        }
    }

    /// Whether the draft is a valid save (`submitSave`'s guard): read, not stale, a channel, a template.
    fn valid(&self) -> bool {
        !self.must_reload
            && self.revision.is_some()
            && self.channel.is_some()
            && !self.template.trim().is_empty()
            && self.template.len() <= TEMPLATE_MAX_BYTES
    }

    /// `canSave`: a change, or a never-configured server's filled-in default as it is (review I3: the default is not on
    /// the Bot yet, so keeping it is worth a save; `dirty` stays for the "Unsaved changes" guard only).
    pub fn can_save(&self, i: &WelcomeInputs) -> bool {
        self.loaded
            && (self.config.is_none() || self.dirty(i.server_name))
            && !Self::unavailable(i)
            && self.valid()
            && self.pending.is_none()
    }

    /// Whether the footer offers Save for a draft that is no change of the person's: a never-configured server's filled-in
    /// default, which is not on the Bot yet (review I3). Leaving does not ask, as nothing the person typed is lost.
    pub fn offers_save(&self, i: &WelcomeInputs) -> bool {
        self.config.is_none() && self.can_save(i)
    }

    /// The save to send, with the revision it quotes: `None`, with the `invalid` refusal, when the draft is not a valid one.
    pub fn to_save(&mut self, i: &WelcomeInputs) -> Option<(WelcomeSettings, u64)> {
        let (Some(channel), Some(revision), true) = (self.channel, self.revision, self.valid())
        else {
            self.error = Some(INVALID);
            return None;
        };
        let value = WelcomeSettings {
            channel,
            template: self.template.clone(),
            server_name: i.server_name.to_owned(),
        };
        self.saving = Some(value.clone());
        Some((value, revision))
    }

    /// A request starts: it is the one in flight and the newest, so the answers of older ones are late. The refusal and the
    /// notice of the last one go; an unanswered request stays, for Retry.
    pub fn begin(&mut self, op: u64) -> u64 {
        self.pending = Some(op);
        self.ticket += 1;
        self.error = None;
        self.bar_failure = false;
        self.notice = None;
        self.ticket
    }

    /// The channel and template a reset or a read of `config` gives the draft.
    fn fill(&mut self, fallback: Option<ChannelId>) {
        self.channel = self.config.as_ref().map(|c| c.channel).or(fallback);
        self.template = self
            .config
            .as_ref()
            .map_or_else(|| DEFAULT_TEMPLATE.to_owned(), |c| c.template.clone());
        self.untouched = self
            .config
            .is_none()
            .then(|| (self.channel, self.template.clone()));
    }

    /// The answer of request `ticket` (operation `op`; `retried`: it was a Retry). `fallback` is the first Bot channel and
    /// `server_name` the server's current name.
    pub fn answer(
        &mut self,
        ticket: u64,
        op: u64,
        result: Result<WelcomeAnswer, String>,
        fallback: Option<ChannelId>,
        retried: bool,
        server_name: &str,
    ) {
        if ticket < self.ticket {
            return;
        }
        self.pending = None;
        // An answer that settles the unanswered request (anything but another timeout) ends its Retry.
        let settles = matches!(&result, Ok(a) if !matches!(a, WelcomeAnswer::Uncertain { .. }));
        if settles && self.uncertain.is_some_and(|(_, was)| was == op) {
            self.uncertain = None;
        }
        match result {
            Ok(WelcomeAnswer::Read { config, revision }) => {
                // `dirtyRef`: a read keeps a draft that is dirty, the server's name included.
                let keep = self.dirty(server_name);
                self.config = config;
                if !keep {
                    self.fill(fallback);
                }
                self.revision = Some(revision);
                self.loaded = true;
                self.must_reload = false;
                self.notice = None;
                self.error = None;
            }
            Ok(WelcomeAnswer::Saved { revision }) => match self.saved_value(retried) {
                Some(saved) => {
                    self.config = Some(saved);
                    self.revision = Some(revision);
                    self.loaded = true;
                    self.must_reload = false;
                    self.notice = Some("admin.bot.welcomeSettings.saved");
                    self.error = None;
                }
                None => {
                    self.error = Some("admin.bot.welcomeSettings.responseFailed");
                    self.bar_failure = op == 2 && !retried;
                }
            },
            Ok(WelcomeAnswer::Conflict) => {
                self.error = Some("admin.bot.welcomeSettings.conflict");
                self.must_reload = true;
            }
            Ok(WelcomeAnswer::Failed) => {
                self.error = Some("admin.bot.welcomeSettings.responseFailed");
                self.bar_failure = op == 2 && !retried;
            }
            Ok(WelcomeAnswer::Uncertain { request_id }) => {
                self.uncertain = Some((request_id, op));
                if op == 2 && !retried {
                    self.uncertain_saved = self.saving.clone();
                }
                self.notice = Some("admin.bot.welcomeSettings.uploadUncertain");
                if retried {
                    self.error = Some("admin.bot.welcomeSettings.readFailed");
                }
            }
            Err(_) => {
                self.error = Some("admin.bot.welcomeSettings.uploadFailed");
                self.bar_failure = op == 2 && !retried;
            }
        }
    }

    /// The value a `Saved` answer lands: a Retry's is the unanswered save's, any other the newest save's.
    fn saved_value(&mut self, retried: bool) -> Option<WelcomeSettings> {
        if retried {
            self.uncertain_saved.take().or_else(|| self.saving.take())
        } else {
            self.saving.take()
        }
    }

    /// The Retry the page offers: the unanswered request's own id and operation.
    pub fn retry_op(&self) -> Option<WelcomeOp> {
        self.uncertain
            .map(|(request_id, operation)| WelcomeOp::Retry {
                request_id,
                operation,
            })
    }

    /// `reset`: the saved settings again (the defaults without any). The read stays: New members has no Load step to go
    /// back to (the settings redesign).
    pub fn reset(&mut self, fallback: Option<ChannelId>) {
        self.fill(fallback);
    }
}

/// BotSection.tsx's inputs for the page, from the state: `(enabled, can_manage, bot channels, server name)`.
pub fn welcome_inputs(
    state: &AppState,
    community: CommunityId,
) -> (bool, bool, Vec<(ChannelId, String)>, String) {
    let enabled = state
        .bot_admin
        .installation
        .get(&community)
        .is_some_and(|i| i.state == 3 && i.capabilities & (1 << 1) != 0);
    let access = access_in(state, community);
    let marked = state
        .bot_admin
        .catalog
        .get(&community)
        .and_then(|c| c.bot_channels.as_deref())
        .unwrap_or_default();
    let channels = state
        .channels
        .iter()
        .filter(|c| c.community_id == community && c.kind == 0 && marked.contains(&c.id))
        .map(|c| (c.id, c.name.clone()))
        .collect();
    let name = state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map_or_else(String::new, |c| c.name.clone());
    (
        enabled,
        access.loaded && access.manage_community,
        channels,
        name,
    )
}

/// A button the automation build can find by `id` (the build's bounds probe laid over it).
fn probed(button: Button, id: &'static str) -> gpui::AnyElement {
    #[cfg(feature = "automation")]
    return div()
        .relative()
        .child(button)
        .child(crate::automation::bounds_probe(id))
        .into_any_element();
    #[cfg(not(feature = "automation"))]
    {
        let _ = id;
        button.into_any_element()
    }
}

impl Body {
    /// The page's inputs now.
    fn welcome_now(&self) -> (bool, bool, Vec<(ChannelId, String)>, String) {
        welcome_inputs(&self.state, self.community)
    }

    /// Sends one request to the Bot and lands its answer in the draft.
    fn welcome_request(&mut self, op: WelcomeOp, cx: &mut Context<Self>) {
        let operation = match &op {
            WelcomeOp::Read => 1,
            WelcomeOp::Save { .. } => 2,
            WelcomeOp::Retry { operation, .. } => *operation,
        };
        let retried = matches!(op, WelcomeOp::Retry { .. });
        // A test's Bot answers at once, from what it holds.
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.test_admin.clone() {
            use super::seam::AdminCall;
            let unanswered = test.unanswered.get();
            let answer = match op {
                WelcomeOp::Read if unanswered => {
                    test.calls.borrow_mut().push(AdminCall::ReadWelcome);
                    WelcomeAnswer::Uncertain {
                        request_id: [1; 16],
                    }
                }
                WelcomeOp::Save { value, .. } if unanswered => {
                    test.calls.borrow_mut().push(AdminCall::SaveWelcome(value));
                    WelcomeAnswer::Uncertain {
                        request_id: [1; 16],
                    }
                }
                WelcomeOp::Read => {
                    test.calls.borrow_mut().push(AdminCall::ReadWelcome);
                    WelcomeAnswer::Read {
                        config: test.welcome.borrow().clone(),
                        revision: 1,
                    }
                }
                WelcomeOp::Save { value, revision } => {
                    test.calls
                        .borrow_mut()
                        .push(AdminCall::SaveWelcome(value.clone()));
                    if test.fail.get() {
                        WelcomeAnswer::Failed
                    } else {
                        *test.welcome.borrow_mut() = Some(value);
                        WelcomeAnswer::Saved {
                            revision: revision + 1,
                        }
                    }
                }
                WelcomeOp::Retry { operation, .. } => {
                    test.calls
                        .borrow_mut()
                        .push(AdminCall::RetryWelcome(operation));
                    let d = self.welcome.borrow();
                    if unanswered {
                        WelcomeAnswer::Uncertain {
                            request_id: [1; 16],
                        }
                    } else if operation == 2 {
                        if let Some(value) = d.uncertain_saved.clone().or_else(|| d.saving.clone())
                        {
                            *test.welcome.borrow_mut() = Some(value);
                        }
                        WelcomeAnswer::Saved {
                            revision: d.revision.unwrap_or(1) + 1,
                        }
                    } else {
                        WelcomeAnswer::Read {
                            config: test.welcome.borrow().clone(),
                            revision: d.revision.unwrap_or(1),
                        }
                    }
                }
            };
            let (_, _, channels, name) = self.welcome_now();
            let fallback = channels.first().map(|c| c.0);
            let mut d = self.welcome.borrow_mut();
            let ticket = d.begin(operation);
            d.answer(ticket, operation, Ok(answer), fallback, retried, &name);
            drop(d);
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            // A fixture has no client and no Bot to ask: its Load is answered as a Bot that never configured Welcome
            // answers (what the shooter's world has), so the page can be drawn loaded.
            if operation == 1 {
                let (_, _, channels, name) = self.welcome_now();
                let fallback = channels.first().map(|c| c.0);
                let mut d = self.welcome.borrow_mut();
                let ticket = d.begin(1);
                let answer = WelcomeAnswer::Read {
                    config: None,
                    revision: 1,
                };
                d.answer(ticket, 1, Ok(answer), fallback, false, &name);
                drop(d);
                cx.notify();
            }
            return;
        };
        let ticket = self.welcome.borrow_mut().begin(operation);
        let reply = client.bot_admin().welcome(self.community, op);
        cx.spawn(async move |this, cx| {
            let result = match reply.await {
                Ok(answer) => answer.map_err(|e| e.to_string()),
                Err(_) => Err("canceled".to_owned()),
            };
            let _ = this.update(cx, |this, cx| {
                let (_, _, channels, name) = this.welcome_now();
                let fallback = channels.first().map(|c| c.0);
                this.welcome
                    .borrow_mut()
                    .answer(ticket, operation, result, fallback, retried, &name);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends the page's save (the footer's Save, through [`WelcomeSection`](super::view)).
    pub(super) fn flush_welcome(&mut self, cx: &mut Context<Self>) {
        let (enabled, can_manage, channels, server_name) = self.welcome_now();
        let inputs = WelcomeInputs {
            enabled,
            can_manage,
            channels: &channels,
            server_name: &server_name,
        };
        let save = {
            let mut d = self.welcome.borrow_mut();
            if !d.save_requested {
                return;
            }
            d.save_requested = false;
            if d.pending.is_some() {
                return;
            }
            d.to_save(&inputs)
        };
        match save {
            Some((value, revision)) => {
                self.welcome_request(WelcomeOp::Save { value, revision }, cx);
            }
            None => cx.notify(),
        }
    }

    /// New members reads on open (the settings redesign: no "Load welcome settings" step): the Welcome settings once the
    /// page is available, unread and not refused. A refused read waits for its Try again.
    pub(super) fn read_welcome_on_open(&mut self, cx: &mut Context<Self>) {
        let (enabled, can_manage, channels, server_name) = self.welcome_now();
        let inputs = WelcomeInputs {
            enabled,
            can_manage,
            channels: &channels,
            server_name: &server_name,
        };
        let go = {
            let d = self.welcome.borrow();
            !WelcomeDraft::unavailable(&inputs)
                && !d.loaded
                && d.pending.is_none()
                && d.error.is_none()
                && d.uncertain.is_none()
        };
        // Called while drawing: the read goes out after the frame, once.
        if go && !self.welcome_read_queued {
            self.welcome_read_queued = true;
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    this.welcome_read_queued = false;
                    this.welcome_request(WelcomeOp::Read, cx);
                });
            });
        }
    }

    /// New members' Welcome message group (README §4): Welcome channel ("A Bot channel") and Message, a textarea with its
    /// placeholders. While the settings are read, a skeleton; a refused read, Could not load with Try again. With the Bot
    /// not ready (or the page otherwise unavailable) the controls stay, off. The draft bar's Saving, Saved and failed
    /// states stand for the old status lines; an unanswered request keeps its Retry.
    pub(super) fn welcome_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (enabled, can_manage, channels, server_name) = self.welcome_now();
        let inputs = WelcomeInputs {
            enabled,
            can_manage,
            channels: &channels,
            server_name: &server_name,
        };
        let unavailable = WelcomeDraft::unavailable(&inputs);
        let d = self.welcome.borrow().clone();
        // A read or a reset changed the template: the field takes it (typing keeps the two equal).
        if self.welcome_template.read(cx).value().as_ref() != d.template.as_str() {
            let template = d.template.clone();
            self.welcome_template
                .update(cx, |s, cx| s.set_value(template, window, cx));
        }
        let mut group = SettingsGroup::new(
            "new-members-welcome",
            t("settingsRedesign.newMembers.group.welcome"),
        );
        // Why the page cannot be changed, when the Bot is ready but something else holds it.
        let ready = self
            .state
            .bot_admin
            .installation
            .get(&self.community)
            .is_some_and(|i| i.state == 3);
        let why = if ready && !enabled {
            Some(REQUIRES_CAPABILITY)
        } else if !can_manage {
            Some("admin.bot.welcomeSettings.readOnly")
        } else if channels.is_empty() {
            Some("admin.bot.welcomeSettings.noChannels")
        } else if d.loaded
            && d.config
                .as_ref()
                .is_some_and(|c| !channels.iter().any(|(id, _)| *id == c.channel))
        {
            // A saved target that was unmarked since posts nothing until another is chosen.
            Some("bot.feature.needsChannel")
        } else {
            None
        };
        if let Some(key) = why {
            group = group.footnote(t(key));
        }
        if !d.loaded && !unavailable {
            // A refused read, or one that went unanswered: Try again sends a fresh read.
            let state = if (d.error.is_some() || d.uncertain.is_some()) && d.pending.is_none() {
                CouldNotLoad::new(
                    "welcome-load",
                    t("settingsRedesign.state.couldNotLoad.welcome"),
                    t("settingsRedesign.state.retry"),
                    act(cx, |this, _, cx| this.welcome_request(WelcomeOp::Read, cx)),
                )
                .into_any_element()
            } else {
                Skeleton::new(
                    "welcome-loading",
                    2,
                    t("settingsRedesign.state.loading.welcome"),
                )
                .into_any_element()
            };
            return div()
                .flex()
                .flex_col()
                .child(group)
                .child(div().mt(settings::NOTE_TO_CARD).child(state))
                .into_any_element();
        }
        let off = unavailable || d.pending.is_some() || !d.loaded;
        let mut options: Vec<(String, String)> = vec![(
            String::new(),
            t("admin.bot.welcomeSettings.chooseChannel").to_owned(),
        )];
        options.extend(channels.iter().map(|(id, name)| (id.hex(), name.clone())));
        let options: Vec<(&str, &str)> = options
            .iter()
            .map(|(v, l)| (v.as_str(), l.as_str()))
            .collect();
        let draft = self.welcome.clone();
        let channel_label = t("settingsRedesign.newMembers.channel");
        let select = Select::new(
            "welcome-channel",
            channel_label,
            &options,
            d.channel.map(|c| c.hex()).unwrap_or_default(),
        )
        .settings(settings::SELECT_W_CHANNEL)
        .disabled(off)
        .on_change(act_value(cx, move |_, value, _, cx| {
            draft.borrow_mut().channel = parse_id(value).map(ChannelId);
            cx.notify();
        }));
        let channel_row = SettingsRow::new("welcome-channel-row", channel_label)
            .hint(t("settingsRedesign.selfRoles.channelHint"))
            .child(select);

        let frame = div()
            .id("welcome-template")
            .w_full()
            .min_h(layout::TEXTAREA_MIN_H)
            .px(layout::TEXTAREA_PAD_X)
            .py(layout::TEXTAREA_PAD_Y)
            .bg(color::SURFACE_2)
            .rounded(radius::MD)
            .border_1()
            .border_color(color::CONTROL_EDGE_FIELD)
            .text_size(text::BASE)
            .font_family(font::MONO)
            .text_color(color::FG)
            .when(off, |d| d.opacity(OPACITY_MUTED).cursor_not_allowed())
            .child(
                Textarea::new(&self.welcome_template)
                    .aria_label(t("settingsRedesign.newMembers.message"))
                    .appearance(false)
                    .disabled(off)
                    .text_size(text::BASE)
                    .size_full(),
            );
        // "Insert a placeholder:" — each chip adds its placeholder at the message's end.
        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(settings::CONTROL_GAP);
        for token in PLACEHOLDERS {
            let draft = self.welcome.clone();
            chips = chips.child(
                Button::new(SharedString::from(format!("welcome-insert-{token}")), token)
                    .size(ButtonSize::SettingsRow)
                    // Off when the placeholder would not fit under the cap.
                    .disabled(off || capped_typing(&format!("{}{token}", d.template)).is_some())
                    .on_click(act_click(cx, move |this, _, cx| {
                        let mut d = draft.borrow_mut();
                        let mut next = d.template.clone();
                        next.push_str(token);
                        if capped_typing(&next).is_none() {
                            d.template = next;
                            d.error = None;
                        }
                        drop(d);
                        this.notify_flags(cx);
                        cx.notify();
                    })),
            );
        }
        let message_row = SettingsRow::new(
            "welcome-message-row",
            t("settingsRedesign.newMembers.message"),
        )
        .layout(Layout::Stacked)
        .hint(t("settingsRedesign.newMembers.messageHint"))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(settings::CONTROL_GAP)
                .w_full()
                .child(chips)
                .child(frame),
        );
        group = group.card(vec![
            crate::screens::settings_reveal::anchored("welcome-channel", channel_row),
            crate::screens::settings_reveal::anchored("welcome-message", message_row),
        ]);
        let mut block = div().flex().flex_col().child(group);
        if let (Some(retry), None) = (d.retry_op(), d.pending) {
            // An unanswered request: the Bot may have acted, so it is no failure; Retry sends the same request.
            block = block.child(div().mt(settings::NOTE_TO_CARD).child(
                dilla_desktop_ui::a11y::paragraph(
                    t("admin.bot.welcomeSettings.uploadUncertain"),
                    dilla_desktop_ui::text::line(
                        t("admin.bot.welcomeSettings.uploadUncertain"),
                        text::UI,
                        dilla_desktop_ui::text::root_line_height(text::UI),
                        color::FG_2,
                    ),
                ),
            ));
            block = block.child(
                div().flex().mt(settings::NOTE_TO_CARD).child(probed(
                    Button::new("welcome-retry", t("admin.bot.welcomeSettings.retry"))
                        .size(ButtonSize::SettingsRow)
                        .on_click(act_click(cx, move |this, _, cx| {
                            this.welcome_request(retry.clone(), cx);
                        })),
                    "welcome-retry",
                )),
            );
        }
        // A refused bar Save is the bar's failed state (README §4); a conflict (with its Reload), a Retry's outcome or a
        // reload's refusal is said here.
        if let (Some(key), false) = (d.error, d.bar_failure) {
            block = block.child(div().mt(settings::NOTE_TO_CARD).child(alert(t(key))));
        }
        // A conflict says the settings changed: they must be read again before a save.
        if d.must_reload && d.pending.is_none() {
            block = block.child(
                div().flex().mt(settings::NOTE_TO_CARD).child(probed(
                    Button::new("welcome-reload", t("admin.bot.welcomeSettings.reload"))
                        .size(ButtonSize::SettingsRow)
                        .on_click(act_click(cx, |this, _, cx| {
                            this.welcome_request(WelcomeOp::Read, cx);
                        })),
                    "welcome-reload",
                )),
            );
        }
        block.into_any_element()
    }
}

/// The placeholders a welcome message may hold, as the Message row offers them.
const PLACEHOLDERS: [&str; 3] = ["{member}", "{server}", "{channel}"];

#[cfg(test)]
mod tests {
    use super::*;

    const G: ChannelId = ChannelId([7; 16]);
    const H: ChannelId = ChannelId([8; 16]);

    fn inputs<'a>(channels: &'a [(ChannelId, String)], name: &'a str) -> WelcomeInputs<'a> {
        WelcomeInputs {
            enabled: true,
            can_manage: true,
            channels,
            server_name: name,
        }
    }

    fn config(channel: ChannelId, template: &str, name: &str) -> WelcomeSettings {
        WelcomeSettings {
            channel,
            template: template.to_owned(),
            server_name: name.to_owned(),
        }
    }

    fn read(config: Option<WelcomeSettings>, revision: u64) -> Result<WelcomeAnswer, String> {
        Ok(WelcomeAnswer::Read { config, revision })
    }

    fn answer(d: &mut WelcomeDraft, op: u64, result: Result<WelcomeAnswer, String>, retried: bool) {
        let ticket = d.begin(op);
        d.answer(ticket, op, result, Some(G), retried, "Midgard");
    }

    #[test]
    fn the_page_is_unavailable_without_capability_manage_or_channels() {
        let channels = [(G, "general".to_owned())];
        let mut i = inputs(&channels, "Midgard");
        assert!(!WelcomeDraft::unavailable(&i));
        i.enabled = false;
        assert!(WelcomeDraft::unavailable(&i));
        i.enabled = true;
        i.can_manage = false;
        assert!(WelcomeDraft::unavailable(&i));
        assert!(WelcomeDraft::unavailable(&inputs(&[], "Midgard")));
    }

    #[test]
    fn a_first_read_of_an_unconfigured_server_picks_the_first_bot_channel_and_the_default() {
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 3), false);
        assert!(d.loaded);
        assert_eq!(d.channel, Some(G));
        assert_eq!(d.template, DEFAULT_TEMPLATE);
        assert_eq!(d.revision, Some(3));
        assert!(
            !d.dirty("Midgard Crew"),
            "the filled-in draft is a clean start"
        );
        d.template.push('!');
        assert!(d.dirty("Midgard Crew"), "an edit makes it a change");
    }

    /// Review I3 (a T8 regression): a server that never configured Welcome can save the filled-in default as it is, though
    /// the draft is clean (no "Unsaved changes" guard when leaving); after the save it is the configured draft and Save
    /// waits for an edit.
    #[test]
    fn the_default_of_an_unconfigured_server_saves_without_an_edit() {
        let channels = [(G, "general".to_owned())];
        let i = inputs(&channels, "Midgard");
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 3), false);
        assert!(!d.dirty("Midgard"));
        assert!(d.can_save(&i), "the default saves as it is");
        assert!(d.offers_save(&i));
        let (value, revision) = d.to_save(&i).expect("a valid draft");
        assert_eq!(
            (value.channel, value.template.as_str(), revision),
            (G, DEFAULT_TEMPLATE, 3)
        );
        answer(&mut d, 2, Ok(WelcomeAnswer::Saved { revision: 4 }), false);
        assert!(
            !d.can_save(&i) && !d.offers_save(&i),
            "saved: an edit comes first"
        );
        // Not while a request is in flight, nor where the page is unavailable.
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 3), false);
        d.begin(1);
        assert!(!d.can_save(&i));
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 3), false);
        assert!(!d.can_save(&inputs(&[], "Midgard")));
    }

    #[test]
    fn a_read_keeps_a_dirty_draft() {
        let mut d = WelcomeDraft::default();
        answer(
            &mut d,
            1,
            read(Some(config(G, "Hi {member}", "Midgard")), 4),
            false,
        );
        assert_eq!(d.template, "Hi {member}");
        d.template = "Edited".to_owned();
        let other = config(H, "Someone else's", "Midgard");
        answer(&mut d, 1, read(Some(other.clone()), 5), false);
        assert_eq!(d.template, "Edited");
        assert_eq!(d.channel, Some(G));
        assert_eq!(d.config, Some(other));
        assert_eq!(d.revision, Some(5));
    }

    #[test]
    fn the_save_is_refused_locally_past_2000_bytes() {
        let channels = [(G, "general".to_owned())];
        let i = inputs(&channels, "Midgard");
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 1), false);
        d.template = "é".repeat(1001);
        assert_eq!(d.template.len(), 2002);
        assert!(d.to_save(&i).is_none());
        assert_eq!(d.error, Some("admin.bot.welcomeSettings.invalid"));
        d.template = "é".repeat(1000);
        let (saved, revision) = d.to_save(&i).expect("2000 bytes is the limit");
        assert_eq!(
            (saved.channel, saved.server_name.as_str(), revision),
            (G, "Midgard", 1)
        );
    }

    #[test]
    fn a_conflict_must_be_reloaded_before_saving() {
        let channels = [(G, "general".to_owned())];
        let i = inputs(&channels, "Midgard");
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 1), false);
        d.template.push('!');
        assert!(d.can_save(&i));
        answer(&mut d, 2, Ok(WelcomeAnswer::Conflict), false);
        assert!(d.must_reload);
        assert_eq!(d.error, Some("admin.bot.welcomeSettings.conflict"));
        assert!(!d.can_save(&i));
        answer(&mut d, 1, read(None, 2), false);
        assert!(!d.must_reload && d.can_save(&i));
    }

    #[test]
    fn renaming_the_server_makes_the_saved_draft_dirty() {
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(Some(config(G, "Hi", "Midgard")), 1), false);
        assert!(!d.dirty("Midgard"));
        assert!(d.dirty("Midgard Crew"));
    }

    #[test]
    fn an_uncertain_save_offers_retry_and_a_second_timeout_says_read_failed() {
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 1), false);
        answer(
            &mut d,
            2,
            Ok(WelcomeAnswer::Uncertain {
                request_id: [1; 16],
            }),
            false,
        );
        assert_eq!(d.uncertain, Some(([1; 16], 2)));
        assert_eq!(d.notice, Some("admin.bot.welcomeSettings.uploadUncertain"));
        assert_eq!(d.pending, None);
        assert_eq!(d.error, None);
        answer(
            &mut d,
            2,
            Ok(WelcomeAnswer::Uncertain {
                request_id: [1; 16],
            }),
            true,
        );
        assert_eq!(d.error, Some("admin.bot.welcomeSettings.readFailed"));
    }

    #[test]
    fn reset_without_a_config_keeps_the_read_and_the_default() {
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 1), false);
        d.template = "Edited".to_owned();
        d.channel = None;
        d.reset(Some(G));
        // The settings redesign: no Load step to go back to.
        assert!(d.loaded);
        assert!(!d.dirty("Midgard"));
        assert_eq!(
            (d.channel, d.template.as_str()),
            (Some(G), DEFAULT_TEMPLATE)
        );
        // With a config it keeps the page loaded and puts the saved values back.
        answer(
            &mut d,
            1,
            read(Some(config(H, "Saved", "Midgard")), 2),
            false,
        );
        d.template = "Edited".to_owned();
        d.reset(Some(G));
        assert!(d.loaded);
        assert_eq!((d.channel, d.template.as_str()), (Some(H), "Saved"));
    }

    #[test]
    fn a_late_save_answer_does_not_overwrite_a_newer_read() {
        let channels = [(G, "general".to_owned())];
        let i = inputs(&channels, "Midgard");
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 7), false);
        d.to_save(&i).expect("a valid draft");
        let t1 = d.begin(2);
        d.answer(
            t1,
            2,
            Ok(WelcomeAnswer::Uncertain {
                request_id: [1; 16],
            }),
            Some(G),
            false,
            "Midgard",
        );
        // Reload while the save is unanswered.
        let cfg9 = config(H, "Nine", "Midgard");
        let t2 = d.begin(1);
        d.answer(
            t2,
            1,
            read(Some(cfg9.clone()), 9),
            Some(G),
            false,
            "Midgard",
        );
        assert_eq!(d.revision, Some(9));
        assert_eq!(d.uncertain, Some(([1; 16], 2)), "Retry is still offered");
        // The save's late answer is older than the read.
        d.answer(
            t1,
            2,
            Ok(WelcomeAnswer::Saved { revision: 8 }),
            Some(G),
            false,
            "Midgard",
        );
        assert_eq!(d.revision, Some(9));
        assert_eq!(d.config, Some(cfg9));
        // A Retry is a request of its own and applies.
        let t3 = d.begin(2);
        d.answer(
            t3,
            2,
            Ok(WelcomeAnswer::Saved { revision: 10 }),
            Some(G),
            true,
            "Midgard",
        );
        assert_eq!(d.revision, Some(10));
        assert_eq!(d.uncertain, None);
        assert_eq!(
            d.config.as_ref().map(|c| c.server_name.as_str()),
            Some("Midgard")
        );
    }

    #[test]
    fn a_read_after_a_rename_keeps_the_draft_as_the_web_does() {
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(Some(config(G, "Hi", "Midgard")), 1), false);
        // The server was renamed: the saved draft is dirty, and a read with another config keeps it.
        let t = d.begin(1);
        let other = config(H, "Other", "Midgard Crew");
        d.answer(
            t,
            1,
            read(Some(other.clone()), 2),
            Some(G),
            false,
            "Midgard Crew",
        );
        assert_eq!((d.channel, d.template.as_str()), (Some(G), "Hi"));
        assert_eq!(d.config, Some(other));
    }

    #[test]
    fn a_retry_lands_the_save_that_went_unanswered_not_a_newer_one() {
        let channels = [(G, "general".to_owned())];
        let i = inputs(&channels, "Midgard");
        let mut d = WelcomeDraft::default();
        answer(&mut d, 1, read(None, 1), false);
        d.template = "First".to_owned();
        d.to_save(&i).expect("valid");
        answer(
            &mut d,
            2,
            Ok(WelcomeAnswer::Uncertain {
                request_id: [3; 16],
            }),
            false,
        );
        // A second Save is refused on the way (the old request is still unanswered, so Retry stays).
        d.template = "Second".to_owned();
        d.to_save(&i).expect("valid");
        answer(&mut d, 2, Err("refused".to_owned()), false);
        assert_eq!(d.error, Some("admin.bot.welcomeSettings.uploadFailed"));
        // The Retry carries the first request's id and lands the first value, as the web's request does.
        assert_eq!(
            d.retry_op(),
            Some(WelcomeOp::Retry {
                request_id: [3; 16],
                operation: 2
            })
        );
        answer(&mut d, 2, Ok(WelcomeAnswer::Saved { revision: 3 }), true);
        assert_eq!(
            d.config.as_ref().map(|c| c.template.as_str()),
            Some("First")
        );
        assert_eq!(d.retry_op(), None);
    }

    #[test]
    fn typing_is_capped_at_2000_utf16_units_never_inside_a_character() {
        assert_eq!(capped_typing(&"a".repeat(2000)), None);
        assert_eq!(capped_typing(&"a".repeat(2001)).map(str::len), Some(2000));
        // 1999 units, then a 2-unit emoji: the emoji goes whole.
        let s = format!("{}\u{1F600}", "a".repeat(1999));
        assert_eq!(capped_typing(&s).map(str::len), Some(1999));
        // 1000 two-byte characters are 1000 units: typing allows them though Save (2000 bytes) still does.
        assert_eq!(capped_typing(&"\u{e9}".repeat(1001)), None);
    }

    fn world(
        installation: Option<(u8, u64)>,
        marked: &[ChannelId],
        access_loaded: bool,
    ) -> (AppState, CommunityId) {
        use dilla_client::state::bot_admin::{BotCatalog, CatalogState, Installation};
        use dilla_client::state::{Channel, ChannelGroupState, Community, UserId};
        let community = CommunityId([1; 16]);
        let channel = |id: ChannelId, kind: u8, name: &str| Channel {
            id,
            community_id: community,
            kind,
            mode: 0,
            name: name.to_owned(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::default(),
            private: false,
        };
        let mut state = AppState {
            communities: vec![Community {
                id: community,
                name: "Midgard".to_owned(),
                owner: UserId([2; 16]),
                policy_version: 0,
            }],
            channels: vec![
                channel(G, 0, "general"),
                channel(H, 0, "random"),
                channel(ChannelId([9; 16]), 1, "voice"),
            ],
            ..AppState::default()
        };
        if let Some((st, capabilities)) = installation {
            state.bot_admin.installation.insert(
                community,
                Installation {
                    id: [4; 16],
                    state: st,
                    revision: 1,
                    user_id: None,
                    capabilities,
                    updated_at: 0,
                    restart_requested: 0,
                    restart_handled: 0,
                    version: None,
                    music_volume: 50,
                    music_idle_minutes: 15,
                },
            );
        }
        state.bot_admin.catalog.insert(
            community,
            BotCatalog {
                state: CatalogState::Ready,
                since: None,
                fingerprint: None,
                bot_channels: Some(marked.to_vec()),
            },
        );
        if access_loaded {
            state.roles.access.insert(
                community,
                dilla_client::features::roles::rank::access_of(0, 0, true),
            );
        }
        (state, community)
    }

    #[test]
    fn the_inputs_follow_the_installation_the_catalog_and_the_access() {
        // Ready with the welcome capability, owner, both text channels marked (the voice one too, which is not text).
        let (state, c) = world(Some((3, 1 << 1)), &[H, G, ChannelId([9; 16])], true);
        let (enabled, can_manage, channels, name) = welcome_inputs(&state, c);
        assert!(enabled && can_manage);
        // Channel-list order, text only.
        assert_eq!(
            channels,
            [(G, "general".to_owned()), (H, "random".to_owned())]
        );
        assert_eq!(name, "Midgard");
        // Only the marked ones.
        let (state, c) = world(Some((3, 1 << 1)), &[H], true);
        assert_eq!(welcome_inputs(&state, c).2, [(H, "random".to_owned())]);
        // Not ready, or without the welcome bit, is not enabled.
        assert!(!welcome_inputs(&world(Some((2, 1 << 1)), &[G], true).0, c).0);
        assert!(!welcome_inputs(&world(Some((3, 1)), &[G], true).0, c).0);
        assert!(!welcome_inputs(&world(None, &[G], true).0, c).0);
        // The access not read yet is not "may manage".
        assert!(!welcome_inputs(&world(Some((3, 1 << 1)), &[G], false).0, c).1);
    }
}
