//! Settings -> Keyboard (packages/web/src/screens/settings/Keyboard.tsx; the redesign's rows, plan 2026-12-17 Task 11).
//!
//! Two groups of [`SettingsRow`]s. **Voice keys**: Mute and Deafen print the key bound now and carry **Change** and, once
//! changed, **Reset**; Change listens for the next chord as the Voice section's push-to-talk key does ("Press a key…",
//! Escape cancels, Tab leaves): a chord that types text, or that another shortcut uses ("Already used for {action}", D6), is
//! refused in the row's hint and the capture goes on. A key that was accepted but not kept says so in its row
//! ([`settings_status`]: the key it is back to, Try again). Push to talk is **read only** here: its keycaps, a hint, and a
//! "Voice & audio" button that opens that section at its "Push to talk key" row ([`PTT_ANCHOR`]) through the host's guard.
//! The last row of the group is the switch "Shortcuts work in other apps" (#161, D3: the device's, off by default;
//! `native::global_keys`), still named that for a screen reader; where the session has no backend or no portal it is
//! disabled with the reason, and while it is on each voice row's hint says what became of its shortcut. **Fixed
//! shortcuts** lists [`super::keys::SHORTCUTS`]'s fixed rows, one keycap per key (`⌘` and `⌥` are Ctrl and Alt off macOS).
//! The keys are the instance's prefs ([`VoiceKeys`]); a fixture's window, which has no client, keeps push to talk's in the
//! section.

use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::voice_prefs::ptt::{self, Capture, Chord, HeldModifiers};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::key_hint::KeyHint;
use dilla_desktop_ui::components::server_settings::layout as server_layout;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, settings, text};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div,
};

use dilla_desktop_ui::components::toggle::{Fit, Toggle};

use super::keys::{SHORTCUTS, Shortcut};
use crate::native::global_keys::{self, Registration, Unsupported};
use crate::router::UserSection;
use crate::screens::notify;
use crate::screens::settings_reveal;
use crate::screens::settings_status::{self, Retry};
use crate::screens::voice::keys::{self as voice_keys, Refusal, VoiceAction, VoiceKeys};
use crate::screens::voice_settings::section::PTT_ANCHOR;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

/// The section's id in `settings_status`'s keys.
const SECTION: SectionId = SectionId::User(UserSection::Keyboard);

/// `Keyboard.tsx` `caps`: a chord such as `⌘+⇧+M` is drawn as one keycap per key (`+` followed by nothing is a key).
pub fn caps(chord: &str) -> Vec<String> {
    let chars: Vec<char> = chord.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '+' && i + 1 < chars.len() {
            out.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    out.push(current);
    out
}

/// `Keyboard.tsx` `platformKeys`: ⌘ and ⌥ on macOS, Ctrl and Alt on Windows and Linux.
pub fn platform_keys(chord: &str, apple: bool) -> Vec<String> {
    caps(chord)
        .into_iter()
        .map(|k| {
            if apple {
                k
            } else {
                match k.as_str() {
                    "⌘" => "Ctrl".to_owned(),
                    "⌥" => "Alt".to_owned(),
                    _ => k,
                }
            }
        })
        .collect()
}

/// The keycaps of a chord as GPUI writes it (`ctrl-shift-m`), the way the table prints the fixed ones.
pub fn chord_keys(keystroke: &str, apple: bool) -> Vec<String> {
    Chord::parse(keystroke).map_or_else(Vec::new, |c| platform_keys(&c.printed(), apple))
}

/// Whether this build runs on macOS (`isApplePlatform`).
pub fn is_apple() -> bool {
    cfg!(target_os = "macos")
}

/// One printed row: the action's name and its keycaps (none: push to talk has no key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub action: &'static str,
    /// The row's search anchor (`settings_index`: `keyboard-<action>`).
    pub anchor: &'static str,
    pub keys: Vec<String>,
    /// The voice action the row rebinds; `None`: a fixed shortcut.
    pub voice: Option<VoiceAction>,
    /// The row's key is not its default (Reset shows).
    pub changed: bool,
    /// The voice action that the person has on the row's chord, for a shortcut that stands back for it.
    pub taken: Option<VoiceAction>,
}

/// The search anchor of the row whose action is the key `action` (`settings_index`: `keyboard-<action>`).
fn anchor_of(action: &str) -> &'static str {
    match action {
        "signalSettings.keyboard.search" => "keyboard-search",
        "signalSettings.keyboard.mute" => "keyboard-mute",
        "signalSettings.keyboard.deafen" => "keyboard-deafen",
        "signalSettings.keyboard.ptt" => "keyboard-ptt",
        "signalSettings.keyboard.searchSlash" => "keyboard-search-slash",
        "keyboard.searchChannelAction" => "keyboard-search-channel",
        "settingsRedesign.keyboard.openSettings" => "keyboard-open-settings",
        "signalSettings.keyboard.close" => "keyboard-close",
        "signalSettings.keyboard.jump" => "keyboard-jump",
        "keyboard.dmCallAction" => "keyboard-dm-call",
        "signalSettings.keyboard.members" => "keyboard-members",
        "signalSettings.keyboard.threads" => "keyboard-threads",
        _ => "keyboard-jump-unread",
    }
}

fn voice_row(action: VoiceAction, apple: bool, keys: &VoiceKeys) -> Row {
    let key = keys.get(action);
    Row {
        action: t(voice_keys::action_name(action)),
        anchor: anchor_of(voice_keys::action_name(action)),
        keys: key.map_or_else(Vec::new, |k| chord_keys(k, apple)),
        voice: Some(action),
        changed: key != VoiceKeys::default_of(action),
        taken: None,
    }
}

/// The rows of Voice keys, in order: Mute, Deafen, Push to talk, on `keys`.
pub fn voice_rows(apple: bool, keys: &VoiceKeys) -> Vec<Row> {
    VoiceAction::ALL
        .into_iter()
        .map(|action| voice_row(action, apple, keys))
        .collect()
}

