//! Link previews in the app (spec § 5): which links of a draft may get a card, the draft card above the composer's box,
//! and the card under a message.
//!
//! The sender's app makes the card (`dilla_client::features::preview`); a receiver draws it from the message alone and
//! never fetches anything: nothing here reaches [`PreviewSource::want`] except the composer's own draft. A card that
//! arrives is not trusted. It shows only while its address is still a bare link of the shown body outside spoilers; its
//! picture is drawn only if its bytes are a JPEG or a WebP; its title and description are cleaned and cut again (a sender
//! can put anything into the envelope).
//!
//! Nothing here logs: no address, host, title, description or picture reaches a log line.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::attachments::is_thumbnail_bytes;
use dilla_client::features::preview::{LinkPreview, MAX_DESCRIPTION, MAX_TITLE, MAX_URL, host};
use dilla_desktop_ui::components::attachments::OnClick;
use dilla_desktop_ui::components::attachments::link_card::{LinkCard, height, link_card};
use gpui::{
    AnyElement, App, Context, Image, ImageFormat, IntoElement, ParentElement, Pixels, SharedString,
    Styled, Task, WeakEntity, Window, div, px,
};
use sha2::Digest;
use tokio::sync::watch;

use super::markdown::{self, Parsed};
use crate::strings::{t, tf};

/// How long the draft holds still before its links are asked for (a paste asks at once).
pub const SETTLE: Duration = Duration::from_millis(600);
/// The most cards one message carries.
pub const MAX_CARDS: usize = 2;
/// The gap between two cards, px.
const CARD_GAP: f32 = 6.0;

/// What the composer asks for a card: a client's [`dilla_client::features::preview::Previews`], or a test's own.
pub trait PreviewSource {
    /// Whether this device makes previews (Settings › Privacy).
    fn enabled(&self) -> bool;
    fn set_enabled(&self, on: bool);
    /// The instance's host name: a link to it gets no card.
    fn own_host(&self) -> String;
    /// `None` while fetched, then `Some(Some(card))`, or `Some(None)` when there is no card.
    fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>>;
}

struct ClientSource(Rc<Client>);

