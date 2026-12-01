//! The words and signs the app prints for its keys and its platform, per platform: "Ctrl K" on Windows and Linux, "⌘ K" on
//! macOS. Every label that differs by platform comes from here, with the platform as an argument (the call sites pass
//! [`IS_APPLE`]), so the parity harness can ask the app what a golden's Linux label reads on this platform
//! ([`platform_label_pairs`], the automation interface's `platform-labels`) instead of keeping a table of its own.

use crate::screens::user_settings::keyboard::platform_keys;

/// Whether this build runs on macOS (`isApplePlatform`).
pub const IS_APPLE: bool = cfg!(target_os = "macos");

/// The primary modifier: Ctrl on Windows and Linux, the Command key on macOS.
pub const fn primary(apple: bool) -> &'static str {
    if apple { "⌘" } else { "Ctrl" }
}

/// The ⌘K / Ctrl K hint of the search field.
pub const fn search_hint(apple: bool) -> &'static str {
    if apple { "⌘ K" } else { "Ctrl K" }
}

/// The shortcut keycaps of the call bar's mute and deafen (shortcuts.ts `voiceKeycapText`).
pub const fn voice_keycaps(apple: bool) -> (&'static str, &'static str) {
    if apple {
        ("⌘⇧M", "⌘⇧D")
    } else {
        ("Ctrl⇧M", "Ctrl⇧D")
    }
}

/// The mute shortcut as a search result prints it.
pub const fn mute_shortcut(apple: bool) -> &'static str {
    if apple { "⌘⇧M" } else { "Ctrl+Shift+M" }
}

/// This device's system as the labels name it (`desktop_os` of the platform name), "Linux" or "macOS".
fn system_name(platform: &str) -> Option<String> {
    dilla_client::features::devices::desktop_os(platform).map(str::to_owned)
}

/// Every label that reads differently on this platform from how it reads on Linux, as `(the Linux form, this platform's
/// form)`, each made by the app's own formatter with the platform varied. Identical pairs (everything, on Linux) are left out.
pub fn platform_label_pairs() -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut add = |linux: String, here: String| {
        if linux != here && !pairs.iter().any(|(l, _)| *l == linux) {
            pairs.push((linux, here));
        }
    };
    add(
        search_hint(false).to_owned(),
        search_hint(IS_APPLE).to_owned(),
    );
    add(
        voice_keycaps(false).0.to_owned(),
        voice_keycaps(IS_APPLE).0.to_owned(),
    );
    add(
        voice_keycaps(false).1.to_owned(),
        voice_keycaps(IS_APPLE).1.to_owned(),
    );
    add(
        mute_shortcut(false).to_owned(),
        mute_shortcut(IS_APPLE).to_owned(),
    );
    // The keycaps of each row of the keyboard table, one cap per line as the sidecar lists them: the table's own formatter
    // turns the web's ⌘ and ⌥ into Ctrl and Alt off macOS. A row printed with a real Ctrl (Ctrl+End, Ctrl+/: the keymap binds
    // Control, not Command, on macOS too) reads the same everywhere, so it makes no pair, and a bare "Ctrl" is never mapped.
    for row in crate::screens::user_settings::keys::SHORTCUTS {
        let chord = crate::strings::t(row.chord);
        add(
            platform_keys(chord, false).join("\n"),
            platform_keys(chord, IS_APPLE).join("\n"),
        );
    }
    // The system's name, as the device rows print it ("Dilla on Linux", "DESKTOP · LINUX").
    if let (Some(linux), Some(here)) = (
        system_name("linux"),
        system_name(dilla_client::features::devices::this_platform()),
    ) {
        add(linux.to_uppercase(), here.to_uppercase());
        add(linux, here);
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system-name pairs ("Linux"/"Windows"/"macOS", in both cases) are platform-dependent wherever this runs off Linux.
    fn is_system_name_pair(pair: &(String, String)) -> bool {
        let name = |p: &str| system_name(p).unwrap_or_default();
        [pair.0.as_str()]
            .iter()
            .any(|l| *l == name("linux") || *l == name("linux").to_uppercase())
    }

    /// The pairs come from the formatters with the platform varied: each is the formatter's own Linux output against its own
    /// output for this platform, and which pairs exist follows the platform (Linux none; macOS the key labels and the system
    /// name; Windows the system name only, since its keys read as Linux's).
    #[test]
    fn the_pairs_are_the_formatters_own() {
        assert_eq!(primary(false), "Ctrl");
        assert_eq!(primary(true), "⌘");
        assert_eq!(search_hint(true), "⌘ K");
        assert_eq!(voice_keycaps(false), ("Ctrl⇧M", "Ctrl⇧D"));
        let pairs = platform_label_pairs();
        let key_pairs: Vec<_> = pairs.iter().filter(|p| !is_system_name_pair(p)).collect();
        let on_linux = dilla_client::features::devices::this_platform() == "linux";
        if on_linux {
            // Where the golden was made, nothing differs.
            assert!(pairs.is_empty(), "{pairs:?}");
        } else {
            assert!(pairs.iter().any(is_system_name_pair), "{pairs:?}");
        }
        if IS_APPLE {
            let has = |l: &str, h: &str| pairs.contains(&(l.to_owned(), h.to_owned()));
            assert!(has("Ctrl K", "⌘ K"));
            assert!(has("Ctrl⇧M", "⌘⇧M"));
            assert!(has("LINUX", "MACOS"));
            // The rows' caps, a line each: the table's ⌘ rows follow the platform...
            assert!(has("Ctrl\nK", "⌘\nK"), "{pairs:?}");
            assert!(has("Ctrl\n⇧\nM", "⌘\n⇧\nM"), "{pairs:?}");
        } else {
            assert!(
                key_pairs.is_empty(),
                "no key label differs off macOS: {key_pairs:?}"
            );
        }
        // ...and the rows printed with a real Ctrl never do, on any platform: Control is Control on macOS too.
        for pair in &pairs {
            assert!(
                !pair.0.contains("Ctrl\nEnd") && !pair.0.contains("Ctrl\n/"),
                "{pair:?}"
            );
            assert_ne!(pair.0, "Ctrl", "a bare Ctrl is never mapped");
        }
    }
}
