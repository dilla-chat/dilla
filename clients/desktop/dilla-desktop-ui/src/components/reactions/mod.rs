//! Task 10's components (`components/reactions/`): the reaction bar (`ReactionBar`), the emoji picker (`EmojiPicker`, which
//! replaced the fixed 32-emoji grid) and the who-reacted tooltip (`ReactionTooltip`), ported from
//! packages/ui/src/{ReactionBar,ReactionTooltip}.

pub mod bar;
pub mod picker;
pub mod tooltip;

pub use bar::{Chip, ChipPicture, Decorate, ReactionBar, Slot, bar_height, chip_width, wrap_lines};
pub use picker::{
    EmojiPicker, Part, PickerEvent, PickerItem, PickerLabels, PickerModel, SectionId, Zone,
};
pub use tooltip::ReactionTooltip;

use gpui::{AnyElement, IntoElement, ParentElement, Pixels, SharedString, Styled, div};

use crate::text::{line, line_height};
use crate::tokens::color;

/// The platform's colour emoji face.
fn color_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "Apple Color Emoji"
    } else if cfg!(target_os = "windows") {
        "Segoe UI Emoji"
    } else {
        "Noto Color Emoji"
    }
}

/// Noto Color Emoji's advance (2550 units of 2048 per em): what Chromium lays one emoji out at.
pub const EMOJI_ADVANCE_EM: f32 = 2550.0 / 2048.0;

/// Noto Color Emoji's glyph height: its bitmaps are 128px tall in a 109ppem strike (and ascent plus descent agree), so a
/// glyph stands 1.17em, taller than a `line-height: 1` box.
pub const EMOJI_HEIGHT_EM: f32 = 128.0 / 109.0;

/// How tall one emoji's glyph is at `size` px.
pub fn emoji_glyph_height(size: f32) -> f32 {
    size * EMOJI_HEIGHT_EM
}

/// Whether `c` is in a block of symbols and pictographs emoji come from: arrows (U+2190-21FF), technical symbols
/// (U+2300-23FF), miscellaneous symbols and dingbats (U+2600-27BF), arrows and symbols (U+2B00-2BFF) and the emoji planes
/// (U+1F000-1FAFF, skin tones among them), or the joiner and presentation selector between them.
fn is_emoji_char(c: char) -> bool {
    matches!(
        u32::from(c),
        0x2190..=0x21FF
            | 0x2300..=0x23FF
            | 0x2600..=0x27BF
            | 0x2B00..=0x2BFF
            | 0x1F000..=0x1FAFF
            | 0x200D
            | 0xFE0F
    )
}

/// Whether `text` is emoji and nothing else: no letter, digit or other text, so a received reaction that is plain text
/// keeps the mono face.
pub fn is_emoji(text: &str) -> bool {
    !text.is_empty() && text.chars().all(is_emoji_char)
}

/// The face for `text` when it is emoji: the platform's colour face, which draws the emoji presentation (U+FE0F) the mono
/// face would show as a flat text glyph.
pub fn emoji_family(text: &str) -> Option<&'static str> {
    is_emoji(text).then(color_family)
}

/// The width one emoji takes at `size` in Chromium (its advance), or `None` for text that is not emoji.
pub fn emoji_advance(text: &str, size: Pixels) -> Option<f32> {
    is_emoji(text).then(|| f32::from(size) * EMOJI_ADVANCE_EM)
}

/// An emoji set at `size` with line height 1 (`line-height: 1`), in a box of its advance (so the layout is Chromium's
/// whichever face draws it); other text in the mono face.
///
/// The glyph stands taller than that line box ([`EMOJI_HEIGHT_EM`]) and the web lets it overflow. The clip (which keeps a
/// sequence the face cannot join to its advance) is a box as tall as the glyph, centred on the line box: GPUI centres the
/// face's ascent and descent in a line, so the glyph sits where it did in the line box and draws whole (Jonas 2026-12-06:
/// a clip at the line box cut the top and bottom off every emoji of the picker).
pub fn emoji_text(text: impl Into<SharedString>, size: Pixels) -> AnyElement {
    let text = text.into();
    match emoji_family(&text) {
        Some(family) => {
            let (em, advance) = (f32::from(size), f32::from(size) * EMOJI_ADVANCE_EM);
            let line = line_height(size, 1.0);
            let glyph = emoji_glyph_height(em).ceil().max(line);
            div()
                .relative()
                .flex_none()
                .w(gpui::px(advance))
                .h(gpui::px(line))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(gpui::px((line - glyph) / 2.0))
                        .w(gpui::px(advance))
                        .h(gpui::px(glyph))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(size)
                        .line_height(gpui::px(glyph))
                        .font_family(family)
                        .text_color(color::FG)
                        .child(text),
                )
                .into_any_element()
        }
        None => line(text, size, line_height(size, 1.0), color::FG).into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_emoji_blocks_count_as_emoji() {
        for yes in [
            "👍",
            "❤️",
            "⚔️",
            "⛵",
            "🫡",
            "👍🏽",
            "👨\u{200d}👩",
            "⬆️",
            "⌚",
        ] {
            assert!(is_emoji(yes), "{yes}");
        }
        for no in ["", "gpj.exe", "a", "1", "é", "\u{202e}", "中", "‼", "ℹ"] {
            assert!(!is_emoji(no), "{no:?}");
        }
    }
}
