//! Settings -> Profile (packages/web/src/screens/settings/Profile.tsx; the settings redesign, README §4 and §5): the picture,
//! the display name, a one-line status message and a bio. The instance stores them readable, and the section says so.
//!
//! The redesign: one card of rows, the picture row first (it saves at once, through the crop dialog), then the three
//! text rows, which are the section's draft ([`super::draft`]): nothing is sent until the draft bar's Save, and every way
//! out of a changed draft asks first. Beside the form (METRICS.md "Section layouts") the preview card, 248 wide and 24
//! apart, shows how others see you as you type; below an 860 wide window it drops under the form.

use gpui::{
    AnyElement, Context, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, hsla, linear_color_stop, linear_gradient, px,
};

use dilla_desktop_ui::components::avatar::{Avatar, AvatarSize, colour_of};
use dilla_desktop_ui::components::settings::frame::{Section, layout, section_head};
use dilla_desktop_ui::components::settings::group::{Banner, BannerTone, Footnote, card};
use dilla_desktop_ui::components::text_field::{Frame, TextField};
use dilla_desktop_ui::text::{flow_paragraph, line_height, paragraph};
use dilla_desktop_ui::tokens::{color, font, radius, settings, text};

use super::draft::Failure;
use super::section::UserSettings;
use crate::screens::settings_reveal::RevealTarget;
use crate::strings::{t, tf};

/// METRICS.md "Section layouts", Profile: the preview card's column and the gap between it and the form.
pub const PREVIEW_WIDTH: f32 = 248.0;
pub const COLUMN_GAP: f32 = 24.0;
/// The preview's band: 52 high; the body's inset; the picture overlaps the band by 22.
const BAND_HEIGHT: f32 = 52.0;
const BODY_PAD: f32 = 14.0;
const AVATAR_LIFT: f32 = 22.0;
/// The picture's 4px ring in the card's colour.
const AVATAR_RING: f32 = 4.0;
/// The preview's avatar size ([`AvatarSize::Preview`]).
const AVATAR_SIZE: f32 = 48.0;
const NAME_GAP: f32 = 8.0;
/// The band's two stops: `hsl(hue s 32%)` to `hsl(hue s 18%)` at 135 degrees.
const BAND_LIGHT: f32 = 0.32;
const BAND_DARK: f32 = 0.18;
const BAND_ANGLE: f32 = 135.0;
/// METRICS.md "Text field": 38 high.
const INPUT_HEIGHT: f32 = 38.0;
/// METRICS.md "Textarea": padding 9 / 12, line height 1.5, three rows, the 1px edge.
const BIO_PAD_Y: f32 = 9.0;
const BIO_ROWS: f32 = 3.0;
const EDGE: f32 = 1.0;

/// The bio's frame: three rows of 13px at 1.5, its padding and edges.
fn bio_frame() -> Frame {
    Frame {
        height: BIO_ROWS * line_height(text::INPUT, 1.5) + 2.0 * (BIO_PAD_Y + EDGE),
        pad_y: BIO_PAD_Y,
        line: line_height(text::INPUT, 1.5),
    }
}

/// The preview's band in the person's hue. GPUI clips a child to its parent's square bounds, never to its rounded
/// corners, so the band rounds its own top corners to the card's inner radius (its 10px less the 1px edge).
fn band(name: &str) -> Div {
    div()
        .h(px(BAND_HEIGHT))
        .rounded_t(radius::XL - px(EDGE))
        .bg(linear_gradient(
            BAND_ANGLE,
            linear_color_stop(band_stop(name, BAND_LIGHT), 0.0),
            linear_color_stop(band_stop(name, BAND_DARK), 1.0),
        ))
}

fn band_stop(name: &str, lightness: f32) -> Hsla {
    let (hue, saturation, _) = colour_of(name);
    hsla(
        f32::from(hue) / 360.0,
        f32::from(saturation) / 100.0,
        lightness,
        1.0,
    )
}