/// The rows of Fixed shortcuts, in the order of [`SHORTCUTS`], beside the voice keys `keys`.
pub fn fixed_rows(apple: bool, keys: &VoiceKeys) -> Vec<Row> {
    SHORTCUTS
        .iter()
        .filter(|s: &&Shortcut| s.voice.is_none())
        .map(|s| Row {
            action: t(s.label),
            anchor: anchor_of(s.action),
            keys: platform_keys(t(s.chord), apple),
            voice: None,
            changed: false,
            taken: s
                .stands_back
                .then(|| voice_keys::taken_by(s.keystroke, keys))
                .flatten(),
        })
        .collect()
}

/// Every row of the table, in the order the section draws them: the voice rows, then the fixed ones.
pub fn rows(apple: bool, keys: &VoiceKeys) -> Vec<Row> {
    let mut out = voice_rows(apple, keys);
    out.extend(fixed_rows(apple, keys));
    out
}

/// What the hint of a listening row says about a refused chord.
pub fn refusal_text(refusal: Refusal) -> String {
    match refusal {
        Refusal::TypesText => t("settings.voice.pttRefused").to_owned(),
        Refusal::UsedBy(action) => {
            // A shortcut of the table is named as its row is ("Open search"); a binding elsewhere by its own name.
            let name = SHORTCUTS
                .iter()
                .find(|s| s.action == action)
                .map_or(action, |s| s.label);
            tf("signalSettings.keyboard.usedBy", &[("action", t(name))])
        }
    }
}

/// Whether this platform's system-wide shortcuts need the Input Monitoring permission (macOS, Task 15).
const INPUT_MONITORING: bool = cfg!(target_os = "macos");

/// Why system-wide shortcuts are not available (#161), as the switch's row says it.
pub fn global_reason(why: Unsupported) -> &'static str {
    global_reason_on(why, INPUT_MONITORING)
}

/// [`global_reason`] where `input_monitoring` says whether the platform asks for Input Monitoring (macOS): there a denied
/// permission says where to allow it (Task 15 review I4; the system prompts only once).
pub fn global_reason_on(why: Unsupported, input_monitoring: bool) -> &'static str {
    t(match why {
        Unsupported::PermissionDenied if input_monitoring => {
            "signalSettings.keyboard.globalInputMonitoring"
        }
        Unsupported::NoPortal => "signalSettings.keyboard.globalNoPortal",
        Unsupported::PortalRefused => "signalSettings.keyboard.globalRefused",
        Unsupported::NoBackend => "signalSettings.keyboard.globalNoBackend",
        Unsupported::NotOnLayout => "signalSettings.keyboard.globalNotOnLayout",
        Unsupported::TakenOnLayout => "signalSettings.keyboard.globalTakenOnLayout",
        Unsupported::PermissionDenied => "signalSettings.keyboard.globalDenied",
    })
}

/// What a voice row says about its system-wide shortcut while the switch is on: it works, the system's dialog waits, the
/// trigger the system assigned (changed in the system's settings), or why it does not work.
pub fn registration_note(registration: &Registration) -> String {
    registration_note_on(registration, INPUT_MONITORING)
}

/// [`registration_note`] where `input_monitoring` says whether the platform asks for Input Monitoring (macOS): there a
/// row waiting for the permission says where to allow it (Task 15 review I4).
pub fn registration_note_on(registration: &Registration, input_monitoring: bool) -> String {
    match registration {
        Registration::Active => t("signalSettings.keyboard.globalActive").to_owned(),
        Registration::NeedsPermission if input_monitoring => {
            t("signalSettings.keyboard.globalInputMonitoring").to_owned()
        }
        Registration::NeedsPermission => t("signalSettings.keyboard.globalWaiting").to_owned(),
        // The person cleared the trigger in the system's settings (review M6).
        Registration::Assigned { trigger } if trigger.trim().is_empty() => {
            t("signalSettings.keyboard.globalUnassigned").to_owned()
        }
        Registration::Assigned { trigger } => tf(
            "signalSettings.keyboard.globalAssigned",
            &[("trigger", trigger)],
        ),
        Registration::Unsupported(why) => global_reason_on(*why, input_monitoring).to_owned(),
    }
}

/// The section's intro: with the switch on it no longer says the shortcuts work only in Dilla's window (review M5).
pub fn section_body(cx: &App) -> &'static str {
    if global_keys::on(cx) {
        t("signalSettings.keyboard.bodyGlobal")
    } else {
        t("settingsRedesign.keyboard.intro")
    }
}

/// Push to talk's hint under its key in Settings -> Voice: with the switch on it says the key works in other apps too,
/// not only while Dilla's window is active (review I2).
pub fn ptt_hint(cx: &App) -> &'static str {
    if global_keys::on(cx) {
        t("signalSettings.voice.pttHintGlobal")
    } else {
        t("signalSettings.voice.pttHint")
    }
}

/// What Settings -> Voice says while push to talk's key listens, as [`ptt_hint`] does.
pub fn ptt_prompt(cx: &App) -> &'static str {
    if global_keys::on(cx) {
        t("signalSettings.voice.pttPromptGlobal")
    } else {
        t("settings.voice.pttPrompt")
    }
}

/// The switch "Work in other apps" (D3: off by default; disabled with the reason where the session has no backend or no
/// portal). The last row of Voice keys; the switch's accessible name stays "Shortcuts work in other apps".
pub fn global_switch(cx: &App) -> SettingsRow {
    let support = global_keys::support(cx);
    let hint = match support {
        Some(Err(why)) => global_reason(why),
        _ => t("signalSettings.keyboard.globalHint"),
    };
    SettingsRow::new("keyboard-global", t("settingsRedesign.keyboard.otherApps"))
        .hint(hint)
        .child(
            Toggle::new(
                "keyboard-global-switch",
                t("settingsRedesign.keyboard.otherAppsName"),
                global_keys::on(cx),
            )
            .fit(Fit::Row)
            // A switch that is on can always be turned off (review M1).
            .disabled(matches!(support, Some(Err(_))) && !global_keys::on(cx))
            .on_change(|on, _, cx| global_keys::set_enabled(on, cx)),
        )
}

