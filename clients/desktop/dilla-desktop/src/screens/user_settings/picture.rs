//! Settings > Profile's picture row (spec 2026-12-15, Setting a picture): the current picture (or the initials) with Change and
//! Remove, the progress of a save, and the crop dialog. The flow itself (picker, drop, crop, save) is
//! [`crate::screens::picture_flow`], shared with the server icon's row.

use dilla_client::features::avatars::FetchPriority;
use dilla_client::state::avatars::OwnPicture;
use dilla_desktop_ui::components::settings::row::{GroupPosition, SettingsRow};
use gpui::{AnyElement, Context, IntoElement, ParentElement, WindowId, div};

use super::section::UserSettings;
use crate::screens::picture_flow::{self, PictureOwner, Row};
use crate::strings::t;

impl UserSettings {
    /// The picture row, with the crop dialog it opens.
    pub(super) fn picture_row(
        &self,
        wid: WindowId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.ctx.state;
        let me = state.account.user_id;
        let picture =
            me.and_then(|u| crate::screens::avatars::user_picture(wid, u, FetchPriority::Own, cx));
        let row = Row {
            drop_id: "profile-picture-drop",
            change_id: "profile-picture-change",
            remove_id: "profile-picture-remove",
            owner: PictureOwner::Me,
            name: name.to_owned(),
            picture,
            set: matches!(state.avatars.own, OwnPicture::Set(_)),
            step: picture_flow::own_step(&state.avatars.own),
        };
        div()
            .child(
                SettingsRow::new("profile-picture", t("avatar.row.label"))
                    .position(GroupPosition::Only)
                    .child(row.controls(wid, cx)),
            )
            .children(picture_flow::dialog(wid, PictureOwner::Me, cx))
            .into_any_element()
    }
}
