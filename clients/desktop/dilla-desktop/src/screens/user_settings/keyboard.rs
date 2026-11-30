//! Settings -> Keyboard (packages/web/src/screens/settings/Keyboard.tsx and packages/ui/src/KeyboardTable).
//!
//! The section is a table of the shortcuts of [`super::keys::SHORTCUTS`], with push to talk's row after Deafen: each row is
//! a setting row (at least 56px, 10px 16px of padding) in one 10px-radius group with hairlines between; the action
//! (12.5/600) on the left and its keycaps (`KeyHint`) on the right. A chord such as `⌘+⇧+M` is one keycap per key; off
//! macOS `⌘` is Ctrl and `⌥` is Alt.
//!
//! The three voice rows (mute, deafen, push to talk; desktop polish 1, D5) print the key bound now and carry **Change**
//! and, once changed, **Reset**. Change listens for the next chord as the Voice section's push-to-talk button does
//! ("Press a key…", Escape cancels, Tab leaves): a chord that types text, or that another shortcut uses ("Already used for
//! {action}", D6), is refused with the reason under the table and the capture goes on. The keys are the instance's prefs
//! ([`VoiceKeys`]); a fixture's window, which has no client, keeps them in the section.

use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::voice_prefs::Setting;
use dilla_client::features::voice_prefs::ptt::{self, Capture, Chord, HeldModifiers};
use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::components::key_hint::KeyHint;
use dilla_desktop_ui::components::settings::frame::section_header;
use dilla_desktop_ui::components::settings::row::{GroupPosition, SettingsRow};
use dilla_desktop_ui::components::voice_settings::layout;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, text};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, div, px,
};

use super::keys::{SHORTCUTS, Shortcut};
use crate::screens::voice::keys::{self as voice_keys, Refusal, VoiceAction, VoiceKeys};
use crate::slots::SlotCx;
use crate::strings::{t, tf};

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
    pub keys: Vec<String>,
    /// The voice action the row rebinds; `None`: a fixed shortcut.
    pub voice: Option<VoiceAction>,
    /// The row's key is not its default (Reset shows).
    pub changed: bool,
}

/// The rows of the table, in the order of [`SHORTCUTS`] with push to talk after Deafen, the voice rows on `keys`.
pub fn rows(apple: bool, keys: &VoiceKeys) -> Vec<Row> {
    let voice_row = |action: VoiceAction| {
        let key = keys.get(action);
        Row {
            action: t(voice_keys::action_name(action)),
            keys: key.map_or_else(Vec::new, |k| chord_keys(k, apple)),
            voice: Some(action),
            changed: key != VoiceKeys::default_of(action),
        }
    };
    let mut out = Vec::new();
    for s in &SHORTCUTS {
        let s: &Shortcut = s;
        match s.voice {
            Some(action) => out.push(voice_row(action)),
            None => out.push(Row {
                action: t(s.action),
                keys: platform_keys(t(s.chord), apple),
                voice: None,
                changed: false,
            }),
        }
        if s.voice == Some(VoiceAction::Deafen) {
            out.push(voice_row(VoiceAction::PushToTalk));
        }
    }
    out
}

/// What the prompt under the table says about a refused chord.
pub fn refusal_text(refusal: Refusal) -> String {
    match refusal {
        Refusal::TypesText => t("settings.voice.pttRefused").to_owned(),
        Refusal::UsedBy(action) => tf("signalSettings.keyboard.usedBy", &[("action", t(action))]),
    }
}

/// The section's state: which voice row listens, why the last chord was refused, the Change buttons' focus, and the keys of
/// a window without a client.
pub struct KeyboardSection {
    client: Option<Rc<Client>>,
    /// The voice keys of a fixture's window (no client to keep them).
    local: Option<VoiceKeys>,
    pub capturing: Option<VoiceAction>,
    pub refusal: Option<Refusal>,
    pub change: [FocusHandle; 3],
    _blur: Vec<Subscription>,
}

fn index(action: VoiceAction) -> usize {
    match action {
        VoiceAction::Mute => 0,
        VoiceAction::Deafen => 1,
        VoiceAction::PushToTalk => 2,
    }
}