/// "Voice & audio": that section through the host's guard (a draft asks first), then its "Push to talk key" row. Without a
/// host in this window, the app's own route.
///
/// The "Push to talk key" row is drawn only in push-to-talk mode, and the Input mode row has no reveal anchor, so in another
/// mode the section just opens ([`reveal_anchor`]).
fn open_voice(ptt_mode: bool, window: &mut Window, cx: &mut App) {
    let anchor = reveal_anchor(ptt_mode);
    let reveal = move |window: &Window, cx: &mut App| {
        if let Some(anchor) = anchor {
            settings_reveal::request(window.window_handle(), anchor, cx);
        }
    };
    if crate::screens::settings_host::open_user_section(UserSection::Voice, window, cx) {
        reveal(window, cx);
        return;
    }
    if let Some(Some(app)) = window.root::<crate::app::AppView>() {
        app.update(cx, |app, cx| {
            app.open_route(
                &crate::router::Route::Settings(Some(UserSection::Voice)),
                window,
                cx,
            );
        });
        reveal(window, cx);
    }
}

/// The row of Voice & audio the button asks for: the push-to-talk key when that row is drawn, else none.
pub fn reveal_anchor(ptt_mode: bool) -> Option<&'static str> {
    ptt_mode.then_some(PTT_ANCHOR)
}

/// The status key of a voice row.
fn row_key(action: VoiceAction) -> &'static str {
    match action {
        VoiceAction::Mute => "keyboard-mute",
        VoiceAction::Deafen => "keyboard-deafen",
        VoiceAction::PushToTalk => "keyboard-ptt",
    }
}

/// The section's state: which voice row listens, why the last chord was refused, the Change buttons' focus, and push to
/// talk's key in a window without a client. Mute and deafen are the device's (`voice::keys::bound`, Jonas 2026-11-30).
pub struct KeyboardSection {
    client: Option<Rc<Client>>,
    /// Push to talk's key in a fixture's window (no client to read it from); `None`: not shown.
    local_ptt: Option<Option<String>>,
    pub capturing: Option<VoiceAction>,
    /// The listening capture's token (`voice::keys::stop_listening`).
    token: Option<u64>,
    pub refusal: Option<Refusal>,
    /// Mute's and deafen's Change buttons ([`index`]).
    pub change: [FocusHandle; 2],
    _blur: Vec<Subscription>,
}

/// The Change button of a rebindable action; push to talk's key is not changed here.
fn index(action: VoiceAction) -> Option<usize> {
    match action {
        VoiceAction::Mute => Some(0),
        VoiceAction::Deafen => Some(1),
        VoiceAction::PushToTalk => None,
    }
}

