//! How an emoji received from someone else is shown and named (packages/web/src/emoji.ts `reactionDisplay`, `reactionName`):
//! the control, bidi and line-separator characters a sender could use to impersonate other text are removed, and a Unicode
//! emoji is named from the table (`dilla_emoji::lookup`), the CLDR name a screen reader says. The picker's own cells and the
//! custom emoji of a server are named elsewhere (`picker.rs`, `mod.rs`).

use dilla_emoji::Tone;

use crate::strings::{t, tf};

/// `reactionDisplay`: the emoji as a person may see it: the control, bidi and line-separator characters a sender could
/// use to impersonate other text are removed, then it is trimmed.
pub fn reaction_display(emoji: &str) -> String {
    let kept: String = emoji
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{0000}'..='\u{001f}'
                    | '\u{007f}'..='\u{009f}'
                    | '\u{061c}'
                    | '\u{200e}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{206f}'
            )
        })
        .collect();
    kept.trim().to_owned()
}

/// The string key naming `tone` ("Medium-light") in `emoji.ts`.
pub fn tone_key(tone: Tone) -> String {
    format!("emoji.tone.{}", tone.key())
}

/// The name of a table emoji, with its tone when it has one: "thumbs up", "thumbs up: medium-light skin tone".
pub fn toned_name(name: &str, tone: Option<Tone>) -> String {
    match tone {
        Some(tone) => tf(
            "emoji.toned",
            &[("name", name), ("tone", &t(&tone_key(tone)).to_lowercase())],
        ),
        None => name.to_owned(),
    }
}

/// `reactionName`: the table's name for an emoji, else the emoji itself (cleaned), else "unknown reaction".
pub fn reaction_name(emoji: &str) -> String {
    if let Some((entry, tone)) = dilla_emoji::lookup(emoji) {
        return toned_name(entry.name, tone);
    }
    chip_display(emoji)
}

/// What a chip draws for `emoji`: [`reaction_display`], or "unknown reaction" when nothing is left of it.
pub fn chip_display(emoji: &str) -> String {
    let shown = reaction_display(emoji);
    if shown.is_empty() {
        t("shell.message.unknownReaction").to_owned()
    } else {
        shown
    }
}

/// What reactions fold by (the core's `reaction_key`): a custom emoji's `<:` and its 32 hex digits, so the name a sender
/// wrote never splits a chip; any other body as it is.
pub fn reaction_key(body: &str) -> String {
    match dilla_client::features::emoji::parse_token(body) {
        Some(token) => format!("<:{}", crate::screens::messages::mentions::hex16(&token.id)),
        None => body.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 32 emoji the fixed set used to offer: every one of them is still in the table, under its CLDR name.
    #[test]
    fn the_old_32_are_all_in_the_table() {
        const OLD_32: [&str; 32] = [
            "👍", "👎", "😂", "❤️", "🔥", "🎉", "😮", "😢", "😡", "🙏", "👀", "💯", "✅", "❌",
            "🛡️", "⚔️", "🏹", "🪓", "🍻", "🍕", "🎮", "🎵", "🌊", "⛵", "🐉", "👑", "💀", "🤝",
            "😎", "🤔", "🫡", "🧭",
        ];
        for emoji in OLD_32 {
            let name = reaction_name(emoji);
            assert_ne!(name, emoji, "{emoji} has a CLDR name");
        }
        assert_eq!(reaction_name("👍"), "thumbs up");
        assert_eq!(reaction_name("🧭"), "compass");
    }

    #[test]
    fn a_toned_emoji_is_named_with_its_tone() {
        assert_eq!(
            reaction_name("👍🏽"),
            "thumbs up: medium skin tone",
            "the tone is part of the name"
        );
        assert_eq!(reaction_name("👍🏼"), "thumbs up: medium-light skin tone");
    }

    /// emoji.test.ts, "names an emoji outside the set by itself".
    #[test]
    fn an_emoji_outside_the_table_is_named_by_itself() {
        assert_eq!(reaction_name("gpj"), "gpj");
        assert_eq!(reaction_name("\u{1F984}"), "unicorn");
    }

    /// emoji.test.ts, "removes received controls while retaining ordinary unknown emoji".
    #[test]
    fn received_controls_are_removed() {
        assert_eq!(reaction_name("\nAdmin: pinned"), "Admin: pinned");
        assert_eq!(reaction_name("\u{202e}gpj.exe"), "gpj.exe");
        assert_eq!(reaction_name("\u{2066}go\u{2069}"), "go");
        assert_eq!(
            reaction_name("fake\u{2028}status\u{2029}line"),
            "fakestatusline"
        );
        assert_eq!(reaction_name("\n\u{202e}"), "unknown reaction");
    }

    #[test]
    fn a_custom_reaction_folds_by_its_id_whatever_its_name() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            reaction_key(&format!("<:party:{id}>")),
            reaction_key(&format!("<:other:{id}>"))
        );
        assert_eq!(reaction_key("👍"), "👍");
        assert_eq!(reaction_key(&format!("<:party:{id}>")), format!("<:{id}"));
    }
}