impl KeyboardSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let change = [
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        ];
        // Leaving the button (Tab, a click elsewhere) ends its capture.
        let blur = change
            .iter()
            .map(|h| cx.on_blur(h, window, |this, _, cx| this.end_capture(cx)))
            .collect();
        Self {
            client: None,
            local: None,
            capturing: None,
            refusal: None,
            change,
            _blur: blur,
        }
    }

    /// The voice keys the rows show: the client's prefs, else the section's own, else the keys bound now.
    pub fn keys(&self, cx: &App) -> VoiceKeys {
        match (&self.client, &self.local) {
            (Some(client), _) => VoiceKeys::read(&client.prefs()),
            (None, Some(local)) => local.clone(),
            (None, None) => voice_keys::bound(cx),
        }
    }

    /// Change: `action`'s row listens for the next chord (its button keeps the focus); pressed again it cancels.
    pub fn toggle_capture(
        &mut self,
        action: VoiceAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.capturing == Some(action) {
            self.end_capture(cx);
            return;
        }
        self.capturing = Some(action);
        self.refusal = None;
        let focus = self.change[index(action)].clone();
        focus.focus(window, cx);
        let me = cx.weak_entity();
        voice_keys::listen(
            window,
            &focus,
            Rc::new(move |key, modifiers, _, cx| {
                me.update(cx, |this, cx| this.capture_key(key, modifiers, cx))
                    .ok();
            }),
            cx,
        );
        cx.notify();
    }

    /// The next key of a capture: it binds, is refused (the capture goes on), or cancels.
    pub fn capture_key(&mut self, key: &str, modifiers: HeldModifiers, cx: &mut Context<Self>) {
        let Some(action) = self.capturing else {
            return;
        };
        match ptt::capture(key, modifiers) {
            Capture::Cancel => self.end_capture(cx),
            Capture::Wait => {}
            Capture::Refused => self.refusal = Some(Refusal::TypesText),
            Capture::Accepted(chord) => {
                match voice_keys::check_chord(&chord, &self.keys(cx), action) {
                    Ok(()) => {
                        self.set(action, Some(&chord), cx);
                        self.end_capture(cx);
                    }
                    Err(refusal) => self.refusal = Some(refusal),
                }
            }
        }
        cx.notify();
    }

    /// The capture ends without a key.
    pub fn end_capture(&mut self, cx: &mut Context<Self>) {
        if self.capturing.take().is_some() {
            self.refusal = None;
            voice_keys::stop_listening(cx);
            cx.notify();
        }
    }

    /// Writes `action`'s key (`None`: Reset, its default) and binds the keys after it.
    pub fn set(&mut self, action: VoiceAction, chord: Option<&str>, cx: &mut Context<Self>) {
        let Ok(next) = self.keys(cx).with(action, chord) else {
            return;
        };
        if let Some(client) = &self.client {
            let saved = if action == VoiceAction::PushToTalk {
                client
                    .voice_prefs()
                    .set(Setting::PttChord(next.ptt.clone()))
                    .map(|_| ())
            } else {
                VoiceKeys::apply(&client.prefs(), action, next.get(action)).map(|_| ())
            };
            if let Err(e) = saved {
                log::warn!("keyboard: the voice key was not saved: {e}");
                return;
            }
        } else {
            self.local = Some(next.clone());
        }
        voice_keys::sync(next, cx);
        cx.notify();
    }

    fn voice_controls(&self, row: &Row, action: VoiceAction, me: &Entity<Self>) -> AnyElement {
        let listening = self.capturing == Some(action);
        let i = index(action);
        let key: AnyElement = if listening {
            line(
                t("signalSettings.voice.pttListening"),
                text::XS,
                root_line_height(text::XS),
                color::FG,
            )
            .into_any_element()
        } else if row.keys.is_empty() {
            line(
                t("settings.voice.pttNone"),
                text::XS,
                root_line_height(text::XS),
                color::FG_2,
            )
            .into_any_element()
        } else {
            let keys: Vec<&str> = row.keys.iter().map(String::as_str).collect();
            KeyHint::new(("keyboard-keys-voice", i), &keys).into_any_element()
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
            .focus_handle(&self.change[i])
            .on_click(move |_, window, cx| {
                me.update(cx, |this, cx| this.toggle_capture(action, window, cx));
            })
        };
        let reset = (row.changed && !listening).then(|| {
            let me = me.clone();
            Button::new(("keyboard-reset", i), t("signalSettings.keyboard.reset"))
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| {
                    me.update(cx, |this, cx| this.set(action, None, cx));
                })
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(key)
            .children(reset)
            .child(change)
            .into_any_element()
    }
}

