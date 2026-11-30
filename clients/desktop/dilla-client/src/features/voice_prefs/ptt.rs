//! Push to talk (packages/web/src/call/ptt.ts, packages/ui VoiceSettings `PUSH_TO_TALK_KEYS`, decision 2, flow 06 §
//! Keyboard): opt-in, no default key, and it acts only while the key is held and this window has the focus.
//!
//! The key, like the mute and deafen keys of Settings -> Keyboard, is a [`Chord`]: any key that does not type text, alone
//! or with Ctrl, Alt, Shift or Cmd (desktop polish 1, issue #162). Every key that types a character (a letter, a digit,
//! punctuation or a symbol, on any layout), Space, Enter, Tab and Escape stay refused, alone or with Shift only
//! ([`Chord::types_text`], Jonas 2026-11-30 "Refuse all printable"): a push-to-talk key that types would open the
//! microphone while the person types, in Dilla or, with the system-wide switch on, in any app. The preference `voice.pttChord` holds the chord as GPUI writes a keystroke (`f5`,
//! `ctrl-space`); an older build stored a `KeyboardEvent.code` (`Insert`, `F13`, `ScrollLock`), which reads as the same
//! key ([`stored_chord`]).

/// The keys the Voice section suggests for push to talk, as `KeyboardEvent.code`: keys no other app uses. Any other key
/// that does not type text binds too.
pub const PUSH_TO_TALK_KEYS: [&str; 15] = [
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "Pause",
    "ScrollLock",
    "Insert",
];

/// The named keys a chord may end in, as GPUI names them (lower case, X11's underscore dropped), besides one character
/// and `f1` to `f35`. Space, Enter, Tab and Escape are here so a chord with Ctrl on them reads back; on their own they
/// type or operate the window ([`Chord::types_text`]).
const NAMED_KEYS: [&str; 24] = [
    "space",
    "enter",
    "tab",
    "escape",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "up",
    "down",
    "left",
    "right",
    "pause",
    "break",
    "scrolllock",
    "printscreen",
    "menu",
    "help",
    "clear",
    "select",
    "execute",
];

/// The modifier keys, as GPUI names a modifier pressed on its own, and the lock keys: none of them ends a chord.
const MODIFIER_KEYS: [&str; 14] = [
    "shift", "control", "ctrl", "alt", "altgr", "meta", "platform", "super", "win", "cmd",
    "function", "fn", "capslock", "numlock",
];

/// A key as one spelling: lower case, without the underscore of X11's `Scroll_Lock`.
fn key_name(key: &str) -> String {
    key.to_lowercase().replace('_', "")
}

/// A keystroke: the modifiers held and the key, as GPUI writes it (`ctrl-alt-shift-cmd-key`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS, the Windows or Super key elsewhere.
    pub cmd: bool,
    /// GPUI's name of the key, lower case (`m`, `f5`, `space`, `` ` ``).
    pub key: String,
}

impl Chord {
    /// The chord `key` with `modifiers` held (AltGr is no modifier of a chord: [`capture`] refuses it).
    pub fn of(key: &str, modifiers: HeldModifiers) -> Self {
        Self {
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
            cmd: modifiers.meta,
            key: key_name(key),
        }
    }

