//! Settings -> Appearance (packages/web/src/screens/settings/Appearance.tsx): the theme, the density and reduced motion.
//!
//! A choice applies at once. Density and reduced motion are kept in the store (`setSetting`, the client's
//! `Profile::set_density` and `set_reduce_motion`); the chosen density restyles the whole window at once
//! ([`crate::density`]: the shell follows the saved choice, and a window without a client takes the click itself). The
//! theme has the one entry, Signal.
//!
//! The brief names three densities (compact, regular, cozy); the web client admits two (`isSettingValue`: `regular`, `compact`;
//! the stylesheet's `cozy` is a Storybook step only), and parity wins, so the Segmented has the two.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use dilla_client::state::profile::{DensitySetting, MotionSetting};
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::settings::frame::{Section, section_header};
use dilla_desktop_ui::components::settings::row::{GroupPosition, SettingsRow};
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, text};

use super::section::UserSettings;
use crate::strings::t;

impl UserSettings {
    fn set_density(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setting) = DensitySetting::from_id(value) else {
            return;
        };
        let Some(client) = self.ctx.client.clone() else {
            // No client (a fixture's window): the choice is kept in the window, as Notify keeps its own, so a click
            // shows what it shows in the app, and the whole window takes the density at once.
            self.local_density = Some(setting);
            crate::density::set(window, crate::density::of_setting(setting), cx);
            cx.notify();
            return;
        };
        self.appearance_failed = false;
        self.appearance_pending = true;
        let rx = client.profile().set_density(setting);
        self.settled(rx, cx);
    }

    fn set_motion(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(setting) = MotionSetting::from_id(value) else {
            return;
        };
        let Some(client) = self.ctx.client.clone() else {
            // No client (a fixture's window): the choice is kept in the window, as Notify keeps its own, so a click
            // shows what it shows in the app.
            self.local_motion = Some(setting);
            cx.notify();
            return;
        };
        self.appearance_failed = false;
        self.appearance_pending = true;
        let rx = client.profile().set_reduce_motion(setting);
        self.settled(rx, cx);
    }

    fn settled(
        &mut self,
        rx: tokio::sync::oneshot::Receiver<Result<(), dilla_client::ClientError>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let r = rx.await;
            let _ = this.update(cx, |this, cx| {
                this.appearance_pending = false;
                this.appearance_failed = !matches!(r, Ok(Ok(())));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn appearance_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.ctx.state.profile;
        let this = cx.entity();
        let density_now = self.local_density.unwrap_or(state.density);
        let motion_now = self.local_motion.unwrap_or(state.reduce_motion);

        let theme = SettingsRow::new("appearance-theme-row", t("appearance.theme.label"))
            .icon(IconName::Eye)
            .child(Segmented::new(
                "appearance-theme",
                &[("signal", t("appearance.theme.signal"))],
                "signal",
            ))
            .position(GroupPosition::Only);
        let density_row = SettingsRow::new("appearance-density-row", t("workspace.density"))
            .icon(IconName::LayoutGrid)
            .child(
                Segmented::new(
                    "appearance-density",
                    &[
                        ("regular", t("workspace.density.regular")),
                        ("compact", t("workspace.density.compact")),
                    ],
                    density_now.id(),
                )
                .option_child(|v| option_probe("appearance-density", v))
                .on_change({
                    let this = this.clone();
                    move |v, window, cx| {
                        let v = v.to_owned();
                        this.update(cx, |s, cx| s.set_density(&v, window, cx));
                    }
                }),
            )
            .position(GroupPosition::Only);
        let motion_row = SettingsRow::new("appearance-motion-row", t("workspace.motion"))
            .icon(IconName::Activity)
            .child(
                Segmented::new(
                    "appearance-motion",
                    &[
                        ("system", t("workspace.motion.system")),
                        ("on", t("workspace.motion.on")),
                        ("off", t("workspace.motion.off")),
                    ],
                    motion_now.id(),
                )
                .option_child(|v| option_probe("appearance-motion", v))
                .on_change({
                    let this = this.clone();
                    move |v, _, cx| {
                        let v = v.to_owned();
                        this.update(cx, |s, cx| s.set_motion(&v, cx));
                    }
                }),
            )
            .position(GroupPosition::Only);

        // The three rows touch (`.d-settings-row + .d-settings-row`): one group, its edges shared. Each is a search
        // anchor: a result opens it in view, focused and ringed (README §8).
        use crate::screens::settings_reveal::RevealTarget;
        let rows = div()
            .flex()
            .flex_col()
            .child(RevealTarget::row("appearance-theme", move |ring| {
                theme
                    .position(GroupPosition::First)
                    .ring(ring)
                    .into_any_element()
            }))
            .child(RevealTarget::row("appearance-density", move |ring| {
                density_row
                    .position(GroupPosition::Middle)
                    .ring(ring)
                    .into_any_element()
            }))
            .child(RevealTarget::row("appearance-motion", move |ring| {
                motion_row
                    .position(GroupPosition::Last)
                    .ring(ring)
                    .into_any_element()
            }));
        let mut section = Section::new(section_header(t("appearance.title"), None)).block(rows);
        if let Some(banner) = self.load_banner(
            crate::router::UserSection::Appearance,
            "appearance-load-error",
        ) {
            section = section.block(banner);
        }
        if self.appearance_pending {
            section = section.paragraph(line(
                t("workspace.preference.pending"),
                text::UI,
                dilla_desktop_ui::text::root_line_height(text::UI),
                color::FG_2,
            ));
        }
        if self.appearance_failed {
            section = section.block(Banner::new(
                "appearance-failed",
                BannerTone::Danger,
                t("workspace.preference.error"),
            ));
        }
        let col = section.into_div();
        col.into_any_element()
    }
}

/// The automation build's name of a Segmented option (`<group>-<value>`, the fixtures' `gpui` step ids); none otherwise.
fn option_probe(group: &str, value: &str) -> Option<gpui::AnyElement> {
    #[cfg(feature = "automation")]
    {
        use gpui::IntoElement as _;
        Some(
            crate::automation::bounds_probe(crate::screens::channel_list::probe_id(group, value))
                .into_any_element(),
        )
    }
    #[cfg(not(feature = "automation"))]
    {
        let _ = (group, value);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_steps_the_shared_components_density() {
        use crate::density::of_setting;
        use dilla_desktop_ui::metrics::Density;
        assert_eq!(of_setting(DensitySetting::Compact), Density::Compact);
        assert_eq!(of_setting(DensitySetting::Regular), Density::Regular);
        assert!(Density::Compact.group_gap() < Density::Regular.group_gap());
    }
}
