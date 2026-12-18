//! You → Safety numbers (the settings redesign, design §2): the people you share conversations with, to compare safety
//! numbers with. Plan 2026-12-17 Task 4 gives the section its place in the nav and this hook, which draws its header
//! only; Task 12 moves the contact list here from Privacy (which keeps it until then, so no row is out of reach).

use gpui::{AnyElement, App, IntoElement, Window};

use dilla_desktop_ui::components::settings::frame::section_header;

use crate::router::UserSection;
use crate::screens::settings_map;
use crate::slots::{SectionId, SlotCx};
use crate::strings::t;

/// Draws the Safety numbers section.
pub fn section(_ctx: &SlotCx, _window: &mut Window, _cx: &mut App) -> AnyElement {
    section_header(
        settings_map::label(SectionId::User(UserSection::SafetyNumbers), false),
        Some(t("settingsRedesign.safety.intro")),
    )
    .into_any_element()
}