impl PreviewSource for ClientSource {
    fn enabled(&self) -> bool {
        self.0.previews().enabled()
    }
    fn set_enabled(&self, on: bool) {
        self.0.previews().set_enabled(on);
    }
    fn own_host(&self) -> String {
        self.0
            .instance()
            .server
            .host_str()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
    fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>> {
        self.0.previews().want(url)
    }
}

thread_local! {
    /// A test's source, in place of the client's.
    static TEST_SOURCE: RefCell<Option<Rc<dyn PreviewSource>>> = const { RefCell::new(None) };
    /// The previews the composer made ready at its last send, by window, for the shell's send to take.
    static SENT: RefCell<HashMap<gpui::WindowId, Vec<LinkPreview>>> = RefCell::new(HashMap::new());
    /// The pictures drawn so far, by a hash of their bytes (a card's picture is decoded once, not per frame; one
    /// message's picture is never another's, whatever its address or length).
    static PICTURES: RefCell<Pictures> = RefCell::new(Pictures::default());
    /// How many pictures were hashed (tests: a message's picture is hashed once).
    #[cfg(test)]
    static HASHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The most card pictures kept decoded. GPUI keeps a decoded picture (and its texture) until it is told to let go, so a
/// picture pushed out of here is handed back to it ([`release_pictures`]).
const MAX_PICTURES: usize = 64;
/// The most messages whose picture's hash is remembered.
const MAX_MEMO: usize = 1024;

/// A message's card by the row's key and the card's address: the hash its picture's bytes had when they were checked and
/// decoded. The memo only says where to look: it answers for a frame's bytes only when the decoded picture's own bytes
/// are equal to them ([`picture_in`]), so it never stands in for a check of other bytes.
type MemoKey = (String, String);

#[derive(Default)]
struct Pictures {
    /// The decoded pictures, by the hash of their bytes.
    images: HashMap<[u8; 32], Arc<Image>>,
    /// Their hashes, least recently drawn first.
    order: std::collections::VecDeque<[u8; 32]>,
    memo: HashMap<MemoKey, [u8; 32]>,
    /// Pictures pushed out, for GPUI to let go of at the next draw of cards.
    released: Vec<Arc<Image>>,
}

impl Pictures {
    fn get(&mut self, key: &[u8; 32]) -> Option<Arc<Image>> {
        let hit = self.images.get(key).cloned()?;
        if let Some(at) = self.order.iter().position(|k| k == key) {
            self.order.remove(at);
        }
        self.order.push_back(*key);
        Some(hit)
    }

    fn insert(&mut self, key: [u8; 32], image: Arc<Image>) {
        self.images.insert(key, image);
        self.order.push_back(key);
        while self.order.len() > MAX_PICTURES {
            if let Some(old) = self.order.pop_front().and_then(|k| self.images.remove(&k)) {
                self.released.push(old);
            }
        }
    }

    /// Everything goes (a release): the pictures are let go of at the next draw of cards.
    fn clear(&mut self) {
        self.released.extend(self.images.drain().map(|(_, i)| i));
        self.order.clear();
        self.memo.clear();
    }
}

/// Lets GPUI go of the card pictures pushed out of the cache: its decode leaves its asset cache and its texture goes to
/// the sweep that frees it once nothing draws it.
pub fn release_pictures(window: &mut Window, cx: &mut App) {
    let released = PICTURES.with(|c| std::mem::take(&mut c.borrow_mut().released));
    if released.is_empty() {
        return;
    }
    for image in released {
        if let Some(render) = image.clone().get_render_image(window, cx) {
            dilla_desktop_ui::components::avatar::bury(render);
        }
        image.remove_asset(cx);
    }
    dilla_desktop_ui::components::avatar::sweep(cx);
}

/// Makes `source` the one every composer and settings page of this thread asks (tests only).
#[doc(hidden)]
pub fn set_test_source(source: Option<Rc<dyn PreviewSource>>) {
    TEST_SOURCE.with(|s| *s.borrow_mut() = source);
}

/// The source of a window with `client` (none for a fixture without a test source).
pub fn source_for(client: Option<&Rc<Client>>) -> Option<Rc<dyn PreviewSource>> {
    TEST_SOURCE
        .with(|s| s.borrow().clone())
        .or_else(|| client.map(|c| Rc::new(ClientSource(c.clone())) as Rc<dyn PreviewSource>))
}

/// Forgets what this module holds of messages: the pictures and any ready previews not yet sent (a release's sweep).
pub fn forget() {
    PICTURES.with(|p| p.borrow_mut().clear());
    SENT.with(|s| s.borrow_mut().clear());
}

/// The first two distinct bare links of `parsed` that get a card: written exactly as `safe_link` gives them back
/// (`href` equals the text), outside code and spoilers, and a link `link_qualifies` for a client of `own_host`. A
/// `[text](address)` link never counts.
pub fn preview_links(parsed: &Parsed, own_host: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (href, text) in markdown::bare_links(parsed) {
        if href != text || out.contains(&href) || !qualifies(&href, own_host) {
            continue;
        }
        out.push(href);
        if out.len() == MAX_CARDS {
            break;
        }
    }
    out
}

fn qualifies(href: &str, own_host: &str) -> bool {
    href.len() <= MAX_URL && url::Url::parse(href).is_ok_and(|u| host::link_qualifies(&u, own_host))
}

/// The previews of `previews` that show under a message whose shown body parsed to `parsed`: those whose address is a
/// bare link of the body outside spoilers (so an edit that removes the link hides the card, and a card cannot point
/// anywhere the body does not), at most [`MAX_CARDS`], each address once.
pub fn shown_previews<'a>(parsed: &Parsed, previews: &'a [LinkPreview]) -> Vec<&'a LinkPreview> {
    let links = markdown::bare_links(parsed);
    let mut shown: Vec<&LinkPreview> = Vec::new();
    for p in previews {
        let there = links
            .iter()
            .any(|(href, text)| href == text && *href == p.url);
        if there && shown.iter().all(|s| s.url != p.url) {
            shown.push(p);
        }
        if shown.len() == MAX_CARDS {
            break;
        }
    }
    shown
}

/// Whether the card's picture may be drawn: only a JPEG or a WebP, whatever the sender claims.
pub fn drawn_image(p: &LinkPreview) -> Option<&[u8]> {
    p.image.as_deref().filter(|b| is_thumbnail_bytes(b))
}

/// Characters that never belong in a card's text: bidi controls, zero-width characters, the soft hyphen, the BOM and the
/// Mongolian vowel separator (any other control character is caught by `is_control`).
fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

