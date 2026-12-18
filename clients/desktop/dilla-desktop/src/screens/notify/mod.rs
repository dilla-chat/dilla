//! Area **notify** (Task 22; rebuilt by the settings redesign's Task 10): the Notifications section of the settings.
//!
//! Port of `packages/web/src/screens/settings/Notifications.tsx`, drawn on the redesign's row family. A Servers group whose
//! heading holds a Select of every joined server (the web showed one server only) with that server's mode ("Notify me
//! for") and its @everyone switch; a This device group with desktop notifications; and a footnote that says where the
//! sounds went. "Call sounds" and "Ring for calls" now live in Voice & audio, where the speakers are chosen, on the same
//! stored keys. Every choice saves at once through [`dilla_client::features::notify::Notify`], which keeps it in the
//! instance's preferences; each row says "Saved" or that it did not save through `settings_status`. The section keeps no
//! copy of a value and draws what the settings hold on every redraw.
//!
//! Activity (`screens/Activity.tsx`) is out of scope: the web client reaches it only from the phone's tab bar
//! (`Shell.tsx`: `phonePane === 'list' && phoneTab === 'activity'`), and this plan draws desktop sizes only.
//!
//! The section is the area's `settings_section` hook: the settings frame (Task 5) and its host draw the nav, the identity and
//! the close button around it.

pub mod keys;

use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::notify::{
    NotifyMode, Settings, SettingsSource, key_community_everyone, server_mode_shown,
};
use dilla_client::prefs::PrefsError;
use dilla_client::state::unread::Permission;
use dilla_client::state::{AppState, Community, CommunityId};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window,
    div, px,
};

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::onboarding::NavLink;
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{RowStatus, SettingsRow};
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, settings, text as tok};

use crate::router::UserSection;
use crate::screens::settings_reveal::RevealTarget;
use crate::screens::settings_status::{self, Retry};
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

/// The section this area draws, as `settings_status` keys its rows.
const SECTION: SectionId = SectionId::User(UserSection::Notifications);

/// The three modes a server (or channel) can notify for, in the segmented control's order.
const MODES: [NotifyMode; 3] = [NotifyMode::All, NotifyMode::Mentions, NotifyMode::Nothing];

/// The Server select's width (METRICS.md).
const SERVER_SELECT_W: f32 = 170.0;

fn mode_label(mode: NotifyMode) -> &'static str {
    t(match mode {
        NotifyMode::All => "notify.mode.all",
        NotifyMode::Mentions => "notify.mode.mentions",
        NotifyMode::Nothing => "notify.mode.nothing",
    })
}

/// What the section shows, from the state and the settings: no drawing, so the rules are testable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionModel {
    /// Every joined server, in the sidebar's order: the Select's options.
    pub servers: Vec<(CommunityId, String)>,
    /// The selected server and its mode and @everyone switch; `None` with no server (the Servers group is absent).
    pub server: Option<ServerRows>,
    pub desktop_on: bool,
    /// The OS permission blocks the switch (denied or unsupported): the hint says why.
    pub desktop_blocked: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRows {
    pub id: CommunityId,
    pub name: String,
    pub mode: NotifyMode,
    /// The switch is on while @everyone and @here notify.
    pub everyone_notifies: bool,
}

/// The server the section is about: the one chosen, else the one the view is on, else the first (Settings.tsx:
/// `communityId ?? fallbackCommunity`).
fn server_of(state: &AppState, selected: Option<CommunityId>) -> Option<&Community> {
    selected
        .and_then(|id| state.communities.iter().find(|c| c.id == id))
        .or_else(|| state.communities.first())
}

