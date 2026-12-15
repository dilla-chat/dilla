//! The pictures facet of a fixture (wire 9): `AppState::avatars` from the spec's `avatar` and `icon` names, and the decoded
//! pictures those names stand for. Each name is a pattern made here in code, so no image file travels with a fixture.
//!
//! A fixture has no client, so the pictures reach the screens the way a client's do: the facet fills the state's records
//! (each `ready`, named by a `blob_id`), and [`serve`] gives the window's resolvers ([`crate::screens::avatars`]) a side whose
//! "decoded picture of this blob" door answers from the patterns, exactly where a client's runtime would answer with a
//! picture it decrypted and decoded. A person with no `avatar` has no record, so the avatar draws its initials.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::features::avatars::{Picture, RgbaFrame};
use dilla_client::state::AppState;
use dilla_client::state::avatars::{OwnPicture, PictureRef};
use dilla_client::state::members::Presence;
use dilla_client::testing::spec::{PICTURE_PATTERNS, WorldSpec};
use gpui::{App, WindowId};

use super::Ids;

/// A stored still is 256 pixels square; a stored animation's frames are 128.
const STILL: u32 = 256;
const FRAME: u32 = 128;
/// An animation's frames, and the delay of each.
const FRAMES: u32 = 8;
const DELAY: Duration = Duration::from_millis(120);

/// Maps the facet into `state`: each person's and each (viewed) server's picture, and the viewer's own.
pub(super) fn apply(world: &WorldSpec, viewer: &str, ids: Ids<'_>, state: &mut AppState) {
    for p in world.people.iter().filter(|p| !p.bot) {
        let Some(name) = &p.avatar else { continue };
        let user = ids.user(&p.id);
        let picture = record(user.0, name);
        state.avatars.users.insert(user, picture);
        if p.id == viewer {
            state.avatars.own = OwnPicture::Set(picture);
        }
    }
    for s in &world.servers {
        let Some(name) = &s.icon else { continue };
        let community = ids.community(&s.id);
        if state.communities.iter().any(|c| c.id == community) {
            state
                .avatars
                .icons
                .insert(community, record(community.0, name));
        }
    }
}

/// `members/pictures` only: the members facet leaves everyone but the viewer offline, so the pane would show one presence
/// dot over a picture; here Mira is online and Björn does not want to be disturbed, so the pane draws each dot over a picture
/// (Lin, with none, is offline).
pub(super) fn apply_presence(name: &str, world: &WorldSpec, ids: Ids<'_>, state: &mut AppState) {
    if name != "members/pictures" {
        return;
    }
    for (person, presence) in [("mira", Presence::Online), ("bjorn", Presence::Dnd)] {
        if !world.people.iter().any(|p| p.id == person) {
            continue;
        }
        let user = ids.user(person);
        for rows in state.people.presence.values_mut() {
            if let Some(p) = rows.get_mut(&user) {
                *p = presence;
            }
        }
    }
}

/// The record of `owner`'s picture of pattern `name`: its blob names the owner and the pattern, so [`pictures_of`] can answer
/// for it with no table.
fn record(owner: [u8; 16], name: &str) -> PictureRef {
    let index = PICTURE_PATTERNS
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("`{name}` is validated against PICTURE_PATTERNS"));
    let mut blob = [0xAD; 32];
    blob[..16].copy_from_slice(&owner);
    blob[16] = index as u8;
    PictureRef {
        blob,
        animated: name == "rings-animated",
        ready: true,
    }
}

/// Every picture `state` names, decoded: what a client's runtime would hold once it had fetched and decoded each.
fn pictures_of(state: &AppState) -> HashMap<[u8; 32], Arc<Picture>> {
    state
        .avatars
        .users
        .values()
        .chain(state.avatars.icons.values())
        .map(|r| (r.blob, Arc::new(pattern(r.blob[16] as usize))))
        .collect()
}

/// Hands the window the pictures of `state`, as [`crate::screens::avatars::serve`] hands it a client's.
pub fn serve(state: &Arc<AppState>, window: WindowId, cx: &mut App) {
    crate::screens::avatars::serve_fixture(window, state, pictures_of(state), cx);
}