    /// Reads a stored chord: GPUI's keystroke form (`ctrl-shift-m`, `ctrl--`), or an older build's `KeyboardEvent.code`
    /// (`Insert`, `F13`, `ScrollLock`). `None` when it names no key this client knows.
    pub fn parse(text: &str) -> Option<Self> {
        let (mods, key) = if text == "-" {
            ("", "-")
        } else if let Some(mods) = text.strip_suffix("--") {
            (mods, "-")
        } else {
            text.rsplit_once('-').unwrap_or(("", text))
        };
        let mut chord = Self {
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
            key: key_name(key),
        };
        if !mods.is_empty() {
            for m in mods.split('-') {
                match m.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => chord.ctrl = true,
                    "alt" | "option" => chord.alt = true,
                    "shift" => chord.shift = true,
                    "cmd" | "super" | "win" | "meta" | "platform" => chord.cmd = true,
                    _ => return None,
                }
            }
        }
        let known = chord.key.chars().count() == 1
            || NAMED_KEYS.contains(&chord.key.as_str())
            || chord
                .key
                .strip_prefix('f')
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| (1..=35).contains(&n));
        (known && !MODIFIER_KEYS.contains(&chord.key.as_str())).then_some(chord)
    }

    /// Whether the chord types text or operates the window: any key that types a character (a letter or digit of any
    /// script, punctuation or a symbol: `-`, `` ` ``, `§`, `+`), Space, Enter, Tab or Escape, alone or with Shift only
    /// (Jonas 2026-11-30, "Refuse all printable"). On Windows Ctrl with Alt and one character counts too: AltGr arrives there as
    /// Ctrl+Alt and types `@`, `{` or `€` on many layouts (Linux reports AltGr apart, [`HeldModifiers::altgr`]). On macOS
    /// Option (with Shift or not) and one character counts too (Option+A types "å"): a one-character chord there needs
    /// ⌘ or Ctrl (controller ruling under "Refuse all printable").
    pub fn types_text(&self) -> bool {
        self.types_text_for(cfg!(target_os = "windows"), cfg!(target_os = "macos"))
    }

    /// [`Self::types_text`] with Windows' AltGr rule on or off (`windows`), off macOS.
    pub fn types_text_on(&self, windows: bool) -> bool {
        self.types_text_for(windows, false)
    }

    /// [`Self::types_text`] with Windows' AltGr rule (`windows`) and macOS's Option rule (`mac`) on or off.
    pub fn types_text_for(&self, windows: bool, mac: bool) -> bool {
        let mut chars = self.key.chars();
        let one = chars.next().filter(|_| chars.next().is_none());
        if !(self.ctrl || self.alt || self.cmd) {
            return one.is_some()
                || matches!(self.key.as_str(), "space" | "enter" | "tab" | "escape");
        }
        // macOS: Option (with Shift or not) and one character types a character (Option+A is "å").
        let option_types = mac && !self.ctrl && !self.cmd;
        // Windows: AltGr arrives as Ctrl+Alt.
        let altgr_types = windows && self.ctrl && self.alt && !self.cmd;
        one.is_some() && (option_types || altgr_types)
    }

    /// The same chord with Ctrl and Cmd swapped, when exactly one of them is held: Settings -> Keyboard prints both as `⌘`,
    /// so both are bound (the web's `ctrlKey || metaKey`).
    pub fn twin(&self) -> Option<Self> {
        (self.ctrl != self.cmd).then(|| Self {
            ctrl: self.cmd,
            cmd: self.ctrl,
            ..self.clone()
        })
    }

    /// Whether `other` is this chord or its [`twin`](Self::twin).
    pub fn same_keys(&self, other: &Self) -> bool {
        self == other || self.twin().as_ref() == Some(other)
    }

    /// Whether a key event (GPUI's key name and the modifiers held) is this chord.
    pub fn matches(&self, key: &str, modifiers: HeldModifiers) -> bool {
        !modifiers.altgr && *self == Self::of(key, modifiers)
    }

    /// As GPUI writes a keystroke: `ctrl-alt-shift-cmd-key`.
    pub fn keystroke(&self) -> String {
        let mut out = String::new();
        for (held, name) in [
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.cmd, "cmd-"),
        ] {
            if held {
                out.push_str(name);
            }
        }
        out.push_str(&self.key);
        out
    }

    /// As Settings -> Keyboard's copy writes a chord (`⌘+⇧+M`): Ctrl and Cmd are `⌘`, Alt is `⌥` and Shift `⇧`, which
    /// the Keyboard section's `platform_keys` prints as Ctrl and Alt off macOS.
    pub fn printed(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl || self.cmd {
            parts.push("⌘".into());
        }
        if self.alt {
            parts.push("⌥".into());
        }
        if self.shift {
            parts.push("⇧".into());
        }
        let key = match self.key.as_str() {
            "escape" => "Esc".to_owned(),
            "pageup" => "Page Up".to_owned(),
            "pagedown" => "Page Down".to_owned(),
            "scrolllock" => "Scroll Lock".to_owned(),
            "printscreen" => "Print Screen".to_owned(),
            "up" => "↑".to_owned(),
            "down" => "↓".to_owned(),
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            other => {
                let mut chars = other.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        };
        parts.push(key);
        parts.join("+")
    }
}