/// Builds the section's model (`Notifications` in Notifications.tsx).
pub fn model(
    state: &AppState,
    selected: Option<CommunityId>,
    src: &dyn SettingsSource,
) -> SectionModel {
    let settings = Settings(src);
    let permission = state.notify.permission;
    let blocked = match permission {
        Permission::Denied => Some("notify.permission.denied"),
        Permission::Unsupported => Some("notify.permission.unsupported"),
        Permission::Granted | Permission::Default => None,
    };
    SectionModel {
        servers: state
            .communities
            .iter()
            .map(|c| (c.id, c.name.clone()))
            .collect(),
        server: server_of(state, selected).map(|c| ServerRows {
            id: c.id,
            name: c.name.clone(),
            mode: server_mode_shown(src, c.id),
            everyone_notifies: src.get(&key_community_everyone(c.id)).as_deref() != Some("1"),
        }),
        desktop_on: permission == Permission::Granted && settings.desktop_on(),
        desktop_blocked: blocked,
    }
}

/// What Voice & audio's Sounds rows show: "Call sounds" and "Ring for calls", from the keys Notifications used to draw.
pub fn sounds(src: &dyn SettingsSource) -> (bool, bool) {
    let settings = Settings(src);
    (settings.voice_sounds_on(), settings.ring_sound_on())
}

/// One change the section's controls make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    ServerMode(CommunityId, NotifyMode),
    /// Whether the server's @everyone and @here notify.
    EveryoneNotifies(CommunityId, bool),
    Desktop(bool),
    /// "Call sounds" (drawn in Voice & audio).
    VoiceSounds(bool),
    /// "Ring for calls" (drawn in Voice & audio).
    RingSound(bool),
}

impl Change {
    /// The row that shows this change's status (`settings_status` keys it with the row's section).
    pub fn row(&self) -> (SectionId, &'static str) {
        match self {
            Self::ServerMode(..) => (SECTION, "notify-server"),
            Self::EveryoneNotifies(..) => (SECTION, "notify-everyone"),
            Self::Desktop(_) => (SECTION, "notify-desktop"),
            Self::VoiceSounds(_) => (SectionId::User(UserSection::Voice), "voice-call-sounds"),
            Self::RingSound(_) => (SectionId::User(UserSection::Voice), "voice-ring-sound"),
        }
    }
}

/// Where the controls report: the client in the app, a recorder in a test.
pub type Sink = Rc<dyn Fn(Change, &mut Window, &mut App)>;

/// What writes a change: the client's preferences, or a window's own without a client.
type Writer = Rc<dyn Fn(Change, &mut App) -> Result<(), PrefsError>>;

/// A server chosen in the Select.
pub type Pick = Rc<dyn Fn(CommunityId, &mut Window, &mut App)>;

/// The link's action: Voice & audio, through the host's guard.
pub type OpenVoice = Rc<dyn Fn(&mut Window, &mut App)>;

/// What each row of the section says about its last change (`settings_status::status`), by row id.
pub type Statuses = HashMap<&'static str, RowStatus>;

/// What the view reports to.
#[derive(Clone)]
pub struct Actions {
    pub sink: Sink,
    pub pick: Pick,
    pub open_voice: OpenVoice,
}

/// Writes `change` through the client's notify handle (which keeps it in the preferences and redraws the screens) and
/// returns the reply, so the row can say "Saved" or that it did not save (`settings_status::track`).
pub fn apply(client: &Client, change: Change) -> Result<(), PrefsError> {
    let notify = client.notify();
    match change {
        Change::ServerMode(id, mode) => notify.set_community_mode(id, Some(mode)),
        Change::EveryoneNotifies(id, on) => notify.set_everyone_notifies(id, on),
        Change::Desktop(on) => notify.set_desktop(on),
        Change::VoiceSounds(on) => notify.set_voice_sounds(on),
        Change::RingSound(on) => notify.set_ring_sound(on),
    }
}

/// Follows one immediate change in its row: `result` is what writing it answered; the row says "Saved", or that the control
/// is back to `previous`, with `retry` to send the change again.
pub fn follow<E: 'static>(
    result: Result<(), E>,
    (section, row): (SectionId, &'static str),
    previous: SharedString,
    retry: Retry,
    window: &mut Window,
    cx: &mut App,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _ = tx.send(result);
    settings_status::track(rx, (section, row.into()), previous, retry, window, cx);
}

