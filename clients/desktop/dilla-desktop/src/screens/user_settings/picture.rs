//! Settings > Profile's picture row (spec 2026-12-15, Setting a picture): drawn as its sibling fields are, the XS label over a
//! line holding the current picture (or the initials), Change, Remove when a picture is set and the save's progress; a refusal
//! or a failure is the danger line under it. The flow itself (picker, drop, crop, save) is [`crate::screens::picture_flow`],
//! shared with the server icon's row, and the crop dialog hangs from this row.

use dilla_client::features::avatars::FetchPriority;
use dilla_client::state::avatars::OwnPicture;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::text::{flow_paragraph, line, root_line_height};
use dilla_desktop_ui::tokens::{color, text};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, WindowId, div, px,
};

use super::section::UserSettings;
use crate::screens::picture_flow::{self, PictureOwner, Row};
use crate::strings::t;

/// The gap between a field's label and what it labels (`TextField`'s 6px).
const LABEL_GAP: f32 = 6.0;

impl UserSettings {
    /// The picture row, with the crop dialog it opens.
    pub(super) fn picture_row(
        &self,
        wid: WindowId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.ctx.state;
        let picture = state
            .account
            .user_id
            .and_then(|u| crate::screens::avatars::user_picture(wid, u, FetchPriority::Own, cx));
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
        let label = t("avatar.row.label");
        let mut col = div()
            .id("profile-picture")
            .debug_selector(|| "profile-picture".to_owned())
            .a11y_group(label)
            .flex()
            .flex_col()
            .gap(px(LABEL_GAP))
            .min_w_0()
            .child(line(
                label,
                text::XS,
                root_line_height(text::XS),
                color::FG_2,
            ))
            .child(row.controls(wid, cx));
        if let Some(key) = picture_flow::error_of(wid, PictureOwner::Me, cx) {
            col = col.child(
                div()
                    .id("profile-picture-error")
                    .debug_selector(|| "profile-picture-error".to_owned())
                    .a11y(Role::Alert, t(key))
                    .live(Live::Assertive)
                    .child(flow_paragraph(
                        t(key),
                        text::SM,
                        root_line_height(text::SM),
                        color::DANGER,
                    )),
            );
        }
        div()
            .child(col)
            .children(picture_flow::dialog(wid, PictureOwner::Me, cx))
            .into_any_element()
    }
}
