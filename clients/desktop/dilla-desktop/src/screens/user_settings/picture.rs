//! Settings > Profile's picture row (spec 2026-12-15, Setting a picture; the settings redesign, README §5): a row of the
//! Profile card, its picture (or the initials) leading, "Profile picture" over "Choose an image, or drop one here.", and
//! Change, Remove when a picture is set and the save's progress at the right. A refusal or a failure is the danger line
//! under it. The flow itself (picker, drop, crop, save) is [`crate::screens::picture_flow`], shared with the server icon's
//! row, and the crop dialog hangs from this row. A picture saves at once: it is never part of the Profile draft.

use dilla_client::features::avatars::FetchPriority;
use dilla_client::state::avatars::OwnPicture;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::Animate;
use dilla_desktop_ui::components::avatar::{Avatar, AvatarShape, AvatarSize};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::settings::row::{Leading, SettingsRow};
use dilla_desktop_ui::text::{flow_paragraph, line, root_line_height};
use dilla_desktop_ui::tokens::{color, radius, settings, text};
use gpui::{
    AnyElement, Context, ExternalPaths, InteractiveElement, IntoElement, ParentElement, Styled,
    WindowId, div,
};

use super::section::UserSettings;
use crate::screens::picture_flow::{self, PictureOwner};
use crate::strings::t;

impl UserSettings {
    /// The picture row (a row of the Profile card, the danger line under it while there is one) and the crop dialog it
    /// opens, apart: the dialog floats over the frame, outside the card.
    pub(super) fn picture_row(
        &self,
        wid: WindowId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let owner = PictureOwner::Me;
        let state = &self.ctx.state;
        let picture = state
            .account
            .user_id
            .and_then(|u| crate::screens::avatars::user_picture(wid, u, FetchPriority::Own, cx));
        let step = picture_flow::own_step(&state.avatars.own);
        let busy = picture_flow::busy(wid, owner, cx) || step.is_some();
        let set = matches!(state.avatars.own, OwnPicture::Set(_));

        // The picture, a drop target: a file dropped on it counts as chosen; it lights while one is over it.
        let avatar = Avatar::new(
            (gpui::ElementId::from("profile-picture-drop"), "avatar"),
            name.to_owned(),
        )
        .size(AvatarSize::Confirm)
        .shape(AvatarShape::Circle)
        .picture(picture)
        .animate(Animate::Always);
        let target = div()
            .id((gpui::ElementId::from("profile-picture-drop"), "target"))
            .flex_none()
            .rounded(radius::AVATAR)
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(color::HOVER))
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                picture_flow::dropped(owner, paths, window, cx);
            })
            .child(avatar);

        let label = t("avatar.row.label");
        let mut row = SettingsRow::new("profile-picture-row", label)
            .hint(t("settingsRedesign.profile.pictureHint"))
            .leading(Leading::Picture(
                crate::tracked_box("profile-picture-drop", target).into_any_element(),
            ));
        let progress = step
            .map(picture_flow::step_key)
            .or_else(|| busy.then_some("avatar.saving.processing"))
            .map(t);
        if let Some(text_) = progress {
            row = row.child(
                div()
                    .id("picture-progress")
                    .debug_selector(|| "picture-progress".to_owned())
                    .a11y(Role::Label, text_)
                    .live(Live::Polite)
                    .child(line(
                        text_,
                        text::XS,
                        root_line_height(text::XS),
                        color::FG_3,
                    )),
            );
        }
        row = row.child(crate::tracked_box(
            "profile-picture-change",
            Button::new("profile-picture-change", t("avatar.change"))
                .size(ButtonSize::SettingsRow)
                .disabled(busy)
                .on_click(move |_, window, cx| picture_flow::pick(owner, window, cx)),
        ));
        if set {
            row = row.child(crate::tracked_box(
                "profile-picture-remove",
                Button::new("profile-picture-remove", t("avatar.remove"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::SettingsRow)
                    .disabled(busy)
                    .on_click(move |_, window, cx| picture_flow::remove(owner, window, cx)),
            ));
        }

        let mut cell = div()
            .id("profile-picture")
            .debug_selector(|| "profile-picture".to_owned())
            .flex()
            .flex_col()
            .min_w_0()
            .child(crate::screens::settings_reveal::anchored(
                "profile-picture",
                row,
            ));
        if let Some(key) = picture_flow::error_of(wid, owner, cx) {
            cell = cell.child(
                div()
                    .id("profile-picture-error")
                    .debug_selector(|| "profile-picture-error".to_owned())
                    .a11y(Role::Alert, t(key))
                    .live(Live::Assertive)
                    .px(settings::ROW_PAD_X)
                    .pb(settings::ROW_PAD_Y)
                    .child(flow_paragraph(
                        t(key),
                        text::BTN,
                        root_line_height(text::BTN),
                        color::DANGER,
                    )),
            );
        }
        (
            cell.into_any_element(),
            picture_flow::dialog(wid, owner, cx),
        )
    }
}