/// What `change`'s control is back to when it did not save: the value `model` holds.
fn previous_of(model: &SectionModel, change: &Change) -> SharedString {
    let on_off = |on: bool| {
        t(if on {
            "settingsRedesign.row.on"
        } else {
            "settingsRedesign.row.off"
        })
    };
    match (change, &model.server) {
        (Change::ServerMode(..), Some(s)) => mode_label(s.mode).into(),
        (Change::EveryoneNotifies(..), Some(s)) => on_off(s.everyone_notifies).into(),
        (Change::Desktop(_), _) => on_off(model.desktop_on).into(),
        _ => SharedString::default(),
    }
}

/// Writes `change`, then says in its row how it went; "Try again" writes it again.
pub fn send(
    write: Writer,
    change: Change,
    previous: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let result = write(change.clone(), cx);
    let retry: Retry = {
        // The status store outlives the view: the retry holds the writer (and so the client) weakly and does nothing once
        // the view that drew it is gone.
        let (write, change, previous) = (Rc::downgrade(&write), change.clone(), previous.clone());
        Rc::new(move |window, cx| {
            if let Some(write) = write.upgrade() {
                send(write, change.clone(), previous.clone(), window, cx);
            }
        })
    };
    follow(result, change.row(), previous, retry, window, cx);
}

/// A control with its automation id (the bounds the driver clicks); the id costs nothing in a release build.
fn probed(id: &'static str, control: impl IntoElement) -> AnyElement {
    #[cfg(feature = "automation")]
    {
        div()
            .relative()
            .child(control)
            .child(crate::automation::bounds_probe(id))
            .into_any_element()
    }
    #[cfg(not(feature = "automation"))]
    {
        let _ = id;
        control.into_any_element()
    }
}

/// The rows that keep a status here, in the order the section draws them.
pub const ROWS: [&str; 3] = ["notify-server", "notify-everyone", "notify-desktop"];

/// Draws one of this area's settings sections (`slots::settings_sections` points here).
pub fn settings_section(
    _section: SectionId,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The server the Select chose (this window, while the section is drawn); with none chosen, the one the view is on.
    let picked = window.use_keyed_state("notify-picked-server", cx, |_, _| None::<CommunityId>);
    let selected = (*picked.read(cx)).or(ctx.community);
    let pick: Pick = Rc::new(move |id, _, cx| {
        picked.update(cx, |p, cx| {
            *p = Some(id);
            cx.notify();
        });
    });
    let wid = window.window_handle().window_id();
    let statuses: Statuses = ROWS
        .iter()
        .map(|row| {
            (
                *row,
                settings_status::status(wid, (SECTION, (*row).into()), cx),
            )
        })
        .collect();
    let open_voice: OpenVoice = Rc::new(open_voice);

    let Some(client) = ctx.client.clone() else {
        // No client (a fixture's window): the choices are kept in the window, written as the client's preferences
        // would be, so a click shows what it shows in the app.
        let local = window.use_keyed_state("notify-local-prefs", cx, |_, _| {
            HashMap::<String, String>::new()
        });
        let model = model(&ctx.state, selected, local.read(cx));
        let write: Writer = {
            let local = local.clone();
            Rc::new(move |change, cx| {
                local.update(cx, |prefs, cx| {
                    apply_local(prefs, change);
                    cx.notify();
                });
                Ok(())
            })
        };
        let sink = sink_of(write, model.clone());
        return view(
            &model,
            Actions {
                sink,
                pick,
                open_voice,
            },
            &statuses,
        );
    };
    let prefs = client.prefs();
    let model = model(&ctx.state, selected, &prefs);
    let write: Writer = Rc::new(move |change, _| apply(&client, change));
    let sink = sink_of(write, model.clone());
    view(
        &model,
        Actions {
            sink,
            pick,
            open_voice,
        },
        &statuses,
    )
}