/// The modifiers held with a captured key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
    pub shift: bool,
    /// AltGr (xkb's Level3 on Linux, which GPUI reports as no modifier): the key types a character.
    pub altgr: bool,
}

impl HeldModifiers {
    pub fn any(self) -> bool {
        self.ctrl || self.alt || self.meta || self.shift || self.altgr
    }
}

/// What a key press does while a set-key button listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capture {
    /// Escape, Enter or Space on its own (Enter and Space press the button, which now reads Cancel): the capture ends,
    /// nothing is set.
    Cancel,
    /// A modifier on its own: wait for the key pressed with it.
    Wait,
    /// A key that types text or operates the window ([`Chord::types_text`]), or one pressed with AltGr: the prompt says
    /// why and the capture goes on.
    Refused,
    /// The chord to use, as GPUI writes a keystroke.
    Accepted(String),
}

/// What `key` (GPUI's key name) with `modifiers` does as the capture's next key.
pub fn capture(key: &str, modifiers: HeldModifiers) -> Capture {
    let name = key_name(key);
    if MODIFIER_KEYS.contains(&name.as_str()) {
        return Capture::Wait;
    }
    if !modifiers.any() && matches!(name.as_str(), "escape" | "enter" | "space" | " ") {
        return Capture::Cancel;
    }
    if modifiers.altgr {
        return Capture::Refused;
    }
    match Chord::parse(&Chord::of(key, modifiers).keystroke()) {
        Some(chord) if !chord.types_text() => Capture::Accepted(chord.keystroke()),
        _ => Capture::Refused,
    }
}

/// The chord a stored `voice.pttChord` binds, in GPUI's keystroke form: an older build's code (`Insert`) reads as its
/// key (`insert`); anything that names no key, or types text, shows as unset.
pub fn stored_chord(stored: Option<&str>) -> Option<String> {
    let chord = Chord::parse(stored?)?;
    (!chord.types_text()).then(|| chord.keystroke())
}

/// The push-to-talk key held down, with the release delay: it keeps sending that long after the key is let go. Losing
/// the window's focus releases a held key at once ([`PttHold::release`]), so the microphone never stays open behind
/// another window.
#[derive(Clone, Debug, Default)]
pub struct PttHold {
    down: bool,
    up_at_ms: Option<f64>,
}

impl PttHold {
    pub fn press(&mut self) {
        self.down = true;
        self.up_at_ms = None;
    }

    pub fn let_go(&mut self, now_ms: f64) {
        if self.down {
            self.down = false;
            self.up_at_ms = Some(now_ms);
        }
    }

    /// The window lost focus or was hidden: nothing is sent from here on, whatever the release delay.
    pub fn release(&mut self) {
        self.down = false;
        self.up_at_ms = None;
    }

    pub fn is_down(&self) -> bool {
        self.down
    }

