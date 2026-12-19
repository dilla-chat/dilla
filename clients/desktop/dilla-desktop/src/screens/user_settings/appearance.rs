//! Settings -> Appearance (packages/web/src/screens/settings/Appearance.tsx; the settings redesign, README §4 to §6): the
//! density (Layout) and the animations (Motion).
//!
//! A choice applies at once. Density and reduced motion are kept in the store (`setSetting`, the client's
//! `Profile::set_density` and `set_reduce_motion`); the chosen density restyles the whole window at once
//! ([`crate::density`]: the shell follows the saved choice, and a window without a client takes the click itself). Each
//! row says "Saved" when its choice was kept, or that it is back where it was, with Try again
//! ([`crate::screens::settings_status`]).
//!
//! The Theme row is gone (spec decision 4: one theme, no choice). "Reduced motion" (Use system setting, On, Off) is now
//! "Animations" (Match system, Reduce, Full): the same `reduceMotion` pref, Reduce its `On` and Full its `Off`, so the
//! options are no longer On and Off of a negative.
//!
//! The brief named three densities (compact, regular, cozy); the web client admits two (`isSettingValue`: `regular`,
//! `compact`), and parity wins, so the Segmented has the two.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div};

use dilla_client::state::profile::{DensitySetting, MotionSetting};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;

use super::section::{ProfileCall, UserSettings};
use crate::router::UserSection;
use crate::screens::settings_reveal::RevealTarget;
use crate::screens::settings_status::{self, RowKey};
use crate::slots::SectionId;
use crate::strings::t;

/// The density options: the pref's id and the option's label key.
const DENSITIES: [(DensitySetting, &str); 2] = [
    (DensitySetting::Regular, "workspace.density.regular"),
    (DensitySetting::Compact, "workspace.density.compact"),
];

/// The Animations options over the same `reduceMotion` pref: Match system is `System`, Reduce is `On`, Full is `Off`.
pub const ANIMATIONS: [(MotionSetting, &str); 3] = [
    (
        MotionSetting::System,
        "settingsRedesign.appearance.animations.system",
    ),
    (
        MotionSetting::On,
        "settingsRedesign.appearance.animations.reduce",
    ),
    (
        MotionSetting::Off,
        "settingsRedesign.appearance.animations.full",
    ),
];

/// The rows' keys in the per-row status store.
fn row_key(row: &'static str) -> RowKey {
    (SectionId::User(UserSection::Appearance), row.into())
}

fn density_label(d: DensitySetting) -> &'static str {
    DENSITIES
        .iter()
        .find(|(v, _)| *v == d)
        .map_or("", |(_, k)| t(k))
}

/// The Animations option a motion pref shows as.
pub fn animations_label(m: MotionSetting) -> &'static str {
    ANIMATIONS
        .iter()
        .find(|(v, _)| *v == m)
        .map_or("", |(_, k)| t(k))
}