/// The sink of a section drawn from `model`: every change is written, then followed in its row.
fn sink_of(write: Writer, model: SectionModel) -> Sink {
    Rc::new(move |change, window, cx| {
        let previous = previous_of(&model, &change);
        send(write.clone(), change, previous, window, cx);
    })
}

/// The footnote's link: Voice & audio, as the settings nav asks for it (an unsaved draft asks first).
fn open_voice(window: &mut Window, cx: &mut App) {
    if crate::screens::settings_host::open_user_section(UserSection::Voice, window, cx) {
        return;
    }
    // No user settings host in this window: the app's own route, so the link never does nothing.
    if let Some(Some(app)) = window.root::<crate::app::AppView>() {
        app.update(cx, |app, cx| {
            app.open_route(
                &crate::router::Route::Settings(Some(UserSection::Voice)),
                window,
                cx,
            );
        });
    }
}

/// Writes `change` into `prefs` under the keys and values the client's notify handle writes (desktop notifications ask
/// the system first: without a client nothing asks, so they stay as they are).
pub fn apply_local(prefs: &mut HashMap<String, String>, change: Change) {
    let mut write = |key: String, value: Option<&str>| match value {
        Some(v) => {
            prefs.insert(key, v.to_owned());
        }
        None => {
            prefs.remove(&key);
        }
    };
    match change {
        Change::ServerMode(id, mode) => write(
            dilla_client::features::notify::key_community_mode(id),
            Some(mode.as_str()),
        ),
        Change::EveryoneNotifies(id, on) => write(
            dilla_client::features::notify::key_community_everyone(id),
            (!on).then_some("1"),
        ),
        Change::VoiceSounds(on) => write(
            dilla_client::features::notify::KEY_SOUND_VOICE.to_owned(),
            Some(dilla_client::features::notify::on_off(on)),
        ),
        Change::RingSound(on) => write(
            dilla_client::features::notify::KEY_SOUND_RING.to_owned(),
            Some(dilla_client::features::notify::on_off(on)),
        ),
        Change::Desktop(_) => {}
    }
}

/// The footnote: the sentence with its link (METRICS.md: a footnote, 10 under the card), `Voice & audio` opening that
/// section.
fn moved_footnote(open_voice: OpenVoice) -> AnyElement {
    let sentence = t("settingsRedesign.notify.moved");
    let link = t("settingsRedesign.notify.movedLink");
    let (before, after) = sentence.split_once(link).unwrap_or((sentence, ""));
    let plain = |s: &str| {
        line(
            s.to_owned(),
            tok::BTN,
            line_height(tok::BTN, 1.5),
            color::FG_2,
        )
    };
    div()
        .id("notify-moved")
        .a11y(Role::Paragraph, sentence)
        .flex()
        .flex_wrap()
        .items_center()
        .w_full()
        .mt(settings::FOOTNOTE_GAP)
        .child(plain(before))
        .child(
            NavLink::new("notify-moved-link", link)
                .on_click(move |_, window, cx| open_voice(window, cx)),
        )
        .child(plain(after))
        .into_any_element()
}

