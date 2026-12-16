//! The pictures of the custom emoji in message text (wire 10; spec `2026-12-16-emoji-and-link-previews-design.md` § 4), the
//! way [`super::avatars`] holds the pictures of people and servers. The client runtime (`dilla_client::features::emoji`)
//! fetches, opens and decodes them; this module turns a decoded [`Picture`] into what GPUI draws ([`AvatarPicture`]) and
//! keeps the stills within the runtime's own decoded budget.
//!
//! A screen asks [`resolver`] while it parses a body, naming the window it draws in. An emoji of the conversation's server is
//! its catalog entry's `shown` name and, once decoded, its picture; the first ask tells the runtime what the screen wants.
//! One that is not in the catalog, or whose picture is bad, is a [`Fallback`] and reads as `:name:`. Nothing here logs an
//! id, a name or a blob.
//!
//! Each window reads the client its shell draws ([`serve`]); a client's side is dropped with it ([`release`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::avatars::{DECODED_BUDGET, Picture};
use dilla_client::state::{AppState, CommunityId};
use dilla_desktop_ui::components::avatar::{
    Animate, AvatarPicture, picture_to_draw, sweep, track_hover,
};
use dilla_desktop_ui::picture::rounded_picture;
use dilla_desktop_ui::tokens::{color, radius};
use gpui::{
    AnyElement, App, ElementId, Global, ImageSource, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, RenderOnce, StatefulInteractiveElement as _, Styled as _,
    Window, WindowId, div, px,
};

use super::avatars::{Cache, Load, build};
use super::messages::markdown::{EmojiRef, Fallback};
use super::messages::mentions::unhex16;

type Want = Rc<dyn Fn(CommunityId, [u8; 16])>;

/// One client's side: the runtime's two doors (what a screen wants, the decoded picture of a blob) and the stills built.
struct Side {
    want: Want,
    load: Load,
    cache: RefCell<Cache>,
}

/// The pictures every client's windows draw in message text, by the client's serial. A GPUI global; a parse holding only
/// `&App` resolves through it.
#[derive(Default)]
pub struct EmojiImages {
    sides: HashMap<u64, Side>,
}

impl Global for EmojiImages {}

/// The client a window draws (per window: closed with it).
struct Scope(u64);

/// The serial a fixture's side is kept under (a client's serial starts at 1).
const FIXTURE_SERIAL: u64 = 0;

impl EmojiImages {
    fn add(&mut self, serial: u64, want: Want, load: Load) {
        self.sides.insert(
            serial,
            Side {
                want,
                load,
                cache: RefCell::new(Cache::new(DECODED_BUDGET)),
            },
        );
    }

    /// The picture of `blob` for `serial`'s client, built from the runtime's decode once it is there.
    fn picture(&self, serial: u64, blob: &[u8; 32]) -> Option<AvatarPicture> {
        let side = self.sides.get(&serial)?;
        if let Some((picture, _)) = side.cache.borrow_mut().get(blob) {
            return Some(picture);
        }
        let decoded = (side.load)(blob)?;
        let (picture, animated, bytes) = build(blob, &decoded, &side.load);
        side.cache
            .borrow_mut()
            .insert(*blob, picture.clone(), animated, bytes);
        Some(picture)
    }

    fn want(&self, serial: u64, community: CommunityId, id: [u8; 16]) {
        if let Some(side) = self.sides.get(&serial) {
            (side.want)(community, id);
        }
    }
}

/// Hands `window`'s resolvers `client`'s runtime.
pub fn serve(client: &Rc<Client>, window: WindowId, cx: &mut App) {
    serve_with(client.serial(), window, cx, || {
        let emoji = client.emoji();
        let reader = emoji.clone();
        (
            Rc::new(move |community, id| emoji.want(community, id)),
            Rc::new(move |blob| reader.picture(blob)),
        )
    });
}