impl UserSettings {
    fn set_density(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setting) = DensitySetting::from_id(value) else {
            return;
        };
        let previous = self.local_density.unwrap_or(self.ctx.state.profile.density);
        let Some(rx) = self.call(ProfileCall::Density(setting), cx) else {
            // No client (a fixture's window): the choice is kept in the window, as Notify keeps its own, so a click
            // shows what it shows in the app, and the whole window takes the density at once.
            self.local_density = Some(setting);
            crate::density::set(window, crate::density::of_setting(setting), cx);
            cx.notify();
            return;
        };
        let this = cx.entity().downgrade();
        let retry: settings_status::Retry = Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| v.set_density(setting.id(), window, cx));
        });
        settings_status::track(
            rx,
            row_key("density"),
            SharedString::from(density_label(previous)),
            retry,
            window,
            cx,
        );
        cx.notify();
    }

    fn set_motion(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setting) = MotionSetting::from_id(value) else {
            return;
        };
        let previous = self
            .local_motion
            .unwrap_or(self.ctx.state.profile.reduce_motion);
        let Some(rx) = self.call(ProfileCall::Motion(setting), cx) else {
            // No client (a fixture's window): the choice is kept in the window, as Notify keeps its own, so a click
            // shows what it shows in the app.
            self.local_motion = Some(setting);
            cx.notify();
            return;
        };
        let this = cx.entity().downgrade();
        let retry: settings_status::Retry = Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| v.set_motion(setting.id(), window, cx));
        });
        settings_status::track(
            rx,
            row_key("motion"),
            SharedString::from(animations_label(previous)),
            retry,
            window,
            cx,
        );
        cx.notify();
    }

    pub(super) fn appearance_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wid = window.window_handle().window_id();
        let state = &self.ctx.state.profile;
        let this = cx.entity();
        let density_now = self.local_density.unwrap_or(state.density);
        let motion_now = self.local_motion.unwrap_or(state.reduce_motion);

        let density_options: Vec<(&str, &str)> =
            DENSITIES.iter().map(|(v, k)| (v.id(), t(k))).collect();
        let density_row = SettingsRow::new("appearance-density-row", t("workspace.density"))
            .hint(t("settingsRedesign.appearance.densityHint"))
            .status(settings_status::status(wid, row_key("density"), cx))
            .child(
                Segmented::new("appearance-density", &density_options, density_now.id())
                    .settings()
                    .label(t("workspace.density"))
                    .option_child(|v| option_probe("appearance-density", v))
                    .on_change({
                        let this = this.clone();
                        move |v, window, cx| {
                            let v = v.to_owned();
                            this.update(cx, |s, cx| s.set_density(&v, window, cx));
                        }
                    }),
            );
        let motion_options: Vec<(&str, &str)> =
            ANIMATIONS.iter().map(|(v, k)| (v.id(), t(k))).collect();
        let animations = t("settingsRedesign.appearance.animations");
        let motion_row = SettingsRow::new("appearance-motion-row", animations)
            .hint(t("settingsRedesign.appearance.animationsHint"))
            .status(settings_status::status(wid, row_key("motion"), cx))
            .child(
                Segmented::new("appearance-motion", &motion_options, motion_now.id())
                    .settings()
                    .label(animations)
                    .option_child(|v| option_probe("appearance-motion", v))
                    .on_change({
                        let this = this.clone();
                        move |v, window, cx| {
                            let v = v.to_owned();
                            this.update(cx, |s, cx| s.set_motion(&v, window, cx));
                        }
                    }),
            );

        // Each row is a search anchor: a result opens it in view, focused and ringed (README §8).
        let layout_group = SettingsGroup::new(
            "appearance-layout",
            t("settingsRedesign.appearance.group.layout"),
        )
        .card(vec![
            RevealTarget::row("appearance-density", move |ring| {
                density_row.ring(ring).into_any_element()
            })
            .into_any_element(),
        ]);
        let motion_group = SettingsGroup::new(
            "appearance-motion-group",
            t("settingsRedesign.appearance.group.motion"),
        )
        .card(vec![
            RevealTarget::row("appearance-motion", move |ring| {
                motion_row.ring(ring).into_any_element()
            })
            .into_any_element(),
        ]);

        let mut section = Section::new(section_head(
            t("settingsRedesign.nav.group.app"),
            t("appearance.title"),
            t("settingsRedesign.appearance.intro"),
        ));
        if let Some(banner) = self.load_banner(UserSection::Appearance, "appearance-load-error") {
            section = section.block(banner);
        }
        section
            .block(
                div()
                    .flex()
                    .flex_col()
                    .gap(dilla_desktop_ui::tokens::settings::GROUP_GAP)
                    .child(layout_group)
                    .child(motion_group),
            )
            .into_div()
            .into_any_element()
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

    /// Spec decision 4 and README §5: Animations is the same pref, Reduce its `On` and Full its `Off`.
    #[test]
    fn animations_name_the_motion_pref() {
        assert_eq!(animations_label(MotionSetting::System), "Match system");
        assert_eq!(animations_label(MotionSetting::On), "Reduce");
        assert_eq!(animations_label(MotionSetting::Off), "Full");
    }
}
