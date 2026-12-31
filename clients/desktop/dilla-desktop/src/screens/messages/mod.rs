//! Area **messages** (Task 9): message row extras' host, markdown, code blocks, mentions, edit and delete, pins, the
//! composer's own parts.
//!
//! Every file under `screens/messages/` is Task 9's. The hooks below are where `crate::slots` draws this area inside
//! another area's view.

pub mod actions;
pub(crate) mod anew;
pub mod body;
pub mod cache;
pub mod composing;
pub mod dialogs;
pub mod editor;
pub mod highlight;
pub mod keys;
pub mod links;
pub mod log_said;
pub mod markdown;
pub mod mentions;
pub mod previews;
pub mod removal;
pub mod report;
pub mod row_menu;
pub mod selection;
pub mod send_state;
pub mod shortcodes;
pub mod slow;
pub mod spoilers;
pub mod toolbar;
pub mod typing;
pub mod ui;

use crate::slots::MessageAction;
use dilla_client::state::TimelineItem;
use gpui::{AnyElement, App, IntoElement, ParentElement, Window};

pub use ui::open_pins;

/// Forgets the parse, height and code memos (final review sweep), each window's row memo and the logs' author books
/// (desktop polish 1, Task 2). They hold no client; but their keys and values are decrypted message text and member
/// names, which a release (Forget, sign-out) must not leave behind in the process. They fill again as the log draws.
pub fn forget_memos() {
    ui::forget_row_memos();
    crate::screens::timeline::forget_books();
    markdown::forget_cached();
    body::forget_cached();
    highlight::forget_cached();
    previews::forget();
}

/// Where gpui-component's textarea draws its first glyph inside its own box: 10px right of and 8px below the box's
/// corner. A field that CSS pads by its own amount moves the textarea back by this much, so the text lands where the
/// CSS puts it (the placeholder, drawn by the field, already does).
pub const TEXTAREA_PAD_X: f32 = 10.0;
pub const TEXTAREA_PAD_Y: f32 = 8.0;
/// How much wider than the text it wraps the textarea's box is: its own padding on both sides and the `RIGHT_MARGIN`
/// (10px) gpui-base keeps at the end of each wrapped line (`input/base/element.rs`: wrap width = the text box less 10px).
/// A field that knows its text width gives the textarea that width plus this, so it wraps where the CSS field does.
pub const TEXTAREA_WRAP_EXTRA: f32 = 2.0 * TEXTAREA_PAD_X + 10.0;

/// `child` (a textarea) shifted back by the component's own padding.
pub fn textarea_origin(child: impl gpui::IntoElement) -> gpui::Div {
    use gpui::{ParentElement, Styled};
    gpui::div()
        .relative()
        .left(gpui::px(-TEXTAREA_PAD_X))
        .top(gpui::px(-TEXTAREA_PAD_Y))
        .child(child)
}

/// The colour and weight of a run of text.
pub type RunStyle = (gpui::Hsla, gpui::FontWeight);

/// `words` wrapped at `width` in `plain`, the characters of `strong` in `strong_style`: one paragraph.
pub fn bold_paragraph(
    words: &str,
    strong: std::ops::Range<usize>,
    plain: RunStyle,
    strong_style: RunStyle,
    line_height: f32,
    width: f32,
) -> gpui::AnyElement {
    use dilla_desktop_ui::text::{line, next_group, wrap_ranges};
    use dilla_desktop_ui::tokens::text::UI;
    use gpui::{IntoElement, ParentElement, Styled};
    let chars: Vec<char> = words.chars().collect();
    let group = next_group();
    let lines = wrap_ranges(words, UI, width).into_iter().map(|l| {
        let (from, to) = (
            strong.start.clamp(l.start, l.end),
            strong.end.clamp(l.start, l.end),
        );
        let runs = [
            (l.start..from, plain),
            (from..to, strong_style),
            (to..l.end, plain),
        ];
        let runs = runs.into_iter().filter(|(r, _)| !r.is_empty());
        gpui::div()
            .flex()
            .min_h(gpui::px(line_height))
            .children(runs.map(|(r, (color, weight))| {
                line(chars[r].iter().collect::<String>(), UI, line_height, color)
                    .weight(weight)
                    .group(group)
            }))
    });
    gpui::div()
        .flex()
        .flex_col()
        .children(lines)
        .into_any_element()
}