/// A fixture has no client: its window is served the pictures the fixture made, by blob, and what a screen wants goes nowhere.
pub fn serve_fixture(window: WindowId, pictures: HashMap<[u8; 32], Arc<Picture>>, cx: &mut App) {
    serve_with(FIXTURE_SERIAL, window, cx, || {
        (
            Rc::new(|_, _| {}),
            Rc::new(move |blob| pictures.get(blob).cloned()),
        )
    });
}

fn serve_with(serial: u64, window: WindowId, cx: &mut App, doors: impl FnOnce() -> (Want, Load)) {
    crate::per_window::set(window, Some(Scope(serial)), cx);
    let images = cx.default_global::<EmojiImages>();
    if !images.sides.contains_key(&serial) {
        let (want, load) = doors();
        images.add(serial, want, load);
    }
    sweep(cx);
}

/// `client` goes (Sign out, Forget): its pictures and its runtime's doors are dropped, so nothing here keeps it alive.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    let serial = client.serial();
    if cx.has_global::<EmojiImages>() {
        cx.global_mut::<EmojiImages>().sides.remove(&serial);
    }
    if cx.has_global::<RowHover>() {
        *cx.global_mut::<RowHover>() = RowHover::default();
    }
    crate::per_window::retain::<Scope>(cx, |_, s| s.0 != serial);
    sweep(cx);
}

/// The emoji `id_hex` (the 32 hex digits of a token, spelled `name`) in `community`, as the log shows it: the catalog entry's
/// `shown` name and `picture(id, blob)` while it is good, else a [`Fallback`]. A community the conversation has no catalog in
/// (a DM, another server) is [`Fallback::Elsewhere`]; one that has it no longer, or holds a bad picture, is
/// [`Fallback::Removed`].
fn resolve(
    state: &AppState,
    community: CommunityId,
    name: &str,
    id_hex: &str,
    picture: impl FnOnce([u8; 16], Option<[u8; 32]>) -> Option<AvatarPicture>,
) -> EmojiRef {
    let Some(id) = unhex16(id_hex) else {
        return EmojiRef::fallback([0; 16], name, Fallback::Elsewhere);
    };
    match state.emoji.resolve(Some(community), &id) {
        Some(entry) if !entry.bad => EmojiRef {
            id,
            shown: entry.shown.clone(),
            picture: picture(id, entry.ready),
            fallback: None,
        },
        Some(_) => EmojiRef::fallback(id, name, Fallback::Removed),
        None => {
            let why = if state.communities.iter().any(|c| c.id == community) {
                Fallback::Removed
            } else {
                Fallback::Elsewhere
            };
            EmojiRef::fallback(id, name, why)
        }
    }
}

/// [`resolver`] with no window: the catalog's names and the fallbacks, no pictures, nothing asked of the runtime. What a
/// screen reader, a copy and a test read a body with.
pub fn catalog(state: &AppState, community: CommunityId) -> impl Fn(&str, &str) -> EmojiRef + '_ {
    move |name, id| resolve(state, community, name, id, |_, _| None)
}

/// The emoji resolver of the body of a message in `community`, as `window` draws it: the pictures its client has decoded,
/// and the runtime told which ones it wants. The first ask of an emoji queues its download.
pub fn resolver<'a>(
    window: WindowId,
    state: &'a AppState,
    community: CommunityId,
    cx: &'a App,
) -> impl Fn(&str, &str) -> EmojiRef + 'a {
    let serial = crate::per_window::get::<Scope>(window, cx).map(|s| s.0);
    move |name, id| {
        resolve(state, community, name, id, |emoji, blob| {
            let (serial, images) = (serial?, cx.try_global::<EmojiImages>()?);
            // Every ask tells the runtime: a want already held only refreshes its order.
            images.want(serial, community, emoji);
            images.picture(serial, &blob?)
        })
    }
}