/// The section for `model`; the controls report their changes to `actions.sink`.
pub fn view(model: &SectionModel, actions: Actions, statuses: &Statuses) -> AnyElement {
    let status = |row: &str| statuses.get(row).cloned().unwrap_or(RowStatus::Idle);
    let mut groups = div().flex().flex_col().gap(settings::GROUP_GAP);

    if let Some(server) = &model.server {
        let id = server.id;
        let options: Vec<(&str, &str)> =
            MODES.iter().map(|m| (m.as_str(), mode_label(*m))).collect();
        let on_mode = actions.sink.clone();
        let mode_row = SettingsRow::new("notify-server", t("settingsRedesign.notify.mode"))
            .icon(IconName::Bell)
            .status(status("notify-server"))
            .child(probed(
                "notify-server-mode",
                Segmented::new("notify-server-mode", &options, server.mode.as_str())
                    .settings()
                    .label(tf("notify.server.label", &[("server", &server.name)]))
                    .on_change(move |value, window, cx| {
                        if let Some(mode) = NotifyMode::parse(value) {
                            on_mode(Change::ServerMode(id, mode), window, cx);
                        }
                    }),
            ));
        let on_everyone = actions.sink.clone();
        let everyone_row = SettingsRow::new("notify-everyone", t("notify.everyone.label"))
            .icon(IconName::AtSign)
            .hint(t("notify.everyone.hint"))
            .status(status("notify-everyone"))
            .child(probed(
                "notify-everyone-switch",
                Toggle::new(
                    "notify-everyone-switch",
                    t("notify.everyone.label"),
                    server.everyone_notifies,
                )
                .fit(Fit::Row)
                .on_change(move |on, window, cx| {
                    on_everyone(Change::EveryoneNotifies(id, on), window, cx);
                }),
            ));

        let hexes: Vec<(String, &str)> = model
            .servers
            .iter()
            .map(|(id, name)| (id.hex(), name.as_str()))
            .collect();
        let pairs: Vec<(&str, &str)> = hexes.iter().map(|(h, n)| (h.as_str(), *n)).collect();
        let servers = model.servers.clone();
        let on_pick = actions.pick.clone();
        let select = probed(
            "notify-server-select",
            Select::new(
                "notify-server-select",
                t("settingsRedesign.notify.server"),
                &pairs,
                id.hex(),
            )
            .settings(px(SERVER_SELECT_W))
            .on_change(move |value, window, cx| {
                if let Some((id, _)) = servers.iter().find(|(id, _)| id.hex() == value) {
                    on_pick(*id, window, cx);
                }
            }),
        );
        groups = groups.child(
            SettingsGroup::new("notify-servers", t("settingsRedesign.notify.group.servers"))
                .right(select)
                .card(vec![
                    RevealTarget::row("notify-server", move |ring| {
                        mode_row.ring(ring).into_any_element()
                    })
                    .into_any_element(),
                    RevealTarget::row("notify-everyone", move |ring| {
                        everyone_row.ring(ring).into_any_element()
                    })
                    .into_any_element(),
                ]),
        );
    }

    let on_desktop = actions.sink.clone();
    let mut desktop_row = SettingsRow::new("notify-desktop", t("notify.desktop.label"))
        .icon(IconName::MonitorSmartphone)
        .status(status("notify-desktop"));
    desktop_row = match model.desktop_blocked {
        Some(why) => desktop_row.reason(t(why).into()),
        None => desktop_row.hint(t("notify.desktop.hint")),
    };
    let desktop_row = desktop_row.child(probed(
        "notify-desktop-switch",
        Toggle::new(
            "notify-desktop-switch",
            t("notify.desktop.label"),
            model.desktop_on,
        )
        .fit(Fit::Row)
        .disabled(model.desktop_blocked.is_some())
        .on_change(move |on, window, cx| on_desktop(Change::Desktop(on), window, cx)),
    ));
    groups = groups.child(
        div()
            .flex()
            .flex_col()
            .child(
                SettingsGroup::new("notify-device", t("settingsRedesign.notify.group.device"))
                    .card(vec![
                        RevealTarget::row("notify-desktop", move |ring| {
                            desktop_row.ring(ring).into_any_element()
                        })
                        .into_any_element(),
                    ]),
            )
            .child(moved_footnote(actions.open_voice)),
    );

    let head = section_head(
        t("settingsRedesign.nav.group.app"),
        t("notify.title"),
        t("notify.sub"),
    );
    div()
        .id("notify-section")
        .flex()
        .flex_col()
        .child(Section::new(head).block(groups).into_div())
        .into_any_element()
}

