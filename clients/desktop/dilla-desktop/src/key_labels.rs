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
    add(primary(false).to_owned(), primary(IS_APPLE).to_owned());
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
    // The keycaps the keyboard table prints: its own formatter turns the web's ⌘ and ⌥ into Ctrl and Alt off macOS.
    for web in ["⌘", "⌥"] {
        add(
            platform_keys(web, false).concat(),
            platform_keys(web, IS_APPLE).concat(),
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

    /// The pairs come from the formatters with the platform varied: on a platform where the two forms differ, each pair is the
    /// formatter's own Linux output against its own output for that platform.
    #[test]
    fn the_pairs_are_the_formatters_own() {
        assert_eq!(primary(false), "Ctrl");
        assert_eq!(primary(true), "⌘");
        assert_eq!(search_hint(true), "⌘ K");
        assert_eq!(voice_keycaps(false), ("Ctrl⇧M", "Ctrl⇧D"));
        let pairs = platform_label_pairs();
        if IS_APPLE {
            assert!(pairs.contains(&("Ctrl K".to_owned(), "⌘ K".to_owned())));
            assert!(pairs.contains(&("Ctrl".to_owned(), "⌘".to_owned())));
            assert!(pairs.contains(&("Alt".to_owned(), "⌥".to_owned())));
            assert!(pairs.contains(&("LINUX".to_owned(), "MACOS".to_owned())));
        } else {
            // Where the golden was made, nothing differs.
            assert!(pairs.is_empty(), "{pairs:?}");
        }
    }
}