/// `text` as a card shows it: line breaks and tabs become spaces, controls and the hidden characters go, runs of white
/// space collapse, and the result is cut at a character boundary to `max` bytes. The sender's app cleaned it once; a
/// malicious sender did not.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max));
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || matches!(c, '\n' | '\r' | '\t') {
            gap = !out.is_empty();
            continue;
        }
        if c.is_control() || hidden(c) {
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    let mut end = out.len().min(max);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out
}

/// The longest side a sent preview's picture has: the sender's app fits it into 256 x 256, first frame only (spec § 5).
pub const PICTURE_SIDE: u32 = 256;

/// Whether a received picture may be decoded at all: its headers say it fits the decode budget, neither side is over
/// [`PICTURE_SIDE`] and it is a single frame (no animated WebP), whatever the sender claims. Never decode-and-see.
fn within_budget(bytes: &[u8]) -> bool {
    use dilla_client::features::attachments::{fits_decode_budget, header_info};
    fits_decode_budget(bytes)
        && header_info(bytes).is_some_and(|(w, h, frames)| {
            frames == 1 && (1..=PICTURE_SIDE).contains(&w) && (1..=PICTURE_SIDE).contains(&h)
        })
}

/// The picture of a card, decoded once.
fn picture(p: &LinkPreview) -> Option<Arc<Image>> {
    picture_in(p, None)
}

/// [`picture`] of a card of the message of row `row`: a frame that draws the same bytes as the last one neither hashes
/// them nor reads their headers again. The memo's picture is used only when its own bytes equal this frame's (those
/// bytes passed [`within_budget`] before they were decoded); anything else is checked, hashed and looked up afresh.
fn picture_in(p: &LinkPreview, row: Option<&str>) -> Option<Arc<Image>> {
    let bytes = drawn_image(p)?;
    let memo: Option<MemoKey> = row.map(|row| (row.to_owned(), p.url.clone()));
    let remembered = memo.as_ref().and_then(|m| {
        PICTURES.with(|c| {
            let mut c = c.borrow_mut();
            let key = *c.memo.get(m)?;
            c.get(&key).filter(|image| image.bytes() == bytes)
        })
    });
    if remembered.is_some() {
        return remembered;
    }
    if !within_budget(bytes) {
        return None;
    }
    #[cfg(test)]
    HASHED.with(|n| n.set(n.get() + 1));
    let key = <[u8; 32]>::from(sha2::Sha256::digest(bytes));
    if let Some(m) = memo {
        PICTURES.with(|c| {
            let mut c = c.borrow_mut();
            if c.memo.len() >= MAX_MEMO {
                c.memo.clear();
            }
            c.memo.insert(m, key);
        });
    }
    if let Some(hit) = PICTURES.with(|c| c.borrow_mut().get(&key)) {
        return Some(hit);
    }
    let format = if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else {
        ImageFormat::Webp
    };
    let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
    PICTURES.with(|c| c.borrow_mut().insert(key, image.clone()));
    Some(image)
}

/// What a card shows and says: the cleaned text, the host and the name a screen reader gets.
struct Face {
    host: String,
    title: String,
    description: String,
    name: String,
}

fn face(p: &LinkPreview) -> Face {
    let title = clean(&p.title, MAX_TITLE);
    let description = clean(&p.description, MAX_DESCRIPTION);
    let host = markdown::link_host(&p.url).unwrap_or_default();
    let name = tf(
        "previews.cardName",
        &[("title", title.as_str()), ("host", host.as_str())],
    );
    Face {
        host,
        title,
        description,
        name,
    }
}

fn open_click(url: String) -> OnClick {
    Rc::new(move |_, _, cx: &mut App| {
        super::links::open(&url, cx);
    })
}

/// Where a card stands.
enum CardOf<'a> {
    /// Under a message: its row's key and row-scoped focus stop (the picture's hash is remembered for the message), and
    /// the right-click's answer.
    Row {
        key: &'a str,
        focus: gpui::FocusHandle,
        tab: bool,
        menu: dilla_desktop_ui::components::attachments::link_card::OnMenu,
    },
    /// Above the composer: its link's stop, its remove button and the width of the column it is in.
    Draft {
        link: gpui::FocusHandle,
        dismiss: (gpui::FocusHandle, OnClick),
        column: Option<Pixels>,
    },
}