/// The text `notify.title.dm` and friends as the client's notifier needs them: `strings::tf` as the client's [`Text`].
///
/// [`Text`]: dilla_client::features::notify::Text
pub fn text() -> dilla_client::features::notify::Text {
    std::sync::Arc::new(tf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::features::notify::{
        KEY_DEFAULT, KEY_DESKTOP, KEY_SOUND_RING, KEY_SOUND_VOICE, KEY_SOUNDS,
    };
    use dilla_client::state::UserId;

    fn state() -> AppState {
        AppState {
            communities: vec![
                Community {
                    id: CommunityId([1; 16]),
                    name: "Midgard Crew".into(),
                    owner: UserId([9; 16]),
                    policy_version: 0,
                },
                Community {
                    id: CommunityId([2; 16]),
                    name: "Northern Lights".into(),
                    owner: UserId([9; 16]),
                    policy_version: 0,
                },
            ],
            ..AppState::default()
        }
    }

    fn settings(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_rows_are_the_prototypes_four_and_two_with_no_server() {
        let m = model(&state(), None, &settings(&[]));
        let server = m.server.expect("the first server stands in");
        assert_eq!(server.name, "Midgard Crew");
        assert_eq!(server.mode, NotifyMode::Mentions);
        assert!(server.everyone_notifies);
        assert_eq!(sounds(&settings(&[])), (true, true));
        assert_eq!(m.servers.len(), 2);
        let m = model(&AppState::default(), None, &settings(&[]));
        assert!(m.server.is_none());
    }

    #[test]
    fn the_selected_server_wins_and_its_values_are_shown() {
        let selected = CommunityId([2; 16]);
        let src = settings(&[
            (KEY_DEFAULT, "everything"),
            (&key_community_everyone(selected), "1"),
        ]);
        let server = model(&state(), Some(selected), &src).server.unwrap();
        assert_eq!(server.name, "Northern Lights");
        assert_eq!(server.mode, NotifyMode::All, "the device default stands in");
        assert!(!server.everyone_notifies);
    }

    #[test]
    fn desktop_is_on_only_with_permission_and_not_switched_off() {
        let mut s = state();
        assert!(model(&s, None, &settings(&[])).desktop_on);
        assert!(!model(&s, None, &settings(&[(KEY_DESKTOP, "off")])).desktop_on);
        s.notify.permission = Permission::Default;
        let m = model(&s, None, &settings(&[]));
        assert!(!m.desktop_on && m.desktop_blocked.is_none());
        s.notify.permission = Permission::Denied;
        assert_eq!(
            model(&s, None, &settings(&[])).desktop_blocked,
            Some("notify.permission.denied")
        );
        s.notify.permission = Permission::Unsupported;
        assert_eq!(
            model(&s, None, &settings(&[])).desktop_blocked,
            Some("notify.permission.unsupported")
        );
    }

    /// Live bug T9: the old single switch's off shows both switches off; each one written since shows its own value, and
    /// a change writes only its own key, under the value the client writes.
    #[test]
    fn the_sound_switches_show_and_write_their_own_keys() {
        let m = sounds(&settings(&[(KEY_SOUNDS, "off")]));
        assert_eq!(m, (false, false));
        let mut prefs = settings(&[(KEY_SOUNDS, "off")]);
        apply_local(&mut prefs, Change::VoiceSounds(true));
        let m = sounds(&prefs);
        assert_eq!(m, (true, false));
        assert_eq!(prefs.get(KEY_SOUND_VOICE).map(String::as_str), Some("on"));
        apply_local(&mut prefs, Change::RingSound(true));
        apply_local(&mut prefs, Change::VoiceSounds(false));
        let m = sounds(&prefs);
        assert_eq!(m, (false, true));
        assert_eq!(prefs.get(KEY_SOUND_RING).map(String::as_str), Some("on"));
    }
}
