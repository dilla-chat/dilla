//! The emoji and link-preview facet of a fixture (wire 10): each server's custom emoji (`emoji`) into
//! `AppState::emoji`'s catalogs, a picker's recent emoji and default skin tone, the pictures those emoji stand for, and the
//! link previews a fixture's messages carry. Each picture is a generated pattern ([`super::avatars`]'s), so no image file
//! travels with a fixture.
//!
//! A fixture has no client, so the pictures reach the screens the way a client's do: the catalog's records are `ready`, each
//! named by a `blob_id`, and [`serve`] gives the window's resolvers ([`crate::screens::emoji_images`]) a side whose "decoded
//! picture of this blob" door answers from the patterns. A composer's draft asks [`FixturePreviews`] for its cards: the
//! cards the world's messages carry, by address, as if this device had fetched them.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::avatars::Picture;
use dilla_client::features::preview::LinkPreview;
use dilla_client::state::AppState;
use dilla_client::state::emoji::{CustomEmoji, RecentEntry};
use dilla_client::testing::spec::{PICTURE_PATTERNS, PreviewSpec, ScreenFixture, WorldSpec};
use dilla_emoji::Tone;
use gpui::{App, WindowId};
use tokio::sync::watch;

use super::Ids;
use crate::screens::messages::previews::{self, PreviewSource};

/// The picker fixtures' recent emoji: the server's first custom emoji, then three Unicode ones.
const RECENT_UNICODE: [&str; 3] = ["\u{1F44D}", "\u{1F389}", "\u{2764}\u{FE0F}"];

/// Maps the facet into `state`: the catalogs of the servers the viewer is in; for the picker fixtures (`reactions/picker*`)
/// the recent list, and for `reactions/picker-tone` a default skin tone.
pub(super) fn apply(fixture: &ScreenFixture, ids: Ids<'_>, state: &mut AppState) {
    let world = &fixture.world;
    for s in world.servers.iter().filter(|s| !s.emoji.is_empty()) {
        let community = ids.community(&s.id);
        if !state.communities.iter().any(|c| c.id == community) {
            continue;
        }
        let uploader = ids.user(&s.owner);
        let catalog = s
            .emoji
            .iter()
            .map(|e| {
                let id = ids.of("emoji", &format!("{}/{}", s.id, e.name));
                CustomEmoji {
                    id,
                    name: e.name.clone(),
                    shown: e.name.clone(),
                    animated: e.pattern == "rings-animated",
                    uploader,
                    ready: Some(blob_of(id, &e.pattern)),
                    bad: false,
                }
            })
            .collect();
        state.emoji.catalogs.insert(community, catalog);
    }
    if fixture.name.starts_with("reactions/picker") {
        let first_custom = world
            .servers
            .iter()
            .flat_map(|s| s.emoji.first().map(|e| (s, e)))
            .map(|(s, e)| RecentEntry::Custom(ids.of("emoji", &format!("{}/{}", s.id, e.name))));
        state.emoji.recent = first_custom
            .take(1)
            .chain(
                RECENT_UNICODE
                    .iter()
                    .map(|u| RecentEntry::Unicode((*u).to_owned())),
            )
            .collect();
    }
    if fixture.name == "reactions/picker-tone" {
        state.emoji.tone = Some(Tone::MediumLight);
    }
}

/// The blob of emoji `id` drawn from pattern `name`: it names the emoji and the pattern, so [`pictures_of`] needs no table.
fn blob_of(id: [u8; 16], name: &str) -> [u8; 32] {
    let index = PICTURE_PATTERNS
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("`{name}` is validated against PICTURE_PATTERNS"));
    let mut blob = [0xE0; 32];
    blob[..16].copy_from_slice(&id);
    blob[16] = index as u8;
    blob
}

/// Every custom emoji picture `state` names, decoded: what a client's runtime would hold once it had fetched and decoded
/// each.
fn pictures_of(state: &AppState) -> HashMap<[u8; 32], Arc<Picture>> {
    state
        .emoji
        .catalogs
        .values()
        .flatten()
        .filter_map(|e| e.ready)
        .map(|blob| (blob, Arc::new(super::avatars::pattern(blob[16] as usize))))
        .collect()
}

/// The link previews of `spec`, as the envelope carries them: a card's picture is the pattern's still, made into the JPEG a
/// sender's app makes.
pub(super) fn previews_of(spec: &[PreviewSpec]) -> Vec<LinkPreview> {
    spec.iter()
        .map(|p| LinkPreview {
            url: p.url.clone(),
            title: p.title.clone(),
            description: p.description.clone(),
            image: p.image.as_deref().and_then(jpeg_of),
        })
        .collect()
}

/// The JPEG of pattern `name`'s still, through the sender's own preview pipeline (fitted into 256 px, at most 16 KiB).
fn jpeg_of(name: &str) -> Option<Vec<u8>> {
    let index = PICTURE_PATTERNS.iter().position(|n| *n == name)?;
    let still = super::avatars::pattern(index).still;
    let rgba = image::RgbaImage::from_raw(still.w, still.h, still.rgba.to_vec())?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    dilla_client::features::preview::image::preview_image(&png)
}

/// A fixture's draft previews: on, and answering each address with the card a message of the world carries for it.
pub struct FixturePreviews {
    cards: HashMap<String, LinkPreview>,
}

impl FixturePreviews {
    fn of(world: &WorldSpec) -> Self {
        Self {
            cards: world
                .messages
                .iter()
                .flat_map(|m| previews_of(&m.previews))
                .map(|p| (p.url.clone(), p))
                .collect(),
        }
    }
}

impl PreviewSource for FixturePreviews {
    fn enabled(&self) -> bool {
        true
    }
    fn set_enabled(&self, _on: bool) {}
    fn own_host(&self) -> String {
        "dilla.example".to_owned()
    }
    fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>> {
        let (_tx, rx) = watch::channel(Some(self.cards.get(&url).cloned()));
        rx
    }
}

/// Hands the window the custom emoji pictures of `state`, as [`crate::screens::emoji_images::serve`] hands it a client's;
/// a world whose messages carry previews also answers a draft's links ([`FixturePreviews`]).
pub fn serve(fixture: &super::Fixture, window: WindowId, cx: &mut App) {
    crate::screens::emoji_images::serve_fixture(window, pictures_of(&fixture.state), cx);
    if fixture
        .spec
        .world
        .messages
        .iter()
        .any(|m| !m.previews.is_empty())
    {
        previews::set_test_source(Some(Rc::new(FixturePreviews::of(&fixture.spec.world))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_names_its_emoji_and_pattern() {
        let b = blob_of([9; 16], "rings-animated");
        assert_eq!(&b[..16], &[9; 16]);
        assert_eq!(b[16], 2);
    }

    #[test]
    fn a_preview_picture_is_a_small_jpeg() {
        let jpeg = jpeg_of("sunset").expect("a JPEG");
        assert!(dilla_client::features::attachments::is_thumbnail_bytes(
            &jpeg
        ));
        assert!(jpeg.len() <= 16_384);
    }
}