/// A decoded picture of pattern `index` of [`PICTURE_PATTERNS`].
fn pattern(index: usize) -> Picture {
    match PICTURE_PATTERNS[index] {
        "stripes" => Picture {
            still: frame(STILL, stripes),
            frames: None,
        },
        "sunset" => Picture {
            still: frame(STILL, sunset),
            frames: None,
        },
        _ => {
            // The animation's first frame at 256 is its still; its frames are 128, rings moving outwards.
            let frames: Vec<(RgbaFrame, Duration)> = (0..FRAMES)
                .map(|i| (frame(FRAME, |x, y, side| rings(x, y, side, i)), DELAY))
                .collect();
            Picture {
                still: frame(STILL, |x, y, side| rings(x, y, side, 0)),
                frames: Some(frames.into()),
            }
        }
    }
}

/// A `side` x `side` frame, each pixel `color(x, y, side)` (straight RGBA).
fn frame(side: u32, color: impl Fn(u32, u32, u32) -> [u8; 4]) -> RgbaFrame {
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            rgba.extend_from_slice(&color(x, y, side));
        }
    }
    RgbaFrame {
        w: side,
        h: side,
        rgba: rgba.into(),
    }
}

/// Diagonal bands of three colours, a corner mark so a crop that moved the picture would show.
fn stripes(x: u32, y: u32, side: u32) -> [u8; 4] {
    let band = ((x + y) * 8 / side) % 3;
    let corner = x < side / 5 && y < side / 5;
    match (corner, band) {
        (true, _) => [250, 250, 250, 255],
        (_, 0) => [255, 159, 28, 255],
        (_, 1) => [46, 196, 182, 255],
        _ => [231, 29, 54, 255],
    }
}

/// A sky from warm orange to dusk violet, a pale sun low on the horizon.
fn sunset(x: u32, y: u32, side: u32) -> [u8; 4] {
    let t = y as f32 / side as f32;
    let mix = |a: f32, b: f32| (a + (b - a) * t) as u8;
    let (dx, dy) = (x as f32 - side as f32 * 0.5, y as f32 - side as f32 * 0.62);
    if dx * dx + dy * dy < (side as f32 * 0.2).powi(2) {
        [255, 236, 170, 255]
    } else {
        [mix(255., 74.), mix(126., 40.), mix(95., 140.), 255]
    }
}

/// Concentric rings in two blues; frame `i` moves them outwards by an eighth of a ring.
fn rings(x: u32, y: u32, side: u32, i: u32) -> [u8; 4] {
    let (dx, dy) = (x as f32 - side as f32 * 0.5, y as f32 - side as f32 * 0.5);
    let ring = side as f32 / 8.0;
    let d = (dx * dx + dy * dy).sqrt() - ring * i as f32 / FRAMES as f32;
    if d.div_euclid(ring) as i64 % 2 == 0 {
        [38, 70, 160, 255]
    } else {
        [120, 190, 255, 255]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_is_a_square_still_and_the_animation_has_its_frames() {
        for (i, name) in PICTURE_PATTERNS.iter().enumerate() {
            let p = pattern(i);
            assert_eq!((p.still.w, p.still.h), (STILL, STILL));
            assert_eq!(p.still.rgba.len(), (STILL * STILL * 4) as usize);
            assert_eq!(p.frames.is_some(), *name == "rings-animated");
        }
        let animated = pattern(2);
        let frames = animated.frames.unwrap();
        assert_eq!(frames.len(), FRAMES as usize);
        assert!(frames.iter().all(|(f, _)| f.w == FRAME && f.h == FRAME));
        assert_ne!(frames[0].0, frames[3].0, "the rings move");
    }

    #[test]
    fn a_record_names_its_pattern_and_owner() {
        let r = record([7; 16], "sunset");
        assert_eq!(&r.blob[..16], &[7; 16]);
        assert_eq!(r.blob[16], 1);
        assert!(r.ready && !r.animated);
        assert!(record([7; 16], "rings-animated").animated);
    }
}
