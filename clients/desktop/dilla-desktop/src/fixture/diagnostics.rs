//! The diagnostics facet of a fixture: `AppState::diagnostics` and the connection facts the Diagnostics section shows.
//! Owned by Task 24; no other file maps it.
//!
//! The facts are those of the world the web shooter reads from: one dilla-testhost instance (generation 1, wire 10, the
//! instance's name as `GET /v1/instance` answers it) and a viewer who signed up on one device and signed in on a fresh
//! one, so two live devices. No error was recorded and no socket request is slow, which is the "No errors recorded" state
//! of the section.
//!
//! `shell/removed` (the docs' removal banner, a state the spec has no word for) holds a removal notice for each server of
//! the world the viewer is not a member of, as the client publishes one when the community list drops a server.

use dilla_client::state::AppState;
use dilla_client::state::removed::RemovalNotice;
use dilla_client::testing::spec::{ScreenFixture, WorldSpec};

/// The generation a fresh dilla-testhost instance starts at (`internal/dillad/dilladtest/host.go`, `Generation: 1`).
const GENERATION: u64 = 1;
/// The wire version the testhost offers when no `-wire` flag is given (10 since custom server emoji;
/// 9 since profile pictures and server icons, 8 since the soundboard, 7 since Part C wave 4).
const WIRE: u64 = 10;
/// The viewer's live devices in a shot: the sign-up device and the one the shooter signs in.
const DEVICES: u32 = 2;
/// The instance's name in the web client's instance list for a testhost world.
const INSTANCE_NAME: &str = "dilla.test";

/// Maps the facet into `state`.
pub(super) fn apply(_world: &WorldSpec, _viewer: &str, state: &mut AppState) {
    state.connection.generation = Some(GENERATION);
    state.connection.wire_version = Some(WIRE);
    state.connection.readies = 1;
    state.diagnostics.instance_name = Some(INSTANCE_NAME.to_owned());
    state.diagnostics.devices = Some(DEVICES);
}

/// `shell/not-confirmed` and `shell/privacy-unknown`: the lists are the last start's, and in the second it is not known
/// whether #loot is private.
pub(super) fn apply_unconfirmed(fixture: &ScreenFixture, state: &mut AppState) {
    let unknown = fixture.name == "shell/privacy-unknown";
    if !unknown && fixture.name != "shell/not-confirmed" {
        return;
    }
    state.communities_loaded = false;
    let loot = state
        .channels
        .iter()
        .filter(|c| unknown && c.name == "loot");
    state.private_unread = loot.map(|c| c.id).collect();
}

/// The removal notices of `shell/removed`, oldest first; every other fixture has none.
pub(super) fn apply_removed(fixture: &ScreenFixture, ids: super::Ids<'_>, state: &mut AppState) {
    if fixture.name != "shell/removed" {
        return;
    }
    for (n, server) in fixture
        .world
        .servers
        .iter()
        .filter(|s| !s.members.contains(&fixture.viewer))
        .enumerate()
    {
        state.removal_notices.push(RemovalNotice {
            id: n as u64 + 1,
            community: ids.community(&server.id),
            name: server.name.clone(),
        });
    }
}