/// The stylesheet's own lengths. Every length this area draws is written in the CSS it ports (MessageRow.css,
/// Composer.css, CodeBlock.css, MentionList.css, MessageToolbar.css, MessageEditor.css, PinsDialog.css), so it is a named
/// CSS value read from the stylesheet, never a window coordinate measured from a screenshot (R21).
pub mod css {
    use gpui::{Pixels, px};

    /// A length of the web stylesheets, in their px.
    #[must_use]
    pub fn len(css_px: f32) -> Pixels {
        px(css_px)
    }
}

/// A `'static` id for a numbered element (`message-row-3`): the automation interface looks ids up by name, so the few
/// that are numbered are kept once. At most one per row of the open log.
pub fn id_of(prefix: &str, n: usize) -> &'static str {
    interned(format!("{prefix}-{n}"))
}

/// `key`, kept once for the app's life.
pub(crate) fn interned(key: String) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    // App-wide by design (final review sweep): interned automation ids (element names, never a client handle).
    static IDS: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut ids = IDS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ids.entry(key.clone())
        .or_insert_with(|| Box::leak(key.into_boxed_str()))
}

/// An invisible overlay that reports its parent's bounds under `id` in an automation build; nothing otherwise.
#[cfg(feature = "automation")]
pub fn probe(id: &'static str) -> gpui::AnyElement {
    gpui::IntoElement::into_any_element(crate::automation::bounds_probe(id))
}

#[cfg(not(feature = "automation"))]
pub fn probe(_id: &'static str) -> gpui::AnyElement {
    gpui::IntoElement::into_any_element(gpui::div())
}

/// This area's entries in the message toolbar and context menu (`slots::message_actions`), for a reader with the
/// channel's permission `bits` (`None`: not resolved yet).
pub fn message_actions(
    item: &TimelineItem,
    viewer: Option<dilla_client::state::UserId>,
    bits: Option<u64>,
    copyable: bool,
) -> Vec<MessageAction> {
    actions::message_actions(item, viewer, bits, copyable)
}

/// Report, which stands under every area's entries.
pub fn report_action(item: &TimelineItem, ctx: &crate::slots::SlotCx) -> Option<MessageAction> {
    actions::report_action(item, ctx)
}

/// A moderated removal's result that the dialog was closed on before it settled, with its retry (the composer's leading
/// slot, under the log), and that a file of a removed message stays; `None` otherwise.
pub fn moderation_status(
    ctx: &crate::slots::SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let ui = ui::handle(window, cx)?;
    let channel = ctx.channel?;
    let status = removal::status_line(&ui, channel, cx);
    let kept = removal::kept_line(&ui, &ctx.state, channel, cx);
    if status.is_none() && kept.is_none() {
        return None;
    }
    Some(
        gpui::div()
            .children(status)
            .children(kept)
            .into_any_element(),
    )
}

/// The messages removed here whose reasons did not reach the moderation log, over the composer's box; `None` otherwise.
pub fn reasons_box(
    ctx: &crate::slots::SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let ui = ui::handle(window, cx)?;
    removal::reasons_box(&ui, ctx.channel?, window, cx)
}

/// The delete confirmation, the moderated removal and the pins dialog, over the whole window, and the profile card a
/// mention or an author name opened (`members::open_card_for`), and the question a person menu asks (`members::ask`).
/// `slots::overlays` adds them to the shell's other overlays.
pub fn overlays(
    state: &std::sync::Arc<dilla_client::state::AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut out = dialogs::overlays(state, window, cx);
    out.extend(crate::screens::members::floating_card(window, cx));
    out.extend(crate::screens::members::floating_question(window, cx));
    out
}

/// Conversation.tsx's notice over the log (an info `Banner` with its Dismiss): what `window`'s conversation of `channel`
/// says, if anything (a jump to a message not loaded, Task 28 item 11).
pub fn notice(
    channel: Option<dilla_client::state::ChannelId>,
    window: &gpui::Window,
    cx: &gpui::App,
) -> Option<gpui::AnyElement> {
    use dilla_desktop_ui::components::banner::{Banner, BannerTone};
    use gpui::IntoElement as _;
    let handle = ui::handle(window, cx)?;
    let key = handle.read(cx).notice_in(channel?)?;
    Some(
        Banner::new(
            "conversation-notice",
            BannerTone::Info,
            crate::strings::t(key),
        )
        .action(
            crate::strings::t("shell.banner.dismiss"),
            move |_, _, cx| {
                handle.update(cx, |u, cx| u.dismiss_notice(cx));
            },
        )
        .into_any_element(),
    )
}
