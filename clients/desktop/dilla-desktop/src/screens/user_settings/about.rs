//! You → About & updates (the settings redesign, design §2): the version, updates and start at login. Plan 2026-12-17
//! Task 4 gives the section its place in the nav and this hook, which draws its header only; Task 13 fills it.

use gpui::{AnyElement, App, IntoElement, Window};

use dilla_desktop_ui::components::settings::frame::section_header;

use crate::router::UserSection;
use crate::screens::settings_map;
use crate::slots::{SectionId, SlotCx};
use crate::strings::t;

/// Draws the About & updates section.
pub fn view(_ctx: &SlotCx, _window: &mut Window, _cx: &mut App) -> AnyElement {
    section_header(
        settings_map::label(SectionId::User(UserSection::About), false),
        Some(t("settingsRedesign.about.intro")),
    )
    .into_any_element()
}