impl KeyboardSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let change = [
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        ];
        // Leaving a row's button (Tab, a click elsewhere) ends that row's capture, not one another row started since.
        let blur = [VoiceAction::Mute, VoiceAction::Deafen]
            .into_iter()
            .filter_map(|action| {
                let i = index(action)?;
                Some(cx.on_blur(&change[i], window, move |this, _, cx| {
                    if this.capturing == Some(action) {
                        this.end_capture(cx);
                    }
                }))
            })
            .collect();
        // Whether this session can have system-wide shortcuts (the portal is probed once per app).
        global_keys::probe(cx);
        Self {
            client: None,
            local_ptt: None,
            capturing: None,
            token: None,
            refusal: None,
            change,
            _blur: blur,
        }
    }

    /// The voice keys the rows show: mute and deafen as bound on this device, push to talk from the client's prefs (else
    /// the section's own).
    pub fn keys(&self, cx: &App) -> VoiceKeys {
        let ptt = match (&self.client, &self.local_ptt) {
            (Some(client), _) => VoiceKeys::read(None, Some(&client.prefs())).ptt,
            (None, Some(local)) => local.clone(),
            (None, None) => None,
        };
        VoiceKeys {
            ptt,
            ..voice_keys::bound(cx)
        }
    }

    /// A window without a client (a fixture's) shows `chord` as push to talk's key.
    pub fn show_fixture_ptt(&mut self, chord: Option<String>, cx: &mut Context<Self>) {
        self.local_ptt = Some(chord);
        cx.notify();
    }

    /// The key `action` kept from before "Refuse all printable" (Jonas 2026-11-30) that no longer binds because it types
    /// text, as the row prints it (`-`, `§`): mute and deafen use their default meanwhile, push to talk has no key. The
    /// row says so and shows Reset until the key is changed or reset ([`VoiceKeys::dropped`]).
    pub fn dropped(&self, action: VoiceAction, cx: &App) -> Option<String> {
        let prefs = match action {
            VoiceAction::PushToTalk => self.client.as_ref()?.prefs(),
            VoiceAction::Mute | VoiceAction::Deafen => voice_keys::device(cx)?,
        };
        VoiceKeys::dropped(&prefs, action).map(|k| chord_keys(&k, is_apple()).join("+"))
    }

    /// Change: `action`'s row listens for the next chord (its button keeps the focus); pressed again it cancels. Another
    /// row's capture ends first. Push to talk is not changed here.
    pub fn toggle_capture(
        &mut self,
        action: VoiceAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = index(action) else {
            return;
        };
        let again = self.capturing == Some(action);
        self.end_capture(cx);
        if again {
            return;
        }
        self.capturing = Some(action);
        self.refusal = None;
        let focus = self.change[i].clone();
        focus.focus(window, cx);
        let (me, me_cancel) = (cx.weak_entity(), cx.weak_entity());
        self.token = Some(voice_keys::listen(
            window,
            &focus,
            Rc::new(move |key, modifiers, window, cx| {
                me.update(cx, |this, cx| this.capture_key(key, modifiers, window, cx))
                    .is_ok()
            }),
            Rc::new(move |cx| {
                // Another capture took over: this one shows it no longer listens.
                me_cancel
                    .update(cx, |this, cx| {
                        this.token = None;
                        this.end_capture(cx);
                    })
                    .ok();
            }),
            cx,
        ));
        cx.notify();
    }

    /// The next key of a capture: it binds, is refused (the capture goes on), or cancels.
    pub fn capture_key(
        &mut self,
        key: &str,
        modifiers: HeldModifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.capturing else {
            return;
        };
        match ptt::capture(key, modifiers) {
            Capture::Cancel => self.end_capture(cx),
            Capture::Wait => {}
            Capture::Refused => self.refusal = Some(Refusal::TypesText),
            Capture::Accepted(chord) => {
                match voice_keys::check_chord(&chord, &self.keys(cx), action, cx) {
                    Ok(()) => {
                        self.end_capture(cx);
                        self.set(action, Some(&chord), window, cx);
                    }
                    Err(refusal) => self.refusal = Some(refusal),
                }
            }
        }
        cx.notify();
    }

    /// The capture ends without a key.
    pub fn end_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.token.take() {
            voice_keys::stop_listening(token, cx);
        }
        if self.capturing.take().is_some() {
            self.refusal = None;
            cx.notify();
        }
    }

    /// The key `action` shows now, as its row prints it (what a failed save is "back to").
    fn label_of(&self, action: VoiceAction, cx: &App) -> SharedString {
        match self.keys(cx).get(action) {
            Some(k) => chord_keys(k, is_apple()).join("+").into(),
            None => t("settings.voice.pttNone").into(),
        }
    }

    /// Writes `action`'s key (`None`: Reset, its default) on this device, bound in every window, and says in its row how it
    /// went: "Saved", or the key it is back to with Try again, which writes it again. Push to talk is the Voice section's.
    pub fn set(
        &mut self,
        action: VoiceAction,
        chord: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index(action).is_none() {
            return;
        }
        let previous = self.label_of(action, cx);
        // The app's key; recorded for the account (ruling R20) once it is set here.
        let saved = voice_keys::set_key(action, chord, cx).inspect(|()| {
            if let Some(client) = &self.client
                && let Some(mark) = client.sync().record_key(action, chord)
            {
                // Synced keys of this action wait until the state carries this record.
                voice_keys::set_locally(client.serial(), action, mark, cx);
            }
        });
        if saved.is_err() {
            log::warn!("keyboard: a voice key was not saved");
        }
        // The retry lives in the status store, which outlives this view: it holds the view weakly.
        let me = cx.weak_entity();
        let chord: Option<String> = chord.map(str::to_owned);
        let retry: Retry = Rc::new(move |window, cx| {
            let chord = chord.clone();
            me.update(cx, |this, cx| {
                this.set(action, chord.as_deref(), window, cx)
            })
            .ok();
        });
        notify::follow(
            saved.map(|_| ()),
            (SECTION, row_key(action)),
            previous,
            retry,
            window,
            cx,
        );
        cx.notify();
    }

    /// The control of Mute's or Deafen's row: its keycaps (or the prompt), Reset once changed, and Change.
    fn voice_controls(&self, row: &Row, action: VoiceAction, me: &Entity<Self>) -> AnyElement {
        let listening = self.capturing == Some(action);
        let i = index(action).unwrap_or_default();
        let key: AnyElement = if listening {
            line(
                t("signalSettings.voice.pttListening"),
                text::XS,
                root_line_height(text::XS),
                color::FG,
            )
            .into_any_element()
        } else {
            keycaps(("keyboard-keys-voice", i), &row.keys)
        };
        let change = {
            let me = me.clone();
            Button::new(
                ("keyboard-change", i),
                if listening {
                    t("signalSettings.voice.pttCancel")
                } else {
                    t("signalSettings.keyboard.change")
                },
            )
            .size(ButtonSize::SettingsRow)
            .focus_handle(&self.change[i])
            .on_click(move |_, window, cx| {
                me.update(cx, |this, cx| this.toggle_capture(action, window, cx));
            })
        };
        let reset = (row.changed && !listening).then(|| {
            let me = me.clone();
            Button::new(("keyboard-reset", i), t("signalSettings.keyboard.reset"))
                .size(ButtonSize::SettingsRow)
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| {
                    me.update(cx, |this, cx| this.set(action, None, window, cx));
                })
        });
        div()
            .flex()
            .items_center()
            .gap(server_layout::ROW_GAP)
            .child(key)
            .children(reset)
            .child(change)
            .into_any_element()
    }
}

