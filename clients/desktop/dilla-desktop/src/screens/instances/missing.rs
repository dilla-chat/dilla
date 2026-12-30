//! The page the manager window shows instead of its fields while the data folder is a link that leads nowhere (Claude
//! Design 2026-12-29, A5): what is missing and where it was, **Try again** first, **Start fresh** second and quieter.

use std::path::PathBuf;
use std::rc::Rc;

use dilla_client::instances::{MissingFolder, missing_folder, start_fresh};
use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, div,
};

use dilla_desktop_ui::a11y;
use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::text::{line_height, paragraph};
use dilla_desktop_ui::tokens::{color, font, text};

use crate::strings::t;
use crate::tracked_box;

/// Starts the app again; the page stays when that fails.
pub type StartAgain = Rc<dyn Fn(&mut App) -> std::io::Result<()>>;

pub struct MissingPage {
    root: PathBuf,
    missing: MissingFolder,
    retry: FocusHandle,
    start_again: StartAgain,
}

impl MissingPage {
    /// The page for `root`, with the focus on Try again; `None` when its folder is not missing.
    pub fn new(
        root: PathBuf,
        start_again: StartAgain,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Self> {
        let missing = missing_folder(&root)?;
        let retry = cx.focus_handle();
        window.focus(&retry, cx);
        Some(Self {
            root,
            missing,
            retry,
            start_again,
        })
    }

    /// The page's content in a column `width` wide.
    pub fn render(&self, width: f32) -> AnyElement {
        let words = |said: &str, size, ink| {
            a11y::paragraph(
                said.to_owned(),
                div().flex().flex_col().children(paragraph(
                    said,
                    size,
                    line_height(size, 1.6),
                    ink,
                    width,
                )),
            )
        };
        let folder: SharedString = self.missing.folder.display().to_string().into();
        let title = t("startup.dataFolderMissing.title");
        let retry = {
            let (root, start_again) = (self.root.clone(), self.start_again.clone());
            Button::new("missing-retry", t("startup.dataFolderMissing.retry"))
                .variant(ButtonVariant::Accent)
                .focus_handle(&self.retry)
                .on_click(move |_, _, cx| {
                    if missing_folder(&root).is_none() {
                        let _ = start_again(cx);
                    }
                })
        };
        let fresh = self.missing.replaceable.then(|| {
            let (root, start_again) = (self.root.clone(), self.start_again.clone());
            let button = Button::new("missing-fresh", t("startup.dataFolderMissing.fresh"))
                .variant(ButtonVariant::Ghost)
                .a11y_name(t("startup.dataFolderMissing.freshLabel"))
                .on_click(move |_, _, cx| match start_fresh(&root) {
                    Ok(()) => {
                        let _ = start_again(cx);
                    }
                    Err(e) => log::warn!(
                        "dilla-desktop: the link to the data folder could not be set aside ({:?})",
                        e.kind()
                    ),
                });
            div()
                .mt_8()
                .pt_4()
                .border_t_1()
                .border_color(color::HAIRLINE_2)
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .child(words(
                    t("startup.dataFolderMissing.freshHelp"),
                    text::SM,
                    color::FG_2,
                ))
                .child(tracked_box("missing-fresh-button", button))
        });
        div()
            .id("missing-folder")
            .debug_selector(|| "missing-folder".to_owned())
            .flex()
            .flex_col()
            .items_start()
            .child(a11y::heading(
                1,
                title,
                div().flex().flex_col().children(
                    paragraph(
                        title,
                        text::WELCOME,
                        line_height(text::WELCOME, 1.3),
                        color::FG,
                        width,
                    )
                    .into_iter()
                    .map(|l| l.weight(font::WEIGHT_DISPLAY)),
                ),
            ))
            .child(div().mt_4().child(words(
                t("startup.dataFolderMissing.where"),
                text::MD,
                color::FG_2,
            )))
            .child(
                div()
                    .mt_2()
                    .font_family(font::MONO)
                    .child(words(&folder, text::MD, color::FG)),
            )
            .child(div().mt_4().mb_4().child(words(
                t("startup.dataFolderMissing.help"),
                text::MD,
                color::FG_2,
            )))
            .child(tracked_box("missing-retry-button", retry))
            .children(fresh)
            .into_any_element()
    }
}