/// A stacked row of the Profile card holding a text field (padding 14 / 16 / 16), the field's own label over it.
fn field_row(id: &'static str, field: TextField) -> Div {
    div()
        .debug_selector(move || format!("profile-row-{id}"))
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .pt(settings::STACKED_TOP)
        .pb(settings::STACKED_BOTTOM)
        .px(settings::ROW_PAD_X)
        .child(field)
}

impl UserSettings {
    pub(super) fn profile_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wid = window.window_handle().window_id();
        let narrow = f32::from(window.viewport_size().width) < layout::NARROW_BELOW;
        let username = self.ctx.state.account.username.clone();
        let (e, preview, failed) = {
            let d = self.draft.borrow();
            (d.evaluate(), d.preview(&username), d.failed)
        };
        let problem = |p: Option<dilla_client::features::profile::ProfileTextProblem>| {
            p.map(|p| t(p.string_key()))
        };

        let input = Frame {
            height: INPUT_HEIGHT,
            pad_y: 0.0,
            line: line_height(text::INPUT, 1.5),
        };
        // The typed name's and status's line boxes for the R13 mask (automation build only), as the bio's.
        let typed_line = |value: &str| {
            crate::screens::composer::typed_line(div().size_full(), value, input.line)
        };
        let mut display =
            TextField::new("profile-display", t("profile.display.label"), &self.display)
                .frame(input)
                .text_overlay(typed_line(&self.display.read(cx).value()));
        if let Some(text) = problem(e.problem_display) {
            display = display.error(text);
        } else if e.blank_display {
            // An emptied display name cannot be saved: the field says why as it is emptied.
            display = display.error(t("profile.error.display"));
        }
        let mut status = TextField::new("profile-status", t("profile.status.label"), &self.status)
            .frame(input)
            .text_overlay(typed_line(&self.status.read(cx).value()));
        if let Some(text) = problem(e.problem_status) {
            status = status.error(text);
        }
        // The typed bio's line boxes for the R13 mask (automation build only), over the field's text box.
        let typed = crate::screens::composer::typed_text(
            div().absolute().top_0().left_0().size_full(),
            &self.bio.read(cx).value(),
            bio_frame().line,
        );
        let mut bio = TextField::multiline("profile-bio", t("profile.bio.label"), &self.bio)
            .frame(bio_frame())
            // METRICS.md "Textarea": it resizes vertically.
            .resizable()
            .text_overlay(typed);
        if let Some(text) = problem(e.problem_bio) {
            bio = bio.error(text);
        }

        let (picture, crop_dialog) = self.picture_row(wid, &preview.display, cx);
        // Each text row is a search anchor (README §8): a result opens it in view with its field focused.
        let rows = vec![
            picture,
            RevealTarget::block("profile-display", field_row("display", display))
                .into_any_element(),
            RevealTarget::block("profile-status", field_row("status", status)).into_any_element(),
            RevealTarget::block("profile-bio", field_row("bio", bio)).into_any_element(),
        ];
        let form = div()
            .id("profile-form")
            .debug_selector(|| "profile-form".to_owned())
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(card("profile", rows))
            .child(Footnote::new("profile", t("profile.footnote")));

        let both = if narrow {
            // Below 860 the preview drops under the form, at its own width, 24 under it.
            div()
                .flex()
                .flex_col()
                .gap(px(COLUMN_GAP))
                .w_full()
                .child(form)
                .child(self.preview_card(wid, &preview, &username, cx))
        } else {
            div()
                .flex()
                .items_start()
                .gap(px(COLUMN_GAP))
                .w_full()
                .child(form)
                .child(self.preview_card(wid, &preview, &username, cx))
        };