/// The message row the pointer is over, and the rows that draw an animated emoji (spec: an animated emoji plays while its
/// row is hovered). A row's pointer change redraws the log only when one of those rows is the one entered or left.
#[derive(Default)]
struct RowHover {
    over: Option<String>,
    animated: std::collections::HashSet<String>,
}

impl Global for RowHover {}

/// The most rows remembered as drawing an animated emoji (they are drawn again, and so remembered again, when they show).
const ANIMATED_ROWS: usize = 512;

/// The hover handler of message row `key`: it notes the row under the pointer and redraws when that changes what an
/// animated emoji in this row shows.
pub fn track_row(key: String) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    move |&over, window, cx| {
        let hover = cx.default_global::<RowHover>();
        let was = hover.over.as_deref() == Some(key.as_str());
        if was == over {
            return;
        }
        if over {
            hover.over = Some(key.clone());
        } else {
            hover.over = None;
        }
        if hover.animated.contains(&key) {
            window.refresh();
        }
    }
}

/// A decoded emoji's picture in its inline box: the still, and the animation while it plays (the avatars' one path,
/// [`picture_to_draw`]: never under Reduce Motion), in a row the pointer is over or while the pointer is over it.
#[derive(IntoElement)]
struct EmojiImage {
    id: ElementId,
    row: String,
    picture: AvatarPicture,
}

impl RenderOnce for EmojiImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let row_over = {
            let hover = cx.default_global::<RowHover>();
            if self.picture.animation.is_some() {
                if hover.animated.len() >= ANIMATED_ROWS {
                    hover.animated.clear();
                }
                hover.animated.insert(self.row.clone());
            }
            hover.over.as_deref() == Some(self.row.as_str())
        };
        let animate = if row_over {
            Animate::Always
        } else {
            Animate::OnHover
        };
        let (frames, hover) = picture_to_draw(&self.picture, &self.id, animate, window, cx);
        let mut root = div().id(self.id.clone()).size_full();
        if let Some(hover) = hover {
            root = root.on_hover(track_hover(hover));
        }
        root.child(
            rounded_picture(
                ImageSource::Render(frames),
                gpui::Pixels::ZERO,
                gpui::Pixels::ZERO,
                ObjectFit::Contain,
            )
            .id((self.id, "emoji-picture")),
        )
    }
}

/// The inline box of `emoji` at (`x`, `top`) in a body, `side` px square: its picture, or an empty box of the same size while
/// the picture is not decoded (so a row never reflows when it lands). `row` names the row, for the element's id.
pub fn inline(emoji: &EmojiRef, x: f32, top: f32, side: f32, row: Option<&str>) -> AnyElement {
    let slot = div()
        .absolute()
        .left(px(x))
        .top(px(top))
        .w(px(side))
        .h(px(side));
    match &emoji.picture {
        Some(picture) => slot
            .child(EmojiImage {
                id: ElementId::NamedInteger(
                    format!("emoji-{}", row.unwrap_or_default()).into(),
                    u64::from(x.to_bits()) << 32 | u64::from(top.to_bits()),
                ),
                row: row.unwrap_or_default().to_owned(),
                picture: picture.clone(),
            })
            .into_any_element(),
        None => slot
            .rounded(radius::SM)
            .bg(color::SURFACE_HI)
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fix round 1: the row under the pointer is the one a hover handler notes, and leaving another row changes nothing.
    #[gpui::test]
    fn the_row_under_the_pointer_is_noted(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            cx.default_global::<RowHover>().animated.insert("a".into());
            let (a, b) = (track_row("a".into()), track_row("b".into()));
            a(&true, window, cx);
            assert_eq!(cx.global::<RowHover>().over.as_deref(), Some("a"));
            b(&false, window, cx);
            assert_eq!(cx.global::<RowHover>().over.as_deref(), Some("a"));
            a(&false, window, cx);
            assert_eq!(cx.global::<RowHover>().over, None);
        });
    }
}
