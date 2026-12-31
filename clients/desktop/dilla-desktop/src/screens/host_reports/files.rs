//! The files of an opened report. They are fetched only when somebody presses Open, from the conversation the message is
//! in; a file's name and type are its sender's words.

use std::path::PathBuf;
use std::sync::Arc;

use dilla_client::features::attachments::{Attachments, Descriptor, safe_name};
use dilla_client::features::reports::{Report, Reported};
use dilla_client::state::ReportId;
use dilla_desktop_ui::a11y::{Accessible, Role, announce};
use dilla_desktop_ui::components::attachments::lightbox::{LightboxProps, lightbox};
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::dialog::{OVERLAY_CONTEXT, TrapNext, TrapPrevious, trap_tab};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, radius, text};
use gpui::{
    AnyElement, Context, FocusHandle, Image, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Styled, StyledImage, Window, anchored, deferred, div, img, px,
};

use super::{Queue, find, open};
use crate::screens::attachments::{over_the_cap, ui};
use crate::strings::{t, tf};

/// The place of a file: its report, and which of its files it is.
pub(super) type FileKey = (ReportId, usize);

/// The small preview's width; it is 4 by 3.
const PREVIEW_W: f32 = 64.0;
const GLYPH: f32 = 32.0;
/// Over the settings' own frame.
const VIEWER_LAYER: usize = 9;

/// What an open came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileState {
    Opening,
    Failed(&'static str),
}

/// A picture that was opened, over the whole window.
pub(super) struct Viewer {
    pub key: FileKey,
    name: String,
    size: u64,
    pub image: Arc<Image>,
    panel: FocusHandle,
    close: FocusHandle,
}

fn shown_name(file: &Descriptor) -> String {
    safe_name(&file.name, t("shell.attachment.unnamed"))
}