    /// Whether the microphone sends at `now_ms` with a release delay of `release_ms`.
    pub fn sending(&self, now_ms: f64, release_ms: u32) -> bool {
        self.down
            || self
                .up_at_ms
                .is_some_and(|up| now_ms - up < f64::from(release_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|| panic!("{text} does not parse"))
    }

    /// Issue #162: push to talk takes any key that does not type text, alone or with modifiers; a key that types a
    /// character (a letter, a digit, punctuation or a symbol), Space, Enter, Tab and Escape on their own or with Shift
    /// only are refused (Jonas 2026-11-30, "Refuse all printable"); with Ctrl, Alt or Cmd they bind.
    #[test]
    fn ptt_takes_any_non_text_key_and_chords() {
        for ok in [
            "f5",
            "ctrl-space",
            "ctrl-1",
            "insert",
            "f13",
            "pause",
            "ctrl-shift-m",
            "cmd-k",
            "shift-f5",
            "ctrl-f14",
            "home",
            "ctrl--",
            "ctrl-`",
            "cmd-§",
        ] {
            assert!(!chord(ok).types_text(), "{ok} types no text");
            assert_eq!(stored_chord(Some(ok)), Some(chord(ok).keystroke()), "{ok}");
        }
        for text in [
            "a", "1", "space", "enter", "tab", "escape", "shift-a", "shift-1", "å", "-", "`", "/",
            "'", "§", "+", "=", ",", ".", "´", "<", ";", "[", "\\", "shift--", "shift-§",
        ] {
            assert!(chord(text).types_text(), "{text} types text");
            assert_eq!(stored_chord(Some(text)), None, "{text}");
        }
        // Ctrl+Alt with a character is AltGr on Windows only; elsewhere it binds (Linux reports AltGr apart).
        assert!(chord("ctrl-alt-2").types_text_on(true));
        assert!(!chord("ctrl-alt-2").types_text_on(false));
        assert!(!chord("ctrl-alt-f9").types_text_on(true));
        // Controller ruling under "Refuse all printable": on macOS Option (with Shift or not) and one character types a
        // character (Option+A is "å"), so it is refused like AltGr; ⌘ or Ctrl with it binds. Linux and Windows keep
        // Alt+character (Linux reports AltGr apart; Windows' AltGr is Ctrl+Alt).
        for typed in ["alt-a", "alt-shift-2", "alt-§", "alt--"] {
            assert!(chord(typed).types_text_for(false, true), "{typed} on macOS");
            assert!(
                !chord(typed).types_text_for(false, false),
                "{typed} on Linux"
            );
        }
        for ok in [
            "cmd-alt-a",
            "ctrl-alt-a",
            "alt-f5",
            "alt-shift-space",
            "alt-up",
        ] {
            assert!(!chord(ok).types_text_for(false, true), "{ok} on macOS");
        }
        // Whether another shortcut (Ctrl+A in a text field) has a chord is the desktop's check (`check_chord`), not this.
        // The capture applies the same rule to a key event (GPUI names the backquote key by its character).
        let none = HeldModifiers::default();
        let ctrl = HeldModifiers { ctrl: true, ..none };
        let alt = HeldModifiers { alt: true, ..none };
        assert_eq!(capture("f5", none), Capture::Accepted("f5".into()));
        assert_eq!(
            capture("space", ctrl),
            Capture::Accepted("ctrl-space".into())
        );
        // Alt with one character binds where Alt types nothing; on macOS Option types (`Option+1` is "¡").
        for (key, chord) in [("1", "alt-1"), ("`", "alt-`")] {
            let want = if cfg!(target_os = "macos") {
                Capture::Refused
            } else {
                Capture::Accepted(chord.into())
            };
            assert_eq!(capture(key, alt), want, "{chord}");
        }
        let cmd = HeldModifiers { meta: true, ..none };
        assert_eq!(capture("1", cmd), Capture::Accepted("cmd-1".into()));
        for key in ["a", "1", "tab", "`", "-", "§", "+", "/"] {
            assert_eq!(capture(key, none), Capture::Refused, "{key}");
        }
    }

    #[test]
    fn a_chord_reads_and_writes_as_gpui_writes_a_keystroke() {
        let c = chord("shift-ctrl-M");
        assert!(c.ctrl && c.shift && !c.alt && !c.cmd);
        assert_eq!(c.key, "m");
        assert_eq!(c.keystroke(), "ctrl-shift-m");
        assert_eq!(chord("ctrl--").key, "-");
        assert_eq!(chord("-").keystroke(), "-");
        assert_eq!(Chord::parse("hyper-a"), None);
        assert_eq!(Chord::parse("ctrl-"), None);
        assert_eq!(Chord::parse("ctrl-shift"), None);
        assert_eq!(Chord::parse("KeyA"), None);
        assert_eq!(Chord::parse("f36"), None);
        // The twin of a Ctrl chord is the Cmd chord, and the other way round.
        assert_eq!(chord("ctrl-shift-m").twin(), Some(chord("shift-cmd-m")));
        assert_eq!(chord("cmd-k").twin(), Some(chord("ctrl-k")));
        assert_eq!(chord("ctrl-cmd-k").twin(), None);
        assert!(chord("cmd-k").same_keys(&chord("ctrl-k")));
        assert!(!chord("ctrl-k").same_keys(&chord("ctrl-shift-k")));
    }

    #[test]
    fn a_chord_prints_as_the_keyboard_copy_does() {
        assert_eq!(chord("ctrl-shift-m").printed(), "⌘+⇧+M");
        assert_eq!(chord("ctrl-alt-k").printed(), "⌘+⌥+K");
        assert_eq!(chord("f5").printed(), "F5");
        assert_eq!(chord("ctrl-space").printed(), "⌘+Space");
        assert_eq!(chord("scroll_lock").printed(), "Scroll Lock");
        assert_eq!(chord("escape").printed(), "Esc");
        assert_eq!(chord("ctrl-+").printed(), "⌘++");
    }

    /// X11 and Wayland (xkbcommon) name the keys `Pause` and `Scroll_Lock`; GPUI hands them over lower-cased.
    #[test]
    fn linux_keysyms_for_pause_and_scroll_lock_match_their_chords() {
        let none = HeldModifiers::default();
        assert!(chord("scrolllock").matches("scroll_lock", none));
        assert!(chord("ScrollLock").matches("Scroll_Lock", none));
        assert!(chord("pause").matches("Pause", none));
        assert_eq!(
            capture("scroll_lock", none),
            Capture::Accepted("scrolllock".into())
        );
        // The modifiers held must be the chord's, and AltGr is never one.
        let ctrl = HeldModifiers { ctrl: true, ..none };
        let altgr = HeldModifiers {
            altgr: true,
            ..none
        };
        assert!(!chord("pause").matches("pause", ctrl));
        assert!(!chord("insert").matches("insert", altgr));
        assert!(chord("ctrl-space").matches("space", ctrl));
        assert!(!chord("ctrl-space").matches("space", none));
    }

    #[test]
    fn the_capture_takes_the_next_chord_and_escape_cancels() {
        let none = HeldModifiers::default();
        assert_eq!(capture("f14", none), Capture::Accepted("f14".into()));
        assert_eq!(capture("escape", none), Capture::Cancel);
        // The button reads Cancel while it listens: Enter and Space press it.
        assert_eq!(capture("enter", none), Capture::Cancel);
        assert_eq!(capture("space", none), Capture::Cancel);
        assert_eq!(capture("shift", none), Capture::Wait);
        assert_eq!(capture("control", none), Capture::Wait);
        // Keys that type or operate the window are refused, alone or with Shift; AltGr types a character.
        assert_eq!(capture("a", none), Capture::Refused);
        assert_eq!(capture("tab", none), Capture::Refused);
        let shift = HeldModifiers {
            shift: true,
            ..none
        };
        assert_eq!(capture("a", shift), Capture::Refused);
        let altgr = HeldModifiers {
            altgr: true,
            ..none
        };
        assert_eq!(capture("2", altgr), Capture::Refused);
        // A chord with a modifier binds.
        let ctrl = HeldModifiers { ctrl: true, ..none };
        assert_eq!(capture("f14", ctrl), Capture::Accepted("ctrl-f14".into()));
        assert_eq!(
            capture("escape", ctrl),
            Capture::Accepted("ctrl-escape".into())
        );
    }

    /// An older build stored the key's `KeyboardEvent.code`; it still binds, as the same key.
    #[test]
    fn a_stored_old_chord_still_works() {
        assert_eq!(stored_chord(Some("Insert")).as_deref(), Some("insert"));
        assert_eq!(stored_chord(Some("F13")).as_deref(), Some("f13"));
        assert_eq!(
            stored_chord(Some("ScrollLock")).as_deref(),
            Some("scrolllock")
        );
        assert_eq!(stored_chord(Some("Pause")).as_deref(), Some("pause"));
        for code in PUSH_TO_TALK_KEYS {
            assert!(stored_chord(Some(code)).is_some(), "{code}");
        }
        assert_eq!(stored_chord(Some("KeyA")), None);
        assert_eq!(stored_chord(Some("")), None);
        assert_eq!(stored_chord(None), None);
    }

    #[test]
    fn the_release_delay_keeps_sending_after_the_key_is_let_go() {
        let mut hold = PttHold::default();
        assert!(!hold.sending(0.0, 200));
        hold.press();
        assert!(hold.sending(10.0, 200));
        hold.let_go(100.0);
        assert!(hold.sending(299.0, 200));
        assert!(!hold.sending(300.0, 200));
        // A new press cancels the tail; losing focus ends everything at once.
        hold.press();
        hold.let_go(500.0);
        hold.release();
        assert!(!hold.sending(501.0, 200));
        assert!(!hold.is_down());
    }

    #[test]
    fn a_zero_release_delay_stops_with_the_key() {
        let mut hold = PttHold::default();
        hold.press();
        hold.let_go(10.0);
        assert!(!hold.sending(10.0, 0));
    }
}