/// A chord's keycaps, or "No key set" when it has none.
fn keycaps(id: (&'static str, usize), keys: &[String]) -> AnyElement {
    if keys.is_empty() {
        return line(
            t("settings.voice.pttNone"),
            text::XS,
            root_line_height(text::XS),
            color::FG_2,
        )
        .into_any_element();
    }
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    KeyHint::new(id, &keys).into_any_element()
}

impl Render for KeyboardSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let me = cx.entity();
        let apple = is_apple();
        let wid = window.window_handle().window_id();
        let keys = self.keys(cx);
        let ptt_mode = self.client.as_ref().is_some_and(|c| {
            c.voice_prefs().values().mode == dilla_client::features::voice_prefs::InputMode::Ptt
        });

        // ---- Voice keys
        let mut voice = Vec::new();
        for mut row in voice_rows(apple, &keys) {
            let Some(action) = row.voice else { continue };
            let id = row_key(action);
            // A key that no longer binds (it types text) is named in its row's hint, with Reset.
            let dropped = self.dropped(action, cx);
            row.changed |= dropped.is_some();
            let registration = global_keys::registration(action, cx).map(|r| registration_note(&r));
            let hint = if self.capturing == Some(action) {
                Some(match self.refusal {
                    Some(refusal) => refusal_text(refusal),
                    None => t("signalSettings.keyboard.prompt").to_owned(),
                })
            } else if let Some(key) = &dropped {
                Some(tf("signalSettings.keyboard.dropped", &[("key", key)]))
            } else if action == VoiceAction::PushToTalk {
                // Where its release delay is set, then what became of the shortcut in other apps.
                let hint = t("settingsRedesign.keyboard.pttHint");
                Some(match registration {
                    Some(note) => format!("{hint}. {note}"),
                    None => hint.to_owned(),
                })
            } else {
                registration
            };
            let mut settings_row = SettingsRow::new(id, row.action)
                .status(settings_status::status(wid, (SECTION, id.into()), cx));
            if let Some(hint) = hint {
                settings_row = settings_row.hint(hint);
            }
            let control = if action == VoiceAction::PushToTalk {
                div()
                    .flex()
                    .items_center()
                    .gap(server_layout::ROW_GAP)
                    .child(keycaps(("keyboard-keys-voice", 2), &row.keys))
                    .child(
                        Button::new(
                            "keyboard-open-voice",
                            t("settingsRedesign.keyboard.openVoice"),
                        )
                        .size(ButtonSize::SettingsRow)
                        .on_click(move |_, window, cx| open_voice(ptt_mode, window, cx)),
                    )
                    .into_any_element()
            } else {
                self.voice_controls(&row, action, &me)
            };
            voice.push(crate::screens::settings_reveal::anchored(
                row.anchor,
                settings_row.child(control),
            ));
        }
        // The last row of the group: the switch, named "Shortcuts work in other apps".
        voice.push(crate::screens::settings_reveal::anchored(
            "keyboard-global",
            global_switch(cx),
        ));

        // ---- Fixed shortcuts
        let fixed: Vec<AnyElement> = fixed_rows(apple, &keys)
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let mut settings_row = SettingsRow::new(("keyboard-fixed", i), row.action);
                if let Some(action) = row.taken {
                    let by = Refusal::UsedBy(voice_keys::action_name(action));
                    settings_row = settings_row.hint(refusal_text(by));
                }
                crate::screens::settings_reveal::anchored(
                    row.anchor,
                    settings_row.child(keycaps(("keyboard-keys", i), &row.keys)),
                )
            })
            .collect();

        let head = section_head(
            t("settingsRedesign.nav.group.app"),
            t("keyboard.title"),
            section_body(cx),
        );
        Section::new(head)
            .block(
                div()
                    .flex()
                    .flex_col()
                    .gap(settings::GROUP_GAP)
                    .child(
                        SettingsGroup::new(
                            "keyboard-voice",
                            t("settingsRedesign.keyboard.group.voice"),
                        )
                        .note(t("settingsRedesign.keyboard.voiceNote"))
                        .card(voice),
                    )
                    .child(
                        SettingsGroup::new(
                            "keyboard-fixed-group",
                            t("settingsRedesign.keyboard.group.fixed"),
                        )
                        .card(fixed),
                    ),
            )
            .into_div()
    }
}