        let mut section = Section::new(section_head(
            t("settingsRedesign.nav.group.account"),
            t("profile.title"),
            t("profile.body"),
        ));
        if let Some(banner) =
            self.load_banner(crate::router::UserSection::Profile, "profile-load-error")
        {
            section = section.block(banner);
        }
        // Why the last Save did not land (the characters, the instance's meter, anything else); the draft is kept.
        if let Some(f) = failed {
            let key = match f {
                Failure::Text => "profile.error.chars",
                Failure::Wait => "profile.error.wait",
                Failure::Save => "profile.error.save",
            };
            section = section.block(Banner::new("profile-failed", BannerTone::Danger, t(key)));
        }
        let mut col = section.block(both).into_div();
        if let Some(dialog) = crop_dialog {
            col = col.child(dialog);
        }
        col.into_any_element()
    }

    /// The preview card: how others see you, as you type.
    fn preview_card(
        &self,
        wid: gpui::WindowId,
        preview: &super::draft::Fields,
        username: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = preview.display.clone();
        let handle_line = if preview.status_msg.is_empty() {
            format!("@{username}")
        } else {
            tf(
                "you.line",
                &[("handle", username), ("status", &preview.status_msg)],
            )
        };
        let mut body = div()
            .px(px(BODY_PAD))
            .pb(px(BODY_PAD))
            .mt(px(-AVATAR_LIFT))
            // The ring is a box-shadow: it takes no room, so the avatar's box is what lays out (the ring's wrapper
            // reaches 4px past it on every side).
            .child(
                div()
                    .flex()
                    .flex_none()
                    .rounded_full()
                    .bg(color::SURFACE)
                    .p(px(AVATAR_RING))
                    .m(px(-AVATAR_RING))
                    .w(px(AVATAR_SIZE + 2.0 * AVATAR_RING))
                    .child(
                        Avatar::new("profile-preview-avatar", name.clone())
                            .size(AvatarSize::Preview)
                            .picture(self.ctx.state.account.user_id.and_then(|u| {
                                crate::screens::avatars::user_picture(
                                    wid,
                                    u,
                                    dilla_client::features::avatars::FetchPriority::Own,
                                    cx,
                                )
                            }))
                            .animate(dilla_desktop_ui::components::Animate::Always),
                    ),
            )
            .child(
                div().mt(px(NAME_GAP)).child(
                    flow_paragraph(
                        name.clone(),
                        text::MD,
                        dilla_desktop_ui::text::root_line_height(text::MD),
                        color::FG,
                    )
                    .weight(font::WEIGHT_DISPLAY),
                ),
            )
            .child(flow_paragraph(
                handle_line,
                text::XS,
                dilla_desktop_ui::text::root_line_height(text::XS),
                color::FG_2,
            ));
        if !preview.bio.is_empty() {
            body = body.child(div().mt(px(NAME_GAP)).children(paragraph(
                &preview.bio,
                text::BTN,
                dilla_desktop_ui::text::root_line_height(text::BTN),
                color::FG_STRONG,
                PREVIEW_WIDTH - 2.0 * (EDGE + BODY_PAD),
            )));
        }
        div()
            .id("profile-preview")
            .debug_selector(|| "profile-preview".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(PREVIEW_WIDTH))
            .overflow_hidden()
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::HAIRLINE_2)
            .rounded(radius::XL)
            .child(band(&name))
            .child(body)
            .into_any_element()
    }
}

/// Task 9 (2026-11-26): the preview's band rounds its top corners to the card's inner radius (10px less the 1px edge), so no
/// square of band shows outside the round edge (GPUI clips a child to its parent's square bounds).
#[cfg(test)]
mod tests {
    use gpui::{AbsoluteLength, Styled, px};

    #[test]
    fn the_preview_band_follows_the_card_s_inner_corners() {
        let mut b = super::band("Ada");
        let r = b.style().corner_radii.clone();
        let inner: Option<AbsoluteLength> = Some((super::radius::XL - px(super::EDGE)).into());
        assert_eq!(r.top_left, inner);
        assert_eq!(r.top_right, inner);
        assert_eq!(r.bottom_left, None);
    }
}