/// One card of `p`: it opens the address through `safe_link` at once.
fn card_in(id: String, p: &LinkPreview, of: CardOf) -> (AnyElement, f32) {
    let f = face(p);
    let (key, focus, menu, dismiss, column) = match of {
        CardOf::Row {
            key,
            focus,
            tab,
            menu,
        } => (Some(key), (focus, tab), Some(menu), None, None),
        CardOf::Draft {
            link,
            dismiss,
            column,
        } => (None, (link, true), None, Some(dismiss), column),
    };
    link_card(LinkCard {
        id: id.into(),
        name: f.name.into(),
        host: f.host.into(),
        title: f.title.into(),
        description: f.description.into(),
        image: picture_in(p, key),
        on_open: open_click(p.url.clone()),
        on_menu: menu,
        on_dismiss: dismiss
            .map(|(handle, d)| (SharedString::from(t("previews.dismiss")), handle, d)),
        column,
        focus: Some(focus),
    })
}

/// The cards stacked, and their height.
fn stack(cards: Vec<(AnyElement, f32)>) -> Option<(AnyElement, f32)> {
    if cards.is_empty() {
        return None;
    }
    let total = cards.iter().map(|c| c.1).sum::<f32>() + CARD_GAP * (cards.len() - 1) as f32;
    let el = div()
        .flex()
        .flex_col()
        .gap(px(CARD_GAP))
        .children(cards.into_iter().map(|c| c.0))
        .into_any_element();
    Some((el, total))
}

/// The cards under a message: those of its previews that still show ([`shown_previews`]), and their height. Drawing
/// asks nothing of the network: a receiver never fetches.
pub fn message_cards(
    item: &dilla_client::state::TimelineItem,
    window: &mut Window,
    cx: &mut App,
) -> Option<(AnyElement, f32)> {
    release_pictures(window, cx);
    if item.previews.is_empty() {
        return None;
    }
    let parsed = markdown::parse_cached(&item.body);
    let shown = shown_previews(&parsed, &item.previews);
    // Each card's focus handle is the row's, kept by the log's link state; a card is a tab stop only while the focus is
    // in its row, as the body's links are (final fixes D9).
    let ui = super::ui::handle(window, cx);
    let (handles, tab) = match &ui {
        Some(ui) => {
            let handles = ui.update(cx, |u, cx| u.links.row_previews(&item.key, shown.len(), cx));
            let tab = ui
                .read(cx)
                .row_focus
                .get(&item.key)
                .is_some_and(|h| h.contains_focused(window, cx));
            (handles, tab)
        }
        None => ((0..shown.len()).map(|_| cx.focus_handle()).collect(), true),
    };
    let cards = shown
        .into_iter()
        .zip(handles)
        .enumerate()
        .map(|(i, (p, handle))| {
            // The log's state is found when the menu is asked for: the first frame of a log is drawn before it has one.
            let (row, url) = (item.key.clone(), p.url.clone());
            let menu: dilla_desktop_ui::components::attachments::link_card::OnMenu = Rc::new(
                move |at: gpui::Point<gpui::Pixels>,
                      keyboard: bool,
                      window: &mut Window,
                      cx: &mut App| {
                    if let Some(ui) = super::ui::handle(window, cx) {
                        let back = keyboard.then_some(i);
                        super::links::show_card_menu(&ui, &row, &url, at, back, cx);
                    }
                },
            );
            card_in(
                format!("link-preview-{}-{i}", item.key),
                p,
                CardOf::Row {
                    key: &item.key,
                    focus: handle,
                    tab,
                    menu,
                },
            )
        })
        .collect();
    stack(cards)
}

/// A card's height in a message (for tests and layout): the cleaned text's lines and its picture.
pub fn card_height(p: &LinkPreview) -> f32 {
    let f = face(p);
    height(&f.title, &f.description, picture(p).is_some())
}

// ---- the draft ------------------------------------------------------------------------------------------------------

struct Wanted {
    url: String,
    /// A number of its own, for the card's id: by position, the next card would take a removed one's id, and a reader
    /// would not be told that the focus moved.
    n: u64,
    /// The focus of its card's link.
    link: gpui::FocusHandle,
    /// The focus of its card's remove button.
    dismiss: gpui::FocusHandle,
    rx: watch::Receiver<Option<Option<LinkPreview>>>,
    /// Redraws the composer when the card is ready.
    _watch: Task<()>,
}

/// The composer's links: those of the draft that may get a card, their answers, and the ones the person dropped.
#[derive(Default)]
pub struct DraftPreviews {
    wanted: Vec<Wanted>,
    dropped: HashSet<String>,
    /// How many links were asked for: the next one's number.
    made: u64,
    settle: Option<Task<()>>,
    /// The draft as last seen, for telling a paste (a whole link arriving at once) from typing.
    seen: String,
}