/// The section's view for this window, kept across draws, holding the frame's client (let go on release).
pub fn section_view(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Entity<KeyboardSection> {
    let view = window.use_keyed_state("keyboard-section", cx, KeyboardSection::new);
    let client = ctx.client.clone();
    view.update(cx, |v, _| v.client = client);
    if let Some(client) = &ctx.client {
        crate::release::hold(
            client,
            &view,
            |v, cx| {
                v.client = None;
                v.end_capture(cx);
            },
            cx,
        );
    }
    view
}

/// The section: its heading and body, then the two groups.
pub fn view(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    section_view(ctx, window, cx).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The button asks for the push-to-talk key row only where that row is drawn; a refusal names the row as drawn.
    #[test]
    fn the_button_reveals_the_ptt_row_only_in_ptt_mode_and_refusals_use_row_names() {
        assert_eq!(reveal_anchor(true), Some(PTT_ANCHOR));
        assert_eq!(reveal_anchor(false), None);
        assert_eq!(
            refusal_text(Refusal::UsedBy("signalSettings.keyboard.search")),
            "Already used for Open search"
        );
    }

    #[test]
    fn a_chord_is_one_keycap_per_key() {
        assert_eq!(caps("⌘+⇧+M"), ["⌘", "⇧", "M"]);
        assert_eq!(caps("Ctrl+/"), ["Ctrl", "/"]);
        assert_eq!(caps("Esc"), ["Esc"]);
        assert_eq!(caps("Ctrl++"), ["Ctrl", "+"]);
    }

    #[test]
    fn off_macos_command_and_option_become_ctrl_and_alt() {
        assert_eq!(platform_keys("⌘+⌥+K", false), ["Ctrl", "Alt", "K"]);
        assert_eq!(platform_keys("⌘+⇧+M", true), ["⌘", "⇧", "M"]);
    }

    /// The Keyboard section lists exactly the bindings `keys.rs` registers: the voice rows first (push to talk after
    /// Deafen), then the fixed ones in the table's order, each chord a keystroke GPUI parses, no two rows on one keystroke.
    #[test]
    fn keyboard_table_matches_bindings() {
        let apple = false;
        let printed = rows(apple, &VoiceKeys::default());
        assert_eq!(printed.len(), SHORTCUTS.len() + 1);
        let fixed: Vec<&Row> = printed.iter().filter(|r| r.voice.is_none()).collect();
        for (row, s) in fixed
            .iter()
            .zip(SHORTCUTS.iter().filter(|s| s.voice.is_none()))
        {
            assert_eq!(row.action, t(s.label));
            assert_eq!(row.keys, platform_keys(t(s.chord), apple));
            assert!(!row.keys.is_empty());
        }
        for s in SHORTCUTS {
            gpui::Keystroke::parse(s.keystroke)
                .unwrap_or_else(|e| panic!("{} does not parse: {e:?}", s.keystroke));
        }
        let mut seen: Vec<&str> = SHORTCUTS.iter().map(|s| s.keystroke).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), SHORTCUTS.len(), "two rows share a keystroke");
        // The voice rows print the same as the web's copy for their defaults.
        assert_eq!(printed[0].keys, ["Ctrl", "⇧", "M"]);
        assert_eq!(printed[0].keys, platform_keys(t(SHORTCUTS[0].chord), apple));
        assert_eq!(printed[1].keys, platform_keys(t(SHORTCUTS[1].chord), apple));
        assert!(printed[2].keys.is_empty(), "push to talk has no key");
        assert_eq!(printed[3].keys, ["Ctrl", "K"]);
        assert!(printed.iter().all(|r| !r.changed));
    }

    /// The rows by their copy: Voice keys (Mute, Deafen, Push to talk), then Fixed shortcuts with the search rows named by
    /// what they do and "Open settings" added.
    #[test]
    fn the_rows_are_the_voice_keys_then_the_fixed_shortcuts() {
        let actions: Vec<&str> = rows(false, &VoiceKeys::default())
            .iter()
            .map(|r| r.action)
            .collect();
        assert_eq!(
            actions,
            [
                "Mute",
                "Deafen",
                "Push to talk",
                "Open search",
                "Open search (alternate key)",
                "Search this channel",
                "Open settings",
                "Close a window",
                "Jump to present",
                "Call the open direct message",
                "Show or hide members",
                "Show or hide threads, or a call’s chat",
                "Jump to the first unread message",
            ]
        );
    }

    /// The row of a pane's shortcut says who has its keys, when it is one of the person's own.
    #[test]
    fn a_shortcut_that_stands_back_says_so() {
        let taken = |anchor: &str, keys: &VoiceKeys| {
            let rows = rows(false, keys);
            let taken = rows.iter().filter(|r| r.taken.is_some()).count();
            let row = rows.iter().find(|r| r.anchor == anchor);
            (row.expect("the row").taken, taken)
        };
        let members = |keys: &VoiceKeys| taken("keyboard-members", keys);
        let threads = |keys: &VoiceKeys| taken("keyboard-threads", keys);
        let mine = |mute: &str, ptt: Option<&str>| VoiceKeys {
            mute: mute.into(),
            ptt: ptt.map(Into::into),
            ..VoiceKeys::default()
        };
        assert_eq!(members(&VoiceKeys::default()), (None, 0));
        assert_eq!(
            members(&mine("cmd-shift-p", None)),
            (Some(VoiceAction::Mute), 1)
        );
        let ptt = mine(VoiceKeys::DEFAULT_MUTE, Some("ctrl-shift-p"));
        assert_eq!(members(&ptt), (Some(VoiceAction::PushToTalk), 1));
        assert_eq!(threads(&ptt), (None, 1));
        let ptt = mine(VoiceKeys::DEFAULT_MUTE, Some("cmd-shift-t"));
        assert_eq!(threads(&ptt), (Some(VoiceAction::PushToTalk), 1));
    }

    /// A rebound key prints through `platform_keys`, as the fixed ones do, and shows Reset.
    #[test]
    fn a_rebound_key_prints_as_bound() {
        let keys = VoiceKeys {
            mute: "ctrl-alt-f9".into(),
            deafen: VoiceKeys::DEFAULT_DEAFEN.into(),
            ptt: Some("ctrl-space".into()),
        };
        let off = voice_rows(false, &keys);
        assert_eq!(off[0].keys, ["Ctrl", "Alt", "F9"]);
        assert!(off[0].changed && !off[1].changed);
        assert_eq!(off[2].keys, ["Ctrl", "Space"]);
        assert!(off[2].changed);
        let mac = voice_rows(true, &keys);
        assert_eq!(mac[0].keys, ["⌘", "⌥", "F9"]);
    }

    /// Task 15 review I4: on macOS a row waiting for, or denied, the Input Monitoring permission says where to allow it;
    /// elsewhere the rows keep their words.
    #[test]
    fn a_mac_row_says_where_to_allow_input_monitoring() {
        let allow = "Allow Dilla in System Settings → Privacy & Security → Input Monitoring";
        let denied = Registration::Unsupported(Unsupported::PermissionDenied);
        assert_eq!(
            registration_note_on(&Registration::NeedsPermission, true),
            allow
        );
        assert_eq!(registration_note_on(&denied, true), allow);
        assert_eq!(global_reason_on(Unsupported::PermissionDenied, true), allow);
        assert_eq!(
            registration_note_on(&Registration::NeedsPermission, false),
            "Waiting for your system’s permission"
        );
        assert_eq!(
            registration_note_on(&denied, false),
            "Dilla isn’t allowed to see keys pressed in other apps"
        );
        assert_eq!(
            registration_note_on(&Registration::Active, true),
            "Works in other apps"
        );
        assert_eq!(
            global_reason_on(Unsupported::NoBackend, true),
            "System-wide shortcuts aren’t available here"
        );
    }

    /// Spec §4: a row whose chord's key is not on the keyboard layout in use says so.
    #[test]
    fn not_on_layout_has_its_reason() {
        let not_on_layout = Registration::Unsupported(Unsupported::NotOnLayout);
        for input_monitoring in [false, true] {
            assert_eq!(
                registration_note_on(&not_on_layout, input_monitoring),
                "This key isn’t on your current keyboard layout"
            );
        }
    }

    /// Final review M4 (Jonas 2026-12-01 "New line for collisions"): a key another shortcut takes on the layout says so,
    /// not that the key is missing.
    #[test]
    fn taken_on_layout_has_its_own_reason() {
        let taken = Registration::Unsupported(Unsupported::TakenOnLayout);
        for input_monitoring in [false, true] {
            assert_eq!(
                registration_note_on(&taken, input_monitoring),
                "Another shortcut uses this key on your current keyboard layout"
            );
        }
    }

    #[test]
    fn a_refusal_names_its_reason() {
        assert_eq!(
            refusal_text(Refusal::UsedBy("signalSettings.keyboard.mute")),
            "Already used for Mute"
        );
        assert_eq!(
            refusal_text(Refusal::TypesText),
            t("settings.voice.pttRefused")
        );
    }

    /// The capture through a window: Change listens, Ctrl+K is refused as Search's (and opens nothing), a letter is
    /// refused, the next free chord binds mute, Reset brings the default back, Escape cancels.
    #[gpui::test]
    fn change_captures_refuses_and_resets(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        cx.update(crate::install);
        // What a refused chord must not do: open search or toggle mute (an action listener of the test's own counts).
        let searches = Rc::new(Cell::new(0));
        let mutes = Rc::new(Cell::new(0));
        cx.update(|cx| {
            let s = searches.clone();
            cx.on_action(move |_: &crate::screens::search::keys::OpenSearch, _| s.set(s.get() + 1));
            let m = mutes.clone();
            cx.on_action(move |_: &voice_keys::ToggleMute, _| m.set(m.get() + 1));
        });
        let (view, cx) = cx.add_window_view(KeyboardSection::new);
        cx.run_until_parked();
        // Outside a capture the chords act (the counters see them).
        cx.simulate_keystrokes("ctrl-k ctrl-shift-m");
        assert_eq!((searches.get(), mutes.get()), (1, 1));
        view.update_in(cx, |v, window, cx| {
            v.toggle_capture(VoiceAction::Mute, window, cx)
        });
        cx.run_until_parked();
        let state = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, cx| (v.capturing, v.refusal, v.keys(cx).mute))
        };
        assert_eq!(
            state(cx),
            (Some(VoiceAction::Mute), None, "ctrl-shift-m".into())
        );
        cx.simulate_keystrokes("ctrl-k");
        assert_eq!(
            state(cx),
            (
                Some(VoiceAction::Mute),
                Some(Refusal::UsedBy("signalSettings.keyboard.search")),
                "ctrl-shift-m".into()
            )
        );
        cx.simulate_keystrokes("ctrl-shift-d");
        assert_eq!(
            state(cx).1,
            Some(Refusal::UsedBy("signalSettings.keyboard.deafen"))
        );
        // Deafen's capture refuses mute's chord (and does not mute); back to mute's capture.
        view.update_in(cx, |v, window, cx| {
            v.toggle_capture(VoiceAction::Deafen, window, cx)
        });
        cx.simulate_keystrokes("ctrl-shift-m");
        assert_eq!(
            view.read_with(cx, |v, _| (v.capturing, v.refusal)),
            (
                Some(VoiceAction::Deafen),
                Some(Refusal::UsedBy("signalSettings.keyboard.mute"))
            )
        );
        view.update_in(cx, |v, window, cx| {
            v.toggle_capture(VoiceAction::Mute, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(
            state(cx).0,
            Some(VoiceAction::Mute),
            "switching rows keeps the new capture"
        );
        cx.simulate_keystrokes("ctrl-c");
        assert_eq!(
            state(cx).1,
            Some(Refusal::UsedBy("signalSettings.keyboard.textEditing"))
        );
        cx.simulate_keystrokes("m");
        assert_eq!(state(cx).1, Some(Refusal::TypesText));
        // None of the refused chords acted: search stayed closed and mute did not toggle.
        assert_eq!((searches.get(), mutes.get()), (1, 1));
        cx.simulate_keystrokes("ctrl-alt-f9");
        assert_eq!(state(cx), (None, None, "ctrl-alt-f9".into()));
        assert_eq!(cx.update(|_, cx| voice_keys::bound(cx).mute), "ctrl-alt-f9");
        // Escape cancels a capture and keeps the key.
        view.update_in(cx, |v, window, cx| {
            v.toggle_capture(VoiceAction::Mute, window, cx)
        });
        cx.simulate_keystrokes("escape");
        assert_eq!(state(cx), (None, None, "ctrl-alt-f9".into()));
        // Reset: the default again, bound.
        view.update_in(cx, |v, window, cx| {
            v.set(VoiceAction::Mute, None, window, cx)
        });
        assert_eq!(state(cx).2, VoiceKeys::DEFAULT_MUTE);
        assert_eq!(
            cx.update(|_, cx| voice_keys::bound(cx)),
            VoiceKeys::default()
        );
        // A change made elsewhere (another instance's Settings -> Keyboard) is what this section shows: the bound key.
        cx.update(|_, cx| voice_keys::set_key(VoiceAction::Deafen, Some("shift-f10"), cx))
            .unwrap();
        assert_eq!(view.read_with(cx, |v, cx| v.keys(cx).deafen), "shift-f10");
        let printed = view.read_with(cx, |v, cx| rows(false, &v.keys(cx))[1].keys.clone());
        assert_eq!(printed, ["⇧", "F10"]);
        cx.update(|_, cx| voice_keys::set_key(VoiceAction::Deafen, None, cx))
            .unwrap();
    }

    /// Jonas 2026-11-30, "Refuse all printable": a mute key kept from before (`-`) no longer binds. Mute's row shows its
    /// default, says why in its hint and offers Reset; Reset clears the key and the reason, and `-` toggles nothing.
    #[gpui::test]
    fn a_dropped_printable_key_says_why_until_reset(cx: &mut gpui::TestAppContext) {
        use dilla_client::prefs::Prefs;
        cx.update(crate::install);
        let root = std::env::temp_dir().join(format!(
            "dilla-keyboard-dropped-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let device = Prefs::app(&root);
        device
            .set(
                dilla_client::features::voice_prefs::values::MUTE_CHORD,
                &"-",
            )
            .unwrap();
        cx.update(|cx| voice_keys::use_device(device.clone(), cx));
        let (view, vcx) = cx.add_window_view(KeyboardSection::new);
        let note = "Your key - types text, so it no longer works. Change it or reset it.";
        assert_eq!(
            view.read_with(vcx, |v, cx| (
                v.keys(cx).mute,
                v.dropped(VoiceAction::Mute, cx)
            )),
            (VoiceKeys::DEFAULT_MUTE.into(), Some("-".into()))
        );
        assert!(
            descriptions(vcx).iter().any(|d| d == note),
            "the row says why"
        );
        assert!(
            vcx.update(|_, cx| cx.all_bindings_for_input(&[gpui::Keystroke::parse("-").unwrap()]))
                .is_empty(),
            "`-` is no binding"
        );
        view.update_in(vcx, |v, window, cx| {
            v.set(VoiceAction::Mute, None, window, cx)
        });
        assert_eq!(
            view.read_with(vcx, |v, cx| v.dropped(VoiceAction::Mute, cx)),
            None
        );
        assert!(!descriptions(vcx).iter().any(|d| d == note));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A system-wide backend that answers the same registration for every action.
    struct Answers(Registration);

    impl global_keys::Backend for Answers {
        fn register(
            &mut self,
            keys: &VoiceKeys,
            _: global_keys::Generation,
        ) -> Vec<(VoiceAction, Registration)> {
            VoiceAction::ALL
                .into_iter()
                .filter(|a| keys.get(*a).is_some())
                .map(|a| (a, self.0.clone()))
                .collect()
        }

        fn clear(&mut self) {}
    }

    /// The descriptions of the drawn window's accessibility nodes (a row's hint is its text's description).
    fn descriptions(cx: &mut gpui::VisualTestContext) -> Vec<String> {
        cx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_update()
                .map(|u| {
                    u.nodes
                        .iter()
                        .filter_map(|(_, n)| n.description().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// Review M8, M5, M6: with the switch on, each voice row draws what became of its shortcut as its hint, and the
    /// section's body no longer says shortcuts work only in Dilla's window; a trigger the person cleared in the system's
    /// settings says so instead of "In other apps: .".
    #[gpui::test]
    fn a_voice_row_draws_its_registration(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let assigned = Registration::Assigned {
            trigger: "Ctrl+Shift+M".into(),
        };
        let a = assigned.clone();
        cx.update(|cx| {
            global_keys::use_backend(
                Rc::new(move |_, _, _| Box::new(Answers(a.clone()))),
                Ok(()),
                cx,
            )
        });
        let (_, vcx) = cx.add_window_view(KeyboardSection::new);
        assert!(
            !descriptions(vcx).contains(&registration_note(&assigned)),
            "off: no row says it"
        );
        assert_eq!(
            vcx.update(|_, cx| section_body(cx)),
            t("settingsRedesign.keyboard.intro")
        );
        vcx.update(|window, cx| {
            let w = crate::screens::voice::wid(window);
            crate::screens::voice::sync(w, Default::default(), None, cx);
            global_keys::set_enabled(true, cx);
        });
        let drawn = descriptions(vcx);
        let note = "In other apps: Ctrl+Shift+M. Change it in your system settings.";
        assert_eq!(
            drawn.iter().filter(|d| *d == note).count(),
            2,
            "mute's and deafen's rows: {drawn:?}"
        );
        assert_eq!(
            vcx.update(|_, cx| section_body(cx)),
            t("signalSettings.keyboard.bodyGlobal")
        );
        assert_eq!(
            registration_note(&Registration::Assigned {
                trigger: String::new()
            }),
            "No key assigned in other apps. Set one in your system settings."
        );
        vcx.update(|_, cx| global_keys::set_enabled(false, cx));
    }

    /// Review I2: Settings -> Voice's push-to-talk hint and prompt say the key works only in Dilla's window while the
    /// switch is off, and that it works in other apps too while it is on.
    #[gpui::test]
    fn push_to_talk_says_where_it_works(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        cx.update(|cx| {
            global_keys::use_backend(
                Rc::new(|_, _, _| Box::new(Answers(Registration::Active))),
                Ok(()),
                cx,
            )
        });
        let said = |cx: &mut gpui::TestAppContext| cx.update(|cx| (ptt_hint(cx), ptt_prompt(cx)));
        assert_eq!(
            said(cx),
            (
                t("signalSettings.voice.pttHint"),
                t("settings.voice.pttPrompt")
            )
        );
        cx.update(|cx| global_keys::set_enabled(true, cx));
        let (hint, prompt) = said(cx);
        assert_eq!(
            (hint, prompt),
            (
                t("signalSettings.voice.pttHintGlobal"),
                t("signalSettings.voice.pttPromptGlobal")
            )
        );
        assert!(!hint.contains("only") && !prompt.contains("only"));
        cx.update(|cx| global_keys::set_enabled(false, cx));
    }

    /// A capture started in another window cancels the first one visibly, and a section that goes away stops listening.
    #[gpui::test]
    fn a_second_capture_cancels_the_first(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let first = cx.add_window(KeyboardSection::new);
        let second = cx.add_window(KeyboardSection::new);
        cx.run_until_parked();
        first
            .update(cx, |v, window, cx| {
                v.toggle_capture(VoiceAction::Mute, window, cx)
            })
            .unwrap();
        second
            .update(cx, |v, window, cx| {
                v.toggle_capture(VoiceAction::Deafen, window, cx)
            })
            .unwrap();
        let capturing = |w: &gpui::WindowHandle<KeyboardSection>, cx: &mut gpui::TestAppContext| {
            w.update(cx, |v, _, _| v.capturing).unwrap()
        };
        assert_eq!(capturing(&first, cx), None, "the first shows it stopped");
        assert_eq!(capturing(&second, cx), Some(VoiceAction::Deafen));
        assert!(cx.update(|cx| voice_keys::listening(cx)));
        // The first ending again leaves the second listening; the second ending leaves nothing listening.
        first.update(cx, |v, _, cx| v.end_capture(cx)).unwrap();
        assert!(cx.update(|cx| voice_keys::listening(cx)));
        second.update(cx, |v, _, cx| v.end_capture(cx)).unwrap();
        assert!(!cx.update(|cx| voice_keys::listening(cx)));
    }
}
