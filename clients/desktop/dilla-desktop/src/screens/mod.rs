//! The screens and the pieces they share. One module (a file or a directory) per area of the ownership map
//! (clients/desktop/OWNERSHIP.md); the list is Task 1's, and no Wave 1 task adds a line here.

// Task 8 (shell).
pub mod activity;
pub mod avatars;
pub mod channel_list;
pub mod emoji_images;
pub mod header;
pub mod rail;
#[cfg(feature = "test-hooks")]
pub mod redraws;
pub mod shell;
pub mod shell_parts;
pub mod titlebar;
pub mod user_panel;
// Task 9 (messages).
pub mod composer;
pub mod messages;
pub mod restored;
pub mod timeline;
// Tasks 10-23.
pub mod attachments;
pub mod bot_admin;
pub mod bytes_field;
pub mod commands;
pub mod dms;
pub mod effects;
pub mod host_reports;
pub mod members;
pub mod notify;
pub mod overlay;
pub mod person_menu;
pub mod reactions;
pub mod ring;
pub mod search;
pub mod server_settings;
pub mod settings_host;
// The settings redesign's section map (plan 2026-12-17 Task 4).
pub mod settings_map;
// The settings redesign's per-row Saved / failed status (plan 2026-12-17 Task 5).
pub mod settings_status;
// The settings redesign's open-at-a-row: scroll, focus and the 1.2 s ring (plan 2026-12-17 Task 6).
pub mod settings_reveal;
// The screen-share picker (GPUI parity plan Package 2).
pub mod picture_flow;
pub mod share_picker;
pub mod soundboard;
pub mod threads;
pub mod user_settings;
pub mod voice;
pub mod voice_settings;
pub mod webhook_avatar;
// Task 24 (diagnostics).
pub mod boot;
pub mod diagnostics;
// Task 25 (onboarding).
pub mod access_chips;
pub mod create;
pub mod onboarding;
// Task 26 (factors).
pub mod factor;
pub mod sign_in;
// Task 27 (instances).
pub mod instances;
pub mod read_aloud;
#[cfg(test)]
pub(crate) mod testing;

use gpui::{App, IntoElement, KeyBinding, ParentElement, Pixels, Styled, actions, div};

actions!(dilla_desktop, [FocusNext, FocusPrevious]);

/// `--label-tracking-wide` (packages/design-tokens): the letter spacing of tracked capitals, in em.
pub const LABEL_TRACKING_WIDE: f32 = 0.12;

/// Tab and Shift+Tab move the focus through the screen's fields and buttons in their order, as in the browser.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]);
}

/// A square of `size` holding a centred child (an icon button's hit area).
pub fn centred(size: Pixels, child: impl IntoElement) -> gpui::Div {
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}