impl DraftPreviews {
    /// Whether the draft changed to `draft` by a paste. Nothing exposes the paste itself, so a paste is a change that
    /// adds more than one character and brings a whole bare link that was not in the draft before; typing, a mention or
    /// shortcode completion and a reloaded draft ([`Self::sync`]) wait for [`SETTLE`].
    pub fn is_paste(&mut self, draft: &str) -> bool {
        let grew = draft.chars().count() > self.seen.chars().count() + 1;
        let new_link = grew && {
            let before: Vec<String> = markdown::bare_links(&markdown::parse_cached(&self.seen))
                .into_iter()
                .map(|l| l.0)
                .collect();
            markdown::bare_links(&markdown::parse_cached(draft))
                .into_iter()
                .any(|(href, _)| !before.contains(&href))
        };
        self.seen = draft.to_owned();
        new_link
    }

    /// The draft was set from outside (a channel's stored draft, a reopened command): it is the new baseline, not a paste.
    pub fn sync(&mut self, draft: &str) {
        self.seen = draft.to_owned();
    }

    /// Holds `settle` as the pending ask; a newer one replaces (and cancels) it.
    pub fn settle_with(&mut self, settle: Option<Task<()>>) {
        self.settle = settle;
    }

    /// Reads `draft`'s links and asks for the new ones; those no longer in the draft are forgotten, and so is a drop of
    /// a link that went (the same link written again is asked for again).
    pub fn analyse<T: 'static>(
        &mut self,
        draft: &str,
        source: Option<Rc<dyn PreviewSource>>,
        this: WeakEntity<T>,
        cx: &mut Context<T>,
    ) {
        let Some(source) = source.filter(|s| s.enabled()) else {
            self.wanted.clear();
            self.dropped.clear();
            return;
        };
        let links = preview_links(&markdown::parse_cached(draft), &source.own_host());
        self.wanted.retain(|w| links.contains(&w.url));
        self.dropped.retain(|u| links.contains(u));
        for url in links {
            if self.wanted.iter().any(|w| w.url == url) {
                continue;
            }
            let rx = source.want(url.clone());
            let mut watching = rx.clone();
            let this = this.clone();
            let task = cx.spawn(async move |_, cx| {
                while watching.borrow().is_none() {
                    if watching.changed().await.is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            self.wanted.push(Wanted {
                url,
                n: self.made,
                link: cx.focus_handle(),
                dismiss: cx.focus_handle(),
                rx,
                _watch: task,
            });
            self.made += 1;
        }
    }

    /// The cards that are ready and not dropped.
    pub fn ready(&self) -> Vec<LinkPreview> {
        self.wanted
            .iter()
            .filter(|w| !self.dropped.contains(&w.url))
            .filter_map(|w| w.rx.borrow().clone().flatten())
            .collect()
    }

    /// The ready previews to send with `posted` (the text as it goes out): only those whose link is still a bare link of
    /// it. Send never waits for a card that is not ready.
    pub fn for_send(&self, posted: &str, own_host: &str) -> Vec<LinkPreview> {
        let links = preview_links(&markdown::parse_cached(posted), own_host);
        self.ready()
            .into_iter()
            .filter(|p| links.contains(&p.url))
            .collect()
    }

    /// The links whose card shows, in their order.
    fn showing(&self) -> impl Iterator<Item = &Wanted> {
        self.wanted
            .iter()
            .filter(|w| !self.dropped.contains(&w.url) && matches!(*w.rx.borrow(), Some(Some(_))))
    }

    /// Whether the keyboard is in `url`'s card: on its link or its remove button.
    pub fn card_focused(&self, url: &str, window: &Window) -> bool {
        self.showing()
            .any(|w| w.url == url && (w.link.is_focused(window) || w.dismiss.is_focused(window)))
    }

    /// Drops one link's card until the draft changes that link. Returns the remove button of the card that takes its
    /// place, if any.
    pub fn drop_card(&mut self, url: &str) -> Option<gpui::FocusHandle> {
        let at = self.showing().position(|w| w.url == url);
        self.dropped.insert(url.to_owned());
        self.showing().nth(at?).map(|w| w.dismiss.clone())
    }

    /// Everything goes (the draft was sent or the channel changed).
    pub fn clear(&mut self) {
        self.wanted.clear();
        self.dropped.clear();
        self.settle = None;
        self.seen.clear();
    }

    /// The draft cards above the box, each with its remove button, and their height. `dismiss(url)` is what a ×
    /// does; `column` is the width they are drawn in, once known.
    pub fn cards(
        &self,
        enabled: bool,
        column: Option<Pixels>,
        dismiss: &dyn Fn(String) -> OnClick,
    ) -> Option<AnyElement> {
        if !enabled {
            return None;
        }
        let cards: Vec<(AnyElement, f32)> = self
            .showing()
            .filter_map(|w| Some((w, w.rx.borrow().clone().flatten()?)))
            .map(|(w, p)| {
                card_in(
                    format!("draft-preview-{}", w.n),
                    &p,
                    CardOf::Draft {
                        link: w.link.clone(),
                        dismiss: (w.dismiss.clone(), dismiss(w.url.clone())),
                        column,
                    },
                )
            })
            .collect();
        stack(cards).map(|(el, _)| el)
    }
}

/// The composer made `previews` ready for the send that follows; the shell's send takes them ([`take_sent`]).
pub fn stash_sent(window: gpui::WindowId, previews: Vec<LinkPreview>) {
    SENT.with(|s| {
        s.borrow_mut().insert(window, previews);
    });
}

/// The previews [`stash_sent`] left for `window`'s send (none when there were none).
pub fn take_sent(window: gpui::WindowId) -> Vec<LinkPreview> {
    SENT.with(|s| s.borrow_mut().remove(&window))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(url: &str) -> LinkPreview {
        LinkPreview {
            url: url.into(),
            title: "A title".into(),
            description: "About it".into(),
            image: None,
        }
    }

    fn shown(body: &str, previews: &[LinkPreview]) -> Vec<String> {
        shown_previews(&markdown::parse(body), previews)
            .iter()
            .map(|p| p.url.clone())
            .collect()
    }

    #[test]
    fn a_card_shows_only_for_a_bare_link_in_the_shown_body() {
        let url = "https://a.example.com/x";
        let one = [card(url)];
        assert_eq!(shown(&format!("see {url}"), &one), vec![url]);
        assert!(
            shown("see https://b.example.com/y", &one).is_empty(),
            "a url not in the body"
        );
        assert!(
            shown(&format!("[x]({url})"), &one).is_empty(),
            "a named link is no bare link"
        );
        assert!(
            shown(&format!("||{url}||"), &one).is_empty(),
            "a spoiler hides the card"
        );
        assert!(
            shown("an edit without the link", &one).is_empty(),
            "an edited body without the link"
        );
        assert!(shown(&format!("`{url}`"), &one).is_empty(), "code");
        // A GIF is not drawn; the card still shows, without its picture.
        let mut gif = card(url);
        gif.image = Some(b"GIF89a".to_vec());
        assert_eq!(
            shown(&format!("see {url}"), std::slice::from_ref(&gif)),
            vec![url]
        );
        assert!(drawn_image(&gif).is_none());
        gif.image = Some(vec![0xff, 0xd8, 0xff, 0xe0]);
        assert!(drawn_image(&gif).is_some());
        gif.image = Some(b"RIFF\0\0\0\0WEBPVP8 ".to_vec());
        assert!(drawn_image(&gif).is_some());
    }

    #[test]
    fn a_card_shows_each_address_once_and_at_most_two() {
        let (a, b, c) = (
            "https://a.example.com/",
            "https://b.example.com/",
            "https://c.example.com/",
        );
        let all = [card(a), card(a), card(b), card(c)];
        assert_eq!(shown(&format!("{a} {b} {c}"), &all), vec![a, b]);
    }

    #[test]
    fn preview_links_takes_two_distinct_https_outside_code_and_spoilers() {
        let parsed = markdown::parse(
            "http://plain.example.com/ `https://code.example.com/` ||https://hidden.example.com/|| \
             [n](https://named.example.com/) https://one.example.com/p https://one.example.com/p \
             https://two.example.com/q https://three.example.com/r\n```\nhttps://fence.example.com/\n```",
        );
        assert_eq!(
            preview_links(&parsed, "dilla.example.org"),
            vec!["https://one.example.com/p", "https://two.example.com/q"]
        );
        // The instance's own host, an address with a port and a bare IP get no card.
        let parsed = markdown::parse(
            "https://dilla.example.org/x https://a.example.com:8443/ https://10.0.0.1/ https://ok.example.com/z",
        );
        assert_eq!(
            preview_links(&parsed, "dilla.example.org"),
            vec!["https://ok.example.com/z"]
        );
    }

    #[test]
    fn a_malicious_title_is_cleaned_and_cut_on_receive() {
        let dirty = "ev\u{202E}il\u{200B} \u{0007}ti\ttle\n\n  here\u{FEFF}";
        assert_eq!(clean(dirty, 256), "evil ti tle here");
        let long = "é".repeat(400);
        let cut = clean(&long, 256);
        assert!(cut.len() <= 256 && cut.chars().all(|c| c == 'é'));
        assert_eq!(clean("\u{200B}\u{202E}", 10), "");
    }

    /// A real `side` x `side` JPEG of one grey `level`.
    fn jpeg(side: u32, level: u8) -> Vec<u8> {
        let img = image::GrayImage::from_pixel(side, side, image::Luma([level]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&img)
            .expect("encodes");
        out
    }

    /// `jpeg` with its frame header rewritten to claim `w` x `h`.
    fn jpeg_claiming(w: u16, h: u16) -> Vec<u8> {
        let mut b = jpeg(8, 100);
        let sof = b
            .windows(2)
            .position(|m| m == [0xff, 0xc0])
            .expect("a baseline frame header");
        b[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
        b[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
        b
    }

    #[gpui::test]
    fn a_picture_claiming_huge_dimensions_is_not_drawn_and_the_card_still_is(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut p = card("https://a.example.com/x");
        p.image = Some(jpeg(8, 100));
        assert!(picture(&p).is_some(), "a small picture is drawn");
        p.image = Some(jpeg_claiming(20_000, 20_000));
        assert!(picture(&p).is_none(), "refused before any decode");
        assert!(card_height(&p) > 0.0, "the card still lays out");
        let of = cx.update(|cx| CardOf::Draft {
            link: cx.focus_handle(),
            dismiss: (cx.focus_handle(), Rc::new(|_, _, _| {})),
            column: None,
        });
        let (el, h) = card_in("c".into(), &p, of);
        drop(el);
        assert!(h > 0.0);
    }

    /// Final fixes D10: GPUI keeps every picture it decoded until told to let go, so the card pictures are a bounded cache;
    /// one pushed out of it leaves GPUI's cache (and its texture is handed to the sweep) at the next draw of cards.
    #[gpui::test]
    fn a_card_picture_pushed_out_lets_go_of_its_decode(cx: &mut gpui::TestAppContext) {
        forget();
        let window = cx.add_empty_window();
        let mut p = card("https://a.example.com/x");
        p.image = Some(jpeg(4, 1));
        let first = picture(&p).expect("drawn");
        window.update(|window, cx| {
            first.clone().get_render_image(window, cx);
        });
        window.run_until_parked();
        window.update(|window, cx| {
            assert!(
                first.clone().get_render_image(window, cx).is_some(),
                "decoded"
            );
            assert!(first.is_asset_cached(cx));
            for n in 0..MAX_PICTURES {
                p.image = Some(jpeg(5 + n as u32, 2));
                assert!(picture(&p).is_some());
            }
            release_pictures(window, cx);
            assert!(
                !first.is_asset_cached(cx),
                "GPUI let go of the first decode"
            );
            assert_eq!(PICTURES.with(|c| c.borrow().images.len()), MAX_PICTURES);
        });
        forget();
    }

    /// Final fixes D10: a message's card picture is hashed and its headers read once, not on every frame.
    #[test]
    fn a_message_s_picture_is_hashed_once() {
        forget();
        let mut p = card("https://a.example.com/x");
        p.image = Some(jpeg(8, 3));
        let before = HASHED.with(std::cell::Cell::get);
        for _ in 0..5 {
            assert!(picture_in(&p, Some("m1")).is_some());
        }
        assert_eq!(HASHED.with(std::cell::Cell::get), before + 1, "hashed once");
        p.image = Some(jpeg_claiming(20_000, 20_000));
        for _ in 0..3 {
            assert!(picture_in(&p, Some("m2")).is_none());
        }
        assert_eq!(
            HASHED.with(std::cell::Cell::get),
            before + 1,
            "a refused one is never hashed"
        );
        forget();
    }

    /// Security review of D10: the memo never answers for other bytes. Two pictures of one row and address, of the same
    /// length and the same ends, get their own pictures; bytes over the budget never decode through a memo hit.
    #[test]
    fn the_memo_never_answers_for_other_bytes() {
        forget();
        let mut p = card("https://a.example.com/x");
        let one = jpeg(8, 10);
        let mut two = one.clone();
        // Same length, same first and last eight bytes: one byte in the middle differs.
        let mid = two.len() / 2;
        two[mid] ^= 0x01;
        assert_eq!(
            (one.len(), &one[..8], &one[one.len() - 8..]),
            (two.len(), &two[..8], &two[two.len() - 8..])
        );
        p.image = Some(one.clone());
        let first = picture_in(&p, Some("m1")).expect("drawn");
        assert_eq!(first.bytes(), &one[..]);
        p.image = Some(two.clone());
        let second = picture_in(&p, Some("m1")).expect("drawn");
        assert_eq!(
            second.bytes(),
            &two[..],
            "the edited picture, not the remembered one"
        );
        assert!(!Arc::ptr_eq(&first, &second));
        // Bytes over the budget behind the same row and address: refused, whatever was remembered.
        p.image = Some(one);
        assert!(picture_in(&p, Some("m1")).is_some());
        p.image = Some(jpeg_claiming(20_000, 20_000));
        assert!(
            picture_in(&p, Some("m1")).is_none(),
            "never decoded through the memo"
        );
        forget();
    }

    #[test]
    fn a_received_picture_is_a_single_frame_of_at_most_256_a_side() {
        let mut p = card("https://a.example.com/x");
        p.image = Some(jpeg(256, 100));
        assert!(picture(&p).is_some(), "256 x 256 is drawn");
        p.image = Some(jpeg(257, 100));
        assert!(picture(&p).is_none(), "257 is over");
        p.image = Some(jpeg_claiming(1024, 1024));
        assert!(picture(&p).is_none(), "1024 x 1024 is refused");
        p.image = Some(animated_webp());
        assert!(picture(&p).is_none(), "an animated WebP is refused");
    }

    /// A 16 x 16 WebP container with the animation flag and two frames (headers only: it is refused before any decode).
    fn animated_webp() -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        body.extend(b"VP8X");
        body.extend(10u32.to_le_bytes());
        body.extend([0x02, 0, 0, 0, 15, 0, 0, 15, 0, 0]);
        body.extend(b"ANIM");
        body.extend(6u32.to_le_bytes());
        body.extend([0u8; 6]);
        for _ in 0..2 {
            body.extend(b"ANMF");
            body.extend(16u32.to_le_bytes());
            body.extend([0u8; 16]);
        }
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn a_new_whole_link_is_a_paste_and_typing_is_not() {
        let mut d = DraftPreviews::default();
        assert!(!d.is_paste("h"));
        assert!(!d.is_paste("hi "));
        // Characters added one at a time are typing, a link among them or not.
        assert!(!d.is_paste("hi https://a.example.com/x"[..4].trim_end()));
        assert!(
            d.is_paste("hi https://a.example.com/x"),
            "a whole link at once"
        );
        // A longer insert with no new link (a completion, a sentence) waits.
        assert!(!d.is_paste("hi https://a.example.com/x and some more words"));
        // A reloaded draft is the baseline, not a paste.
        d.sync("");
        d.sync("see https://b.example.com/y");
        assert!(!d.is_paste("see https://b.example.com/y!"));
    }

    #[test]
    fn the_same_address_and_length_with_other_bytes_is_another_picture() {
        let (a, b) = (jpeg(8, 100), jpeg(8, 101));
        assert_eq!(a.len(), b.len(), "the same length");
        assert_ne!(a, b);
        let (mut pa, mut pb) = (
            card("https://a.example.com/x"),
            card("https://a.example.com/x"),
        );
        pa.image = Some(a);
        pb.image = Some(b);
        let (ia, ib) = (picture(&pa).expect("a"), picture(&pb).expect("b"));
        assert!(
            !Arc::ptr_eq(&ia, &ib),
            "no cache hit across different bytes"
        );
        assert!(
            Arc::ptr_eq(&ia, &picture(&pa).expect("a again")),
            "the same bytes are decoded once"
        );
    }

    #[test]
    fn the_cards_text_in_the_face_is_clean() {
        let mut p = card("https://a.example.com/x");
        p.title = "t\u{202E}itle".into();
        let f = face(&p);
        assert_eq!(f.title, "title");
        assert_eq!(f.host, "a.example.com");
        assert_eq!(f.name, "Link preview: title, a.example.com");
    }
}
