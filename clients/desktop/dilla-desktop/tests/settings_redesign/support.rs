//! Helpers the settings redesign's test modules share (ruling F18). Copied from the older binaries' private copies
//! (`tests/server_settings.rs`: `tree_now`, `centre_of`, `paste_into`, `managed_state`, `body_with`), so a module drives a
//! settings section in a test window without a running client. Each module uses some of them.

#![allow(dead_code)]

use std::sync::Arc;

use dilla_client::state::{AppState, CommunityId};
use dilla_desktop::router::{ServerSection, UserSection};
use dilla_desktop::screens::server_settings::Body;
use dilla_desktop::screens::shell::Clock;
use dilla_desktop::screens::user_settings::UserSettings;
use dilla_desktop::slots::SlotCx;

/// The window's accessibility tree as the next frame draws it (a tree snapshot, the shape `dilla_parity` lints).
pub fn tree_now(vcx: &mut gpui::VisualTestContext) -> dilla_parity::a11y::Tree {
    use gpui::accesskit::Action;
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = f64::from(window.scale_factor());
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        dilla_parity::a11y::Tree {
            root: update.tree.as_ref().map(|t| t.root.0),
            focus: update.focus.0,
            nodes: update
                .nodes
                .iter()
                .map(|(id, n)| dilla_parity::a11y::Node {
                    id: id.0,
                    role: format!("{:?}", n.role()),
                    label: n.label().map(str::to_owned),
                    value: n.value().map(str::to_owned),
                    description: None,
                    placeholder: None,
                    children: n.children().iter().map(|c| c.0).collect(),
                    bounds: n.bounds().map(|r| {
                        [
                            r.x0 / scale,
                            r.y0 / scale,
                            (r.x1 - r.x0) / scale,
                            (r.y1 - r.y0) / scale,
                        ]
                    }),
                    click: n.supports_action(Action::Click),
                    focus: n.supports_action(Action::Focus),
                    modal: n.is_modal(),
                    live: None,
                    toggled: None,
                    selected: n.is_selected(),
                    expanded: n.is_expanded(),
                    disabled: n.is_disabled(),
                })
                .collect(),
        }
    })
}

/// Whether some node's label holds `text` (a line of copy, a row's label).
pub fn says(tree: &dilla_parity::a11y::Tree, text: &str) -> bool {
    tree.nodes
        .iter()
        .any(|n| n.label.as_deref().is_some_and(|l| l.contains(text)))
}

/// The centre of a node, window coordinates.
pub fn centre_of(node: &dilla_parity::a11y::Node) -> (f32, f32) {
    let [x, y, w, h] = node.bounds.expect("bounds");
    ((x + w / 2.0) as f32, (y + h / 2.0) as f32)
}

/// Clicks the node of `role` named `name` (it must be in the tree).
pub fn click_node(vcx: &mut gpui::VisualTestContext, role: &str, name: &str) {
    let tree = tree_now(vcx);
    let (x, y) = centre_of(
        tree.find(role, name)
            .unwrap_or_else(|| panic!("a {role} named {name:?}")),
    );
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
}

/// Pastes `text` into `input` (focused first), as a person does.
pub fn paste_into<T: gpui::Focusable + 'static>(
    cx: &mut gpui::VisualTestContext,
    input: &gpui::Entity<T>,
    text: &str,
) {
    use gpui::Focusable as _;
    cx.update(|window, cx| {
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned())));
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
}

/// The community [`managed_state`] holds.
pub const COMMUNITY: CommunityId = CommunityId([1; 16]);

/// The server's owner with a ready Bot that holds the welcome capability and one Bot channel (`general`).
pub fn managed_state(community: CommunityId) -> AppState {
    use dilla_client::state::bot_admin::{BotCatalog, CatalogState, Installation};
    use dilla_client::state::{Channel, ChannelGroupState, ChannelId, Community, UserId};
    let general = ChannelId([7; 16]);
    let mut state = AppState {
        communities: vec![Community {
            id: community,
            name: "Midgard".to_owned(),
            owner: UserId([2; 16]),
            policy_version: 0,
        }],
        channels: vec![Channel {
            id: general,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".to_owned(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::default(),
            private: false,
        }],
        ..AppState::default()
    };
    state.bot_admin.installation.insert(
        community,
        Installation {
            id: [4; 16],
            state: 3,
            revision: 1,
            user_id: None,
            capabilities: 1 << 1,
            updated_at: 0,
            restart_requested: 0,
            restart_handled: 0,
            version: None,
            music_volume: 50,
            music_idle_minutes: 15,
        },
    );
    state.bot_admin.catalog.insert(
        community,
        BotCatalog {
            state: CatalogState::Ready,
            since: None,
            fingerprint: None,
            bot_channels: Some(vec![general]),
        },
    );
    state.roles.access.insert(
        community,
        dilla_client::features::roles::rank::access_of(0, 0, true),
    );
    state
}

/// The server settings' own body for [`COMMUNITY`] in `state`, showing `section`, in a test window.
pub fn server_body(
    cx: &mut gpui::TestAppContext,
    section: ServerSection,
    state: AppState,
) -> (gpui::Entity<Body>, &mut gpui::VisualTestContext) {
    cx.update(dilla_desktop::install);
    let (body, cx) = cx.add_window_view(|window, cx| {
        Body::new(COMMUNITY, Arc::new(state), None, Clock::Local, window, cx)
    });
    body.update(cx, |b, _| b.show(section));
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    cx.run_until_parked();
    (body, cx)
}

/// The user settings' own view showing `section` over `state` at the frozen `now`, in a test window (no client).
pub fn user_view(
    cx: &mut gpui::TestAppContext,
    section: UserSection,
    state: AppState,
    now: u64,
) -> (gpui::Entity<UserSettings>, &mut gpui::VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let ctx = SlotCx {
        state: Arc::new(state),
        clock: Clock::Fixed { now, utc: true },
        ..SlotCx::default()
    };
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut v = UserSettings::new(window, cx);
        v.show(section, ctx, cx);
        v
    });
    cx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    cx.run_until_parked();
    (view, cx)
}