/// Whether the file opens as a picture here, by its type; its bytes decide in the end.
fn is_picture(file: &Descriptor) -> bool {
    matches!(
        file.mime.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

/// "1.2 MB · PNG · 1600 × 1200".
fn about(file: &Descriptor, name: &str) -> String {
    let word = |s: &str| {
        let fits = (1..=5).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric());
        fits.then(|| s.to_ascii_uppercase())
    };
    let kind = name
        .rsplit_once('.')
        .and_then(|(_, ext)| word(ext))
        .or_else(|| file.mime.split_once('/').and_then(|(_, sub)| word(sub)));
    let sides = file.w.zip(file.h).map(|(w, h)| format!("{w} × {h}"));
    [Some(ui::format_size(file.size)), kind, sides]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

impl Queue {
    fn file(&self, (id, i): FileKey) -> Option<Descriptor> {
        let m = self.report(id)?.message.as_ref()?;
        m.files.get(i).map(|f| f.file.clone())
    }

    /// The report's files, each with its way to open.
    pub(super) fn files(
        &mut self,
        r: &Report,
        m: &Reported,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        (0..m.files.len())
            .filter(|i| self.file_shows((r.id, *i)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|i| self.file_row((r.id, i), &m.files[i].file, cx))
            .collect()
    }

    fn file_row(&mut self, key: FileKey, file: &Descriptor, cx: &mut Context<Self>) -> AnyElement {
        let name = shown_name(file);
        let desk = self.desk.clone();
        // It came inside the report.
        let preview = self
            .kept
            .previews
            .entry(key)
            .or_insert_with(|| {
                let bytes = desk
                    .filter(|_| file.has_thumb())
                    .and_then(|d| d.preview(file))?;
                ui::picture(&bytes)
            })
            .clone();
        let lead = match preview {
            Some(image) => div()
                .id(("host-report-preview", key.1))
                .a11y(
                    Role::Image,
                    tf("hostReports.file.preview", &[("name", &name)]),
                )
                .flex_none()
                .w(px(PREVIEW_W))
                .h(px(PREVIEW_W * 3.0 / 4.0))
                .rounded(radius::MD)
                .overflow_hidden()
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
                .into_any_element(),
            None => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(GLYPH))
                .rounded(radius::MD)
                .bg(color::SURFACE_HI)
                .child(
                    Icon::new(IconName::File)
                        .size(px(super::len::FILE_GLYPH))
                        .color(color::FG_2),
                )
                .into_any_element(),
        };
        let state = self.kept.files.get(&key).copied();
        let large = over_the_cap(file.size);
        let button = (!large).then(|| {
            let opening = state == Some(FileState::Opening);
            Button::new(
                ("host-report-file", key.1),
                t(match opening {
                    true => "hostReports.file.opening",
                    false => "hostReports.file.open",
                }),
            )
            .a11y_name(tf("hostReports.file.open.said", &[("name", &name)]))
            .size(ButtonSize::SettingsRow)
            .blocked(opening)
            .on_click(cx.listener(move |q, _, window, cx| q.open_file(key, window, cx)))
        });
        let trouble = match state {
            _ if large => Some(t("shell.attachment.tooLarge")),
            Some(FileState::Failed(words)) => Some(words),
            _ => None,
        };
        let meta = about(file, &name);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(super::len::GAP))
                    .min_w_0()
                    .px(px(super::len::BOX_X))
                    .py(px(super::len::BOX_Y))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(color::HAIRLINE_2)
                    .bg(color::SURFACE_2)
                    .child(lead)
                    .child(
                        dilla_desktop_ui::a11y::paragraph(
                            format!("{name}, {meta}"),
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    line(name.clone(), text::SM, 18.0, color::FG)
                                        .weight(font::WEIGHT_LABEL)
                                        .ellipsis(),
                                )
                                .child(line(meta, text::META, 15.0, color::FG_3).ellipsis()),
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .children(button),
            )
            .children(trouble.map(|words| {
                div()
                    .flex()
                    .gap(px(super::len::NARROW_GAP))
                    .pt(px(super::len::TROUBLE_TOP))
                    .child(
                        div().flex_none().pt(px(super::len::GLYPH_DROP)).child(
                            Icon::new(IconName::Info)
                                .size(px(super::len::INFO_GLYPH))
                                .color(color::FG_2),
                        ),
                    )
                    .child(open::small(words).flex_1().min_w_0())
            }))
            .into_any_element()
    }

    /// Open was pressed: a picture is shown over the window; for any other file the person says where it goes first.
    fn open_file(&mut self, key: FileKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.kept.files.get(&key) == Some(&FileState::Opening) {
            return;
        }
        let (Some(desk), Some(file)) = (self.desk.clone(), self.file(key)) else {
            return;
        };
        let here = self.held(key.0).and_then(find::channel_here);
        // Another conversation's file is asked for too, where the host says which it is: it decides.
        let Some(channel) = here.or(self.report(key.0).and_then(|r| r.channel)) else {
            return self.file_failed(key, "E_FORBIDDEN", window, cx);
        };
        self.kept.files.remove(&key);
        let run = self.run;
        // What the page does not show is neither fetched nor written.
        let live =
            move |q: &Self| q.run == run && q.kept.opened == Some(key.0) && q.file_shows(key);
        let picture = is_picture(&file);
        let name = shown_name(&file);
        let path = (!picture).then(|| cx.prompt_for_new_path(&home(), Some(&name)));
        if picture {
            self.kept.files.insert(key, FileState::Opening);
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut to: Option<PathBuf> = None;
            if let Some(asked) = path {
                let Ok(Ok(Some(chosen))) = asked.await else {
                    return;
                };
                to = Some(chosen);
                // Left, or removed, while the dialog asked: nothing is fetched and nothing written.
                let go = this.update(cx, |q, cx| {
                    live(q) && {
                        q.kept.files.insert(key, FileState::Opening);
                        cx.notify();
                        true
                    }
                });
                if !matches!(go, Ok(true)) {
                    return;
                }
            }
            let opened = desk.open(channel, &file).await;
            let _ = this.update_in(cx, |q, window, cx| {
                if q.run != run {
                    return;
                }
                q.kept.files.remove(&key);
                if !live(q) {
                    return;
                }
                match (opened, to) {
                    (Err(code), _) => q.file_failed(key, &code, window, cx),
                    (Ok(opened), Some(path)) => {
                        if Attachments::save(&path, &opened.bytes).is_err() {
                            q.file_failed(key, "E_SAVE", window, cx);
                        }
                    }
                    (Ok(opened), None) => match ui::picture(&opened.bytes) {
                        Some(image) => q.view(key, image, window, cx),
                        // It is no picture, whatever it says.
                        None => q.file_failed(key, "E_BLOB_OPEN", window, cx),
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn file_failed(
        &mut self,
        key: FileKey,
        code: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.held(key.0).and_then(find::channel_here).is_some();
        let words = find::file_failure(code, here);
        self.kept.files.insert(key, FileState::Failed(words));
        announce(words, window, cx);
        cx.notify();
    }

    fn view(
        &mut self,
        key: FileKey,
        image: Arc<Image>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.file(key) else {
            return;
        };
        let viewer = Viewer {
            key,
            name: shown_name(&file),
            size: file.size,
            image,
            panel: cx.focus_handle(),
            close: cx.focus_handle().tab_stop(true),
        };
        window.focus(&viewer.close, cx);
        self.kept.viewer = Some(viewer);
    }

    /// Lets go of the picture on show; the keyboard goes back to the report.
    pub(super) fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(viewer) = self.kept.viewer.take() {
            ui::release_pictures(vec![viewer.image], cx);
            window.focus(&self.reading, cx);
            cx.notify();
        }
    }

    /// Saves the picture on show where the person says.
    fn save_viewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = &self.kept.viewer else {
            return;
        };
        let (key, image) = (viewer.key, viewer.image.clone());
        let path = cx.prompt_for_new_path(&home(), Some(&viewer.name));
        let run = self.run;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            let _ = this.update_in(cx, |q, window, cx| {
                // The message or the file may have been removed while the dialog asked.
                let live = q.run == run && q.file_shows(key);
                if live && Attachments::save(&path, image.bytes()).is_err() {
                    q.file_failed(key, "E_SAVE", window, cx);
                }
            });
        })
        .detach();
    }

    /// The opened picture over the settings.
    pub(super) fn viewer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = self.kept.viewer.as_ref()?;
        let label = tf(
            "shell.lightbox.label",
            &[("name", &v.name), ("size", &ui::format_size(v.size))],
        );
        let props = LightboxProps {
            label: label.clone().into(),
            image: Some(v.image.clone()),
            save_label: t("shell.lightbox.save").into(),
            on_save: std::rc::Rc::new(cx.listener(|q, _, window, cx| q.save_viewed(window, cx))),
            more: None,
            close_label: t("shell.lightbox.close").into(),
            on_close: std::rc::Rc::new(cx.listener(|q, _, window, cx| q.close_viewer(window, cx))),
            close_focus: v.close.clone(),
            previous: None,
            next: None,
        };
        let (next, previous) = (v.panel.clone(), v.panel.clone());
        let size = window.viewport_size();
        let over = div()
            .id("host-report-viewer")
            .modal_dialog(label)
            .track_focus(&v.panel)
            .key_context(OVERLAY_CONTEXT)
            .relative()
            .w(size.width)
            .h(size.height)
            .on_action(move |_: &TrapNext, window, cx| trap_tab(&next, true, window, cx))
            .on_action(move |_: &TrapPrevious, window, cx| trap_tab(&previous, false, window, cx))
            .on_key_down(cx.listener(|q, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    q.close_viewer(window, cx);
                }
            }))
            .child(lightbox(props, cx));
        Some(
            deferred(anchored().position(gpui::Point::default()).child(over))
                .with_priority(VIEWER_LAYER)
                .into_any_element(),
        )
    }
}

fn home() -> PathBuf {
    ui::dirs_home()
}