impl Render for KeyboardSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let rows = rows(is_apple(), &self.keys(cx));
        let n = rows.len();
        let table =
            rows.iter()
                .enumerate()
                .fold(div().flex().flex_col().w_full(), |table, (i, row)| {
                    let control = match row.voice {
                        Some(action) => self.voice_controls(row, action, &me),
                        None => {
                            let keys: Vec<&str> = row.keys.iter().map(String::as_str).collect();
                            KeyHint::new(("keyboard-keys", i), &keys).into_any_element()
                        }
                    };
                    table.child(
                        SettingsRow::new(("keyboard-row", i), row.action)
                            .position(GroupPosition::of(i, n))
                            .child(control),
                    )
                });
        let prompt = self.capturing.map(|_| match self.refusal {
            Some(refusal) => refusal_text(refusal),
            None => t("signalSettings.keyboard.prompt").to_owned(),
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(section_header(
                t("keyboard.title"),
                Some(t("signalSettings.keyboard.body")),
            ))
            .child(table)
            .children(prompt.and_then(|p| {
                layout::prompt(Some(&p), layout::group_inner()).map(|p| div().mt(px(12.0)).child(p))
            }))
    }
}

/// The section's view for this window, kept across draws, holding the frame's client (let go on release).
pub fn section_view(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Entity<KeyboardSection> {
    let view = window.use_keyed_state("keyboard-section", cx, KeyboardSection::new);
    let client = ctx.client.clone();
    view.update(cx, |v, _| v.client = client);
    if let Some(client) = &ctx.client {
        crate::release::hold(client, &view, |v, _| v.client = None, cx);
    }
    view
}

/// The section: its heading and body, then the table.
pub fn view(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    section_view(ctx, window, cx).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The Keyboard section lists exactly the bindings `keys.rs` registers: the same rows in the same order (push to talk
    /// after Deafen), each chord a keystroke GPUI parses, no two rows on one keystroke.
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
            assert_eq!(row.action, t(s.action));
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
        // The printed keycaps of each row are the keystroke's keys: Ctrl for secondary, Shift, then the key. The voice
        // rows print the same as the web's copy for their defaults.
        assert_eq!(printed[0].keys, ["Ctrl", "K"]);
        assert_eq!(printed[1].keys, ["Ctrl", "⇧", "M"]);
        assert_eq!(printed[1].keys, platform_keys(t(SHORTCUTS[1].chord), apple));
        assert_eq!(printed[2].keys, platform_keys(t(SHORTCUTS[2].chord), apple));
        assert!(printed[3].keys.is_empty(), "push to talk has no key");
        assert_eq!(printed[4].keys, ["Esc"]);
        assert!(printed.iter().all(|r| !r.changed));
    }

    /// The rows of `Keyboard.tsx` by their copy, with push to talk after Deafen.
    #[test]
    fn the_rows_are_the_web_sections_seven_and_push_to_talk() {
        let actions: Vec<&str> = rows(false, &VoiceKeys::default())
            .iter()
            .map(|r| r.action)
            .collect();
        assert_eq!(
            actions,
            [
                "Search",
                "Mute",
                "Deafen",
                "Push to talk",
                "Close a window",
                "Jump to present",
                "Open search",
                "Call the open direct message",
            ]
        );
    }

    /// A rebound key prints through `platform_keys`, as the fixed ones do, and shows Reset.
    #[test]
    fn a_rebound_key_prints_as_bound() {
        let keys = VoiceKeys {
            mute: "ctrl-alt-f9".into(),
            deafen: VoiceKeys::DEFAULT_DEAFEN.into(),
            ptt: Some("ctrl-space".into()),
        };
        let off = rows(false, &keys);
        assert_eq!(off[1].keys, ["Ctrl", "Alt", "F9"]);
        assert!(off[1].changed && !off[2].changed);
        assert_eq!(off[3].keys, ["Ctrl", "Space"]);
        assert!(off[3].changed);
        let mac = rows(true, &keys);
        assert_eq!(mac[1].keys, ["⌘", "⌥", "F9"]);
    }

    #[test]
    fn a_refusal_names_its_reason() {
        assert_eq!(
            refusal_text(Refusal::UsedBy("signalSettings.keyboard.search")),
            "Already used for Search"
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
        cx.update(crate::install);
        let (view, cx) = cx.add_window_view(KeyboardSection::new);
        cx.run_until_parked();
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
        cx.simulate_keystrokes("m");
        assert_eq!(state(cx).1, Some(Refusal::TypesText));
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
        view.update(cx, |v, cx| v.set(VoiceAction::Mute, None, cx));
        assert_eq!(state(cx).2, VoiceKeys::DEFAULT_MUTE);
        assert_eq!(
            cx.update(|_, cx| voice_keys::bound(cx)),
            VoiceKeys::default()
        );
    }
}
