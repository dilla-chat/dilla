//! Task 13's parity, behaviour and keyboard tests for the dms area (standard procedure S4-S6).
//!
//! The views run in a real (test) window over a trust slice as the client publishes it, and are driven with keystrokes.
//! The trust behaviours against a real dillad (trust-polish.spec.ts) are the client's `tests/dms.rs`; here: what the
//! Privacy section and the compare dialog do with the slice, the focus rules, and the DM picker's keys.
//! `parity_dms_*` compare each fixture of `parity/fixtures/dms/` with its native golden (`assert_native_screen`, Linux and macOS).

use std::sync::Arc;

use dilla_client::state::trust::{TrustState, TrustSummary};
use dilla_client::state::{AppState, Member, UserId};
use dilla_desktop::screens::dms::{compare, conversation, picker, privacy, safety_numbers};
use dilla_desktop::screens::shell::Clock;
use dilla_desktop::screens::{FocusNext, FocusPrevious};
use dilla_desktop::slots::SlotCx;
use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px,
};

fn contact(n: u8, name: &str) -> TrustSummary {
    TrustSummary {
        user_id: UserId([n; 16]),
        name: name.into(),
        shared: true,
        umk: format!("{n:02x}").repeat(32),
        first_seen: 1,
        verified: false,
        changed_umk: None,
        unlisted: false,
        removed_in: Vec::new(),
        blocked: None,
    }
}

fn state_with(contacts: Vec<TrustSummary>) -> AppState {
    AppState {
        trust: TrustState {
            loaded: true,
            contacts,
            ..TrustState::default()
        },
        ..AppState::default()
    }
}

/// A window with an opener, the Privacy and Safety numbers sections and the two overlays, as the shell draws them.
struct Host {
    state: Arc<AppState>,
    opener: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = SlotCx {
            state: self.state.clone(),
            client: None,
            community: None,
            channel: None,
            clock: Clock::Local,
            workspace: None,
            composer: None,
        };
        div()
            .id("host")
            .relative()
            .size_full()
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .child(
                div()
                    .id("opener")
                    .track_focus(&self.opener)
                    .tab_stop(true)
                    .w(px(80.0))
                    .h(px(24.0)),
            )
            // The settings frame's 720px content column; Task 12: the contacts are Safety numbers' own section now.
            .child(
                div()
                    .w(px(720.0))
                    .child(privacy::section(&ctx, window, cx))
                    .child(safety_numbers::section(&ctx, window, cx)),
            )
            .children(compare::compare_overlay(&self.state, window, cx))
            .children(picker::picker_overlay(&self.state, window, cx))
    }
}

fn install(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
}

fn host(cx: &mut TestAppContext, state: AppState) -> (gpui::Entity<Host>, &mut VisualTestContext) {
    install(cx);
    cx.add_window_view(|_, cx| Host {
        state: Arc::new(state),
        opener: cx.focus_handle().tab_stop(true),
    })
}

fn focused(cx: &mut VisualTestContext, handle: &FocusHandle) -> bool {
    cx.update(|window, _| handle.is_focused(window))
}

/// Presses a key as a keyboard does: down, then up (Enter on a focused button is a click).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
    });
    cx.run_until_parked();
}

/// S6: Tab goes from the opener to each contact's Compare, in the list's order, and back.
#[gpui::test]
fn keyboard_dms_focus_order(cx: &mut TestAppContext) {
    let mut verified = contact(2, "Bo");
    verified.verified = true;
    let (host, cx) = host(cx, state_with(vec![contact(1, "Ada"), verified]));
    let w = cx.update(|window, _| window.window_handle().window_id());
    cx.run_until_parked();
    let opener = host.read_with(cx, |h, _| h.opener.clone());
    let (first, second) = cx.update(|_, cx| {
        (
            privacy::compare_handle(w, 0, cx),
            privacy::compare_handle(w, 1, cx),
        )
    });
    cx.update(|window, cx| opener.focus(window, cx));
    cx.simulate_keystrokes("tab");
    assert!(focused(cx, &first), "Tab reaches Compare with Ada first");
    cx.simulate_keystrokes("tab");
    assert!(focused(cx, &second), "then Compare with Bo");
    cx.simulate_keystrokes("shift-tab");
    assert!(focused(cx, &first), "Shift+Tab goes back");
}

/// The DM home's empty state: its "Message someone" button is the window's tab stop, and Enter opens the DM picker.
#[gpui::test]
fn the_dm_home_button_is_reached_with_tab_and_enter_opens_the_picker(cx: &mut TestAppContext) {
    // The opener stands for the controls before the button in the shell: focus starts there, Tab goes on.
    struct Empty {
        opener: FocusHandle,
    }
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("empty-host")
                .size_full()
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .child(
                    div()
                        .id("opener")
                        .track_focus(&self.opener)
                        .tab_stop(true)
                        .w(px(80.0))
                        .h(px(24.0)),
                )
                .child(dilla_desktop::screens::dms::home::empty_view(None, None))
        }
    }
    install(cx);
    let (host, cx) = cx.add_window_view(|_, cx| Empty {
        opener: cx.focus_handle().tab_stop(true),
    });
    let opener = host.read_with(cx, |h, _| h.opener.clone());
    cx.update(|window, cx| opener.focus(window, cx));
    let w = cx.update(|window, _| window.window_handle().window_id());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| picker::model_in(w, cx).open));
    cx.simulate_keystrokes("tab");
    press(cx, "enter");
    assert!(
        cx.update(|_, cx| picker::model_in(w, cx).open),
        "Tab reaches the button and Enter opens the picker"
    );
}

/// The Compare dialog opens from Compare, traps focus, and Escape closes it and returns focus to that Compare.
#[gpui::test]
fn compare_dialog_traps_focus_and_escape_returns_it(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, state_with(vec![contact(1, "Ada")]));
    let w = cx.update(|window, _| window.window_handle().window_id());
    cx.run_until_parked();
    let (opener, compare_button) = (
        host.read_with(cx, |h, _| h.opener.clone()),
        cx.update(|_, cx| privacy::compare_handle(w, 0, cx)),
    );
    cx.update(|window, cx| compare_button.focus(window, cx));
    press(cx, "enter");
    let open = cx.update(|_, cx| compare::model_in(w, cx).open);
    assert!(open, "Enter on Compare opens the dialog");
    assert!(
        !focused(cx, &compare_button),
        "opening moves focus into the dialog"
    );
    for _ in 0..8 {
        cx.simulate_keystrokes("tab");
        assert!(
            !focused(cx, &compare_button) && !focused(cx, &opener),
            "Tab stays inside the dialog"
        );
        assert!(cx.update(|w, cx| w.focused(cx).is_some()));
    }
    for _ in 0..3 {
        cx.simulate_keystrokes("shift-tab");
        assert!(!focused(cx, &compare_button) && !focused(cx, &opener));
    }
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| compare::model_in(w, cx).open));
    assert!(
        focused(cx, &compare_button),
        "Escape returns focus to the Compare that opened it"
    );
}

/// trust-polish.spec.ts "Copy alone does not approve": Copy leaves "All 12 blocks match" unavailable; only the person's
/// confirmation of exactly this comparison makes it available, and a comparison key that moves takes it back.
#[gpui::test]
fn copy_alone_does_not_approve(cx: &mut TestAppContext) {
    let mut changed = contact(1, "Ada");
    changed.changed_umk = Some("cc".repeat(32));
    changed.blocked = Some(dilla_client::state::trust::TrustBlock::UmkChanged);
    let state = state_with(vec![changed.clone()]);
    let (host, cx) = host(cx, state.clone());
    let w = cx.update(|window, _| window.window_handle().window_id());
    let groups: Vec<String> = (0..12).map(|i| format!("{:05}", i * 7)).collect();
    cx.update(|_, cx| {
        compare::open(w, &changed, None, cx);
        compare::model_in(w, cx).groups = groups.clone();
    });
    cx.run_until_parked();
    let shown = cx.update(|_, cx| compare::model_in(w, cx).approved_umk.clone());
    assert_eq!(
        shown.as_deref(),
        Some("cc".repeat(32).as_str()),
        "the dialog compares the pending key"
    );
    cx.update(|_, cx| compare::copy(w, cx));
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())),
        Some(groups.join(" ")),
        "Copy puts the twelve groups on the clipboard"
    );
    assert!(
        !cx.update(|_, cx| compare::permitted(&state, w, cx)),
        "Copy alone approves nothing"
    );
    cx.update(|_, cx| compare::toggle_confirm(w, cx));
    assert!(
        cx.update(|_, cx| compare::permitted(&state, w, cx)),
        "the exact comparison, confirmed, may approve"
    );
    // The key moved while the dialog was open: the confirmation was for another key.
    let mut moved = changed.clone();
    moved.changed_umk = Some("dd".repeat(32));
    let moved_state = state_with(vec![moved]);
    assert!(!cx.update(|_, cx| compare::permitted(&moved_state, w, cx)));
    host.update(cx, |h, cx| {
        h.state = Arc::new(moved_state.clone());
        cx.notify();
    });
    cx.run_until_parked();
    // Another number for the same key is another comparison: the confirmation does not carry over.
    cx.update(|_, cx| {
        compare::model_in(w, cx).groups[0] = "99999".into();
    });
    assert!(!cx.update(|_, cx| compare::permitted(&state, w, cx)));
    // Review fix 4: while the dialog says the key moved, nothing approves, even confirmed.
    cx.update(|_, cx| {
        let m = compare::model_in(w, cx);
        m.groups = groups.clone();
        m.error = Some("privacy.keyMoved");
    });
    cx.update(|_, cx| {
        if !compare::model_in(w, cx).confirmed() {
            compare::toggle_confirm(w, cx);
        }
    });
    assert!(cx.update(|_, cx| compare::model_in(w, cx).confirmed()));
    assert!(!cx.update(|_, cx| compare::permitted(&state, w, cx)));
    cx.update(|_, cx| compare::model_in(w, cx).error = None);
    // An unlisted contact is never verifiable from the dialog.
    let mut unlisted = changed;
    unlisted.unlisted = true;
    cx.update(|_, cx| compare::toggle_confirm(w, cx));
    assert!(!cx.update(|_, cx| compare::permitted(&state_with(vec![unlisted]), w, cx)));
}

/// The DM picker: Up and Down move (wrapping), typing jumps to the next name with that prefix, Escape closes it.
#[gpui::test]
fn dm_picker_type_ahead_arrows_and_enter(cx: &mut TestAppContext) {
    let community = dilla_client::state::CommunityId([7; 16]);
    let me = UserId([9; 16]);
    let mut state = state_with(Vec::new());
    state.account.user_id = Some(me);
    state.communities = vec![dilla_client::state::Community {
        id: community,
        name: "Midgard".into(),
        owner: me,
        policy_version: 0,
    }];
    let member = |n: u8, name: &str| Member {
        user_id: UserId([n; 16]),
        username: name.to_lowercase(),
        display: name.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    };
    state.members.insert(
        community,
        vec![
            member(9, "Me"),
            member(1, "Ada"),
            member(2, "Bo"),
            member(3, "Bea"),
            member(4, "Cy"),
        ],
    );
    let (host, cx) = host(cx, state);
    let w = cx.update(|window, _| window.window_handle().window_id());
    let opener = host.read_with(cx, |h, _| h.opener.clone());
    cx.update(|window, cx| opener.focus(window, cx));
    cx.update(|_, cx| picker::open(w, Some(community), None, cx));
    cx.run_until_parked();
    let selected = |cx: &mut VisualTestContext| cx.update(|_, cx| picker::model_in(w, cx).selected);
    assert_eq!(
        selected(cx),
        Some(0),
        "the first member (this account is left out)"
    );
    cx.simulate_keystrokes("down");
    assert_eq!(selected(cx), Some(1));
    cx.simulate_keystrokes("up up");
    assert_eq!(selected(cx), Some(3), "Up wraps to the last member");
    // The list is by shown name, as dmCandidates sorts it: Ada, Bea, Bo, Cy.
    cx.simulate_keystrokes("b");
    assert_eq!(selected(cx), Some(1), "`b` goes to the next B: Bea");
    cx.simulate_keystrokes("o");
    assert_eq!(selected(cx), Some(2), "`bo` is Bo");
    // Enter without a client opens nothing and keeps the dialog open.
    cx.simulate_keystrokes("enter");
    assert!(cx.update(|_, cx| picker::model_in(w, cx).open));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| picker::model_in(w, cx).open));
    assert!(focused(cx, &opener), "Escape returns focus to the opener");
}

/// S3: the dms fixtures (A at 1280x800, B at 1440x900 with long names, a group DM and a second server) are valid
/// fixture files whose routes name the DMs of their worlds.
#[test]
fn dms_fixtures_are_valid() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/dms");
    for name in ["home", "home-b", "conversation", "conversation-b"] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let f = dilla_client::testing::spec::ScreenFixture::parse(&text)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.name, format!("dms/{name}"));
        f.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        let route = f.resolved_route().unwrap();
        assert!(route.starts_with("/dm"), "{name}: {route}");
        assert!(!f.world.dms.is_empty());
    }
}

/// The conversation's trust surfaces: the composer is paused with the changed-key copy while the core's gate holds,
/// and the removed note shows once a validated Remove restored sending.
#[gpui::test]
fn conversation_block_and_removed_note(cx: &mut TestAppContext) {
    let _ = cx;
    let channel = dilla_client::state::ChannelId([5; 16]);
    let mut changed = contact(1, "Ada");
    changed.changed_umk = Some("cc".repeat(32));
    let mut state = state_with(vec![changed.clone()]);
    state.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
        id: channel,
        kind: dilla_client::state::dms::DM_KIND_PAIR,
        members: vec![UserId([1; 16]), UserId([9; 16])],
        deleted: Vec::new(),
        group: dilla_client::state::ChannelGroupState::Active,
    }]);
    state.trust.send_blocks.insert(
        channel,
        dilla_client::state::trust::SendBlock {
            code: dilla_client::state::trust::TrustBlock::UmkChanged,
            own: false,
        },
    );
    assert_eq!(
        conversation::composer_block(&state, channel),
        Some("privacy.changed")
    );
    state.trust.send_blocks.clear();
    state.trust.contacts[0].removed_in.push(channel);
    assert_eq!(conversation::composer_block(&state, channel), None);
    assert!(state.trust.removed_here(channel));
}

/// A GPUI-only reference (`native/dms-<name>`): the web's live unread dots on the DM list are nondeterministic (a random one
/// per shoot, as for `notify/unread-badge-b`), while the app marks every DM that got another person's message while the
/// route showed another screen, with the dot and the bold name (Jonas 2026-11-21).
fn native(name: &str) {
    native_with(name, |_| {});
}

/// [`native`] after `steps` have driven the app (the fixture's web steps are not run by a native golden).
fn native_with(name: &str, steps: impl FnOnce(&mut dilla_parity::Driver)) {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/dms")
        .join(format!("{name}.json"));
    let report =
        dilla_parity::screen::assert_native_screen(&fixture, &format!("dms-{name}"), steps)
            .unwrap_or_else(|e| panic!("dms/{name} differs from its golden shot: {e}"));
    println!(
        "SCREEN native/dms-{name}: {} text lines, chrome {:.4} %",
        report.text_lines, report.chrome_pct
    );
}

/// The fixture's step: the new-message button pressed, and the dialog settled.
fn open_picker(app: &mut dilla_parity::Driver) {
    app.click("dm-new");
    app.wait_idle();
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_home() {
    native("home");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_home_b() {
    native("home-b");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_gone() {
    native("gone");
}

/// Settings -> Safety numbers with a contact whose account was deleted and one who left.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_trust_gone() {
    native_trust("trust/gone", "trust-gone");
}

/// The old messages of a deleted account and of somebody who left, in a server's channel.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_messages_gone() {
    native_trust("messages/gone", "messages-gone");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_conversation() {
    native("conversation");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_conversation_b() {
    native("conversation-b");
}

/// Task 42: the new-DM button opens "Message someone" over the DM list.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_picker() {
    native_with("picker", open_picker);
}

/// Task 16: two people chosen (Space, Down, Space): the checks show on every row and the footer counts them beside
/// "Start group".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_picker_group() {
    native_with("picker-group", |app| {
        open_picker(app);
        app.press("space");
        app.press("down");
        app.press("space");
        app.wait_idle();
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_dms_picker_b() {
    native_with("picker-b", open_picker);
}

/// A GPUI-only reference of a trust screen (the docs' shots, plan "Desktop docs screenshots" Task 2): fixture `fixture`
/// (`<area>/<state>`) against `native/<golden>`. The trust verdicts are the fixture's (`fixture/dms.rs` `apply_trust`):
/// the web's references come from a world with no key rotation, so none shows a changed or verified contact.
fn native_trust(fixture: &str, golden: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{fixture}.json"));
    let report = dilla_parity::screen::assert_native_screen(&path, golden, |_| {})
        .unwrap_or_else(|e| panic!("{fixture} differs from its golden shot native/{golden}: {e}"));
    assert!(report.text_lines > 0);
    println!(
        "SCREEN native/{golden}: {} text lines, chrome {:.4} %",
        report.text_lines, report.chrome_pct
    );
}

/// The bright pixels (a channel over 96: glyph ink; the rows' hairlines and fills peak at 35) of the content column of
/// `fixture`'s frame that no reported line box covers. Text the text mask does not know of is compared as chrome, where
/// another rasteriser's anti-aliasing (macOS CoreText against the Linux goldens) fails the chrome gate.
///
/// The avatar discs of `avatars` (the rows' contacts, by name) are shapes, not ink: a pixel of a disc's own fill, or of
/// its edge (the fill blended into the background), is skipped. Any other coloured pixel (a danger, warn or accent text
/// outside a line box) still counts.
fn unmasked_ink(
    fixture: &str,
    avatars: &[&str],
    prepare: impl FnOnce(&mut dilla_parity::Driver),
) -> Vec<(u32, u32)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{fixture}.json"));
    let mut app = dilla_parity::Driver::launch_fixture(&path, None, &[]);
    app.wait_idle();
    prepare(&mut app);
    app.rest();
    app.wait_idle();
    let shot = app.screenshot();
    let mask = dilla_parity::screen::text_mask(&mut app, dilla_parity::screen::TEXT_FRINGE_PX);
    let masked = |x: u32, y: u32| {
        mask.rects()
            .iter()
            .any(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
    };
    // The settings content column at 2x: right of the sidebar (280 px), under the close button (y 75), left of it.
    let (x0, x1, y0) = (560, 2440.min(shot.width()), 150);
    // The background: the column's most common colour.
    let mut counts = std::collections::HashMap::<[u8; 3], u32>::new();
    for y in y0..shot.height() {
        for x in x0..x1 {
            let p = shot.get_pixel(x, y).0;
            *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    let bg = counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(c, _)| c.map(f32::from))
        .expect("a frame");
    // Each disc's fill (`Avatar`: `colour_of(name)` as hsl), in 0-255 sRGB.
    let fills: Vec<[f32; 3]> = avatars
        .iter()
        .map(|name| {
            let (h, s, l) = dilla_desktop_ui::components::avatar::colour_of(name);
            let c: gpui::Rgba = gpui::hsla(
                f32::from(h) / 360.0,
                f32::from(s) / 100.0,
                f32::from(l) / 100.0,
                1.0,
            )
            .into();
            [c.r * 255.0, c.g * 255.0, c.b * 255.0]
        })
        .collect();
    // On the line from the background to a disc's fill: the fill itself, or its anti-aliased edge.
    let on_disc = |p: [f32; 3]| {
        fills.iter().any(|f| {
            let k = (0..3)
                .max_by(|&a, &b| (f[a] - bg[a]).abs().total_cmp(&(f[b] - bg[b]).abs()))
                .unwrap();
            let t = (p[k] - bg[k]) / (f[k] - bg[k]);
            (-0.05..=1.05).contains(&t)
                && (0..3).all(|c| (bg[c] + t * (f[c] - bg[c]) - p[c]).abs() <= 8.0)
        })
    };
    let mut ink = Vec::new();
    for y in y0..shot.height() {
        for x in x0..x1 {
            let p = shot.get_pixel(x, y).0;
            if p[..3].iter().any(|&c| c > 96)
                && !masked(x, y)
                && !on_disc([p[0], p[1], p[2]].map(f32::from))
            {
                ink.push((x, y));
            }
        }
    }
    ink
}

/// Every text of Settings -> Privacy is in the text mask: its rows' names, state lines, notes and Compare buttons report
/// their line boxes, in `trust/privacy` and in `trust/privacy-changed` (the danger "Identity changed"). The rows' key and
/// body text were once bare GPUI text children, which report none, so their glyphs were compared as chrome and macOS
/// failed the Linux goldens' chrome gate (0.74 %, allowed 0.4 %).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the headless renderer is Linux and macOS only"
)]
fn privacy_text_is_masked() {
    for fixture in ["trust/privacy", "trust/privacy-changed"] {
        let ink = unmasked_ink(fixture, &["Björn", "Lin", "Mira"], |_| {});
        assert!(
            ink.is_empty(),
            "{fixture}: {} bright pixels outside every text line box, first {:?}",
            ink.len(),
            &ink[..ink.len().min(5)]
        );
    }
}
/// The trust screens' frames do not depend on the host's fonts: with DejaVu Sans as the only system face
/// (`one_system_font`, the face the CI runner resolves) each frame still equals its golden. The Privacy rows' body text,
/// key and toned states, and the comparison's instructions, once named no family, so GPUI drew them in the host's
/// `.SystemUIFont` fallback (Adwaita Sans on the machine that blessed them, DejaVu Sans on the CI runner): their width
/// moved every control column and the goldens failed on CI only.
// Linux only: `one_system_font` searches /usr/share/fonts, which macOS and Windows do not have.
#[cfg(target_os = "linux")]
#[test]
fn native_trust_screens_do_not_depend_on_system_fonts() {
    let conf = dilla_parity::screen::one_system_font();
    let env = [("FONTCONFIG_FILE", conf.as_str())];
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures");
    for (fixture, golden) in [
        ("trust/privacy", "privacy-section"),
        ("trust/privacy-changed", "privacy-changed"),
        ("dms/identity-changed", "dms-identity-changed"),
    ] {
        dilla_parity::screen::assert_native_screen_with(
            &fixtures.join(format!("{fixture}.json")),
            golden,
            &env,
            "one-system-font",
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{fixture} with DejaVu Sans the only system font: {e}"));
    }
    dilla_parity::screen::assert_native_screen_with(
        &fixtures.join("trust/privacy-compare.json"),
        "privacy-compare",
        &env,
        "one-system-font",
        |app| {
            app.click("privacy-compare-2");
            app.wait_for("safety-compare-dialog", std::time::Duration::from_secs(10));
        },
    )
    .unwrap_or_else(|e| panic!("trust/privacy-compare with DejaVu Sans the only system font: {e}"));
}

/// Settings -> Privacy (`trust/privacy`): Björn verified with his compared key, Lin and Mira first seen here, each with
/// Compare.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_privacy_section() {
    native_trust("trust/privacy", "privacy-section");
}

/// Settings -> Privacy with Mira's identity changed (`trust/privacy-changed`): her row is the alert that cannot be
/// dismissed, with its Compare; Björn verified, Lin first seen.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_privacy_changed() {
    native_trust("trust/privacy-changed", "privacy-changed");
}

/// The DM with Mira after her identity changed (`dms/identity-changed`): the alert over the log and the composer paused
/// with `privacy.changed` (Task 2c: the composer reads the trust gate, `composing::Blocked::Trust`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_dms_identity_changed() {
    native_trust("dms/identity-changed", "dms-identity-changed");
}

/// Task 2c: Settings -> Safety numbers (Privacy until settings redesign Task 12) opens the comparison in the running app.
/// The settings host replaces the shell, so it draws the compare dialog itself: clicking a row's Compare
/// (`trust/privacy`, Björn's) shows `safety-compare-dialog`.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the headless renderer is Linux and macOS only"
)]
fn compare_opens_from_settings_safety_numbers() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/trust/privacy.json");
    let mut app = dilla_parity::Driver::launch_fixture(&fixture, None, &[]);
    app.wait_idle();
    assert!(
        app.element("safety-compare-dialog").is_none(),
        "no comparison before the click"
    );
    app.click("privacy-compare-0");
    app.wait_idle();
    app.wait_for("safety-compare-dialog", std::time::Duration::from_secs(10));
    // Escape closes the comparison, not the settings under it.
    app.press("escape");
    app.rest();
    app.wait_idle();
    assert!(
        app.element("safety-compare-dialog").is_none(),
        "Escape closed the comparison"
    );
    assert!(
        app.element("privacy-compare-0").is_some(),
        "the settings stay open on Safety numbers"
    );
}

/// Settings -> Privacy with Mira's identity changed (`trust/privacy-compare`, the verdicts of `trust/privacy-changed`),
/// and the comparison her alert's Compare opens over the settings: her changed state and the fixture's fictional keys.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_privacy_compare() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/trust/privacy-compare.json");
    let report = dilla_parity::screen::assert_native_screen(&path, "privacy-compare", |app| {
        // Björn, Lin, Mira (by name): Mira's alert holds row 2's Compare.
        app.click("privacy-compare-2");
        app.wait_for("safety-compare-dialog", std::time::Duration::from_secs(10));
    })
    .unwrap_or_else(|e| panic!("trust/privacy-compare differs from its golden shot: {e}"));
    assert!(report.text_lines > 0);
    println!(
        "SCREEN native/privacy-compare: {} text lines, chrome {:.4} %",
        report.text_lines, report.chrome_pct
    );
}

/// The bounds of the element drawn with debug selector `selector`.
fn bounds(
    cx: &mut VisualTestContext,
    selector: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(selector)
}

/// Desktop polish 1 Task 4 (D10), on the settings redesign's rows (Task 12): Settings -> Safety numbers draws each
/// contact as one row of one card: the avatar, the name with its one state (a tag on the name's line; Unlisted, a
/// sentence, the reason under it), and Compare in the control slot on the right. The rows touch (only the card's 1px
/// hairline between them) and stay within the settings column's 720px. (That no row carries the public key is
/// `screens::dms::privacy`'s `no_row_shows_a_key`.)
#[gpui::test]
fn each_contact_is_one_row_with_one_state(cx: &mut TestAppContext) {
    let mut verified = contact(1, "Ada");
    verified.verified = true;
    let first_seen = contact(2, "Bo");
    let mut changed = contact(3, "Cy");
    changed.changed_umk = Some("cc".repeat(32));
    let mut unlisted = contact(4, "Di");
    unlisted.unlisted = true;
    let mut not_shared = contact(5, "Ed");
    not_shared.shared = false;
    let (_host, cx) = host(
        cx,
        state_with(vec![verified, first_seen, changed, unlisted, not_shared]),
    );
    cx.simulate_resize(gpui::size(px(1400.0), px(900.0)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();

    const ROWS: [&str; 5] = ["trust-0", "trust-1", "trust-2", "trust-3", "trust-4"];
    const AVATARS: [&str; 5] = [
        "trust-0-avatar",
        "trust-1-avatar",
        "trust-2-avatar",
        "trust-3-avatar",
        "trust-4-avatar",
    ];
    // The row's text column: the name's line, then its hint or reason.
    const NAMES: [&str; 5] = [
        "settings-row-trust-0-text",
        "settings-row-trust-1-text",
        "settings-row-trust-2-text",
        "settings-row-trust-3-text",
        "settings-row-trust-4-text",
    ];
    // The state: a tag on the name's line, or (Unlisted, row 3) the reason under the name.
    const STATES: [&str; 5] = [
        "settings-row-trust-0-tag",
        "settings-row-trust-1-tag",
        "settings-row-trust-2-tag",
        "settings-row-trust-3-hint",
        "settings-row-trust-4-tag",
    ];
    const COMPARES: [&str; 5] = [
        "trust-0-compare",
        "trust-1-compare",
        "trust-2-compare",
        "trust-3-compare",
        "trust-4-compare",
    ];
    // Verified, first seen and changed (a key to compare) have Compare; unlisted and not shared have none.
    let has_compare = [true, true, true, false, false];
    let mut previous_bottom = None;
    for i in 0..5 {
        let row = bounds(cx, ROWS[i]).unwrap_or_else(|| panic!("row {i}"));
        let avatar = bounds(cx, AVATARS[i]).unwrap_or_else(|| panic!("row {i}'s avatar"));
        let name = bounds(cx, NAMES[i]).unwrap_or_else(|| panic!("row {i}'s name"));
        let state = bounds(cx, STATES[i]).unwrap_or_else(|| panic!("row {i}'s state line"));
        assert!(
            row.size.width <= px(720.0),
            "row {i} is within the 720px column"
        );
        assert!(
            avatar.right() <= name.left(),
            "row {i}: the avatar left of the name"
        );
        assert!(
            state.top() >= name.top() && state.bottom() <= name.bottom(),
            "row {i}: the state in the name's text column"
        );
        if i == 3 {
            assert!(
                state.top() > name.top(),
                "row {i}: the unlisted reason under the name"
            );
        } else {
            assert!(
                state.left() > name.left(),
                "row {i}: the tag after the name, on its line"
            );
        }
        assert!(
            state.size.height < px(2.0 * 11.0 * 1.2),
            "row {i}: one state line, not a paragraph ({:?})",
            state.size.height
        );
        if let Some(bottom) = previous_bottom {
            assert!(
                row.top() >= bottom && row.top() - bottom <= px(1.0),
                "row {i} touches the row above it, but for the card's hairline (one group)"
            );
        }
        previous_bottom = Some(row.bottom());
        match bounds(cx, COMPARES[i]) {
            Some(compare) => {
                assert!(has_compare[i], "row {i} has no Compare");
                assert!(compare.left() > state.right() && compare.left() >= name.right());
                assert!(
                    row.right() - compare.right() <= px(17.0),
                    "row {i}: Compare in the control slot on the right"
                );
            }
            None => assert!(!has_compare[i], "row {i} has Compare"),
        }
    }
}

/// D10: the changed-identity alert draws the shield glyph (not the danger banner's x), and a separator stands between
/// the bold name and the copy, so the two never run together.
#[gpui::test]
fn the_trust_alert_uses_the_shield(cx: &mut TestAppContext) {
    struct Alert;
    impl Render for Alert {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(900.0))
                .child(dilla_desktop_ui::components::dms::TrustAlert::new(
                    "alert",
                    "Mira",
                    "This contact’s safety number changed, but no device list shows the new key.",
                ))
        }
    }
    install(cx);
    let (_view, cx) = cx.add_window_view(|_, _| Alert);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        bounds(cx, "trust-alert-glyph-shield").is_some(),
        "the alert's glyph is the shield"
    );
    assert!(bounds(cx, "trust-alert-glyph-x").is_none(), "not the x");
    let name = bounds(cx, "trust-alert-name").expect("the bold name");
    let sep = bounds(cx, "trust-alert-sep").expect("a separator");
    let copy = bounds(cx, "trust-alert-copy").expect("the copy");
    assert!(name.right() < sep.left(), "a gap after the name");
    assert!(sep.right() < copy.left(), "a gap before the copy");
}

/// D10: the banner that ships with a key to compare (`TrustAlert::sentence`, "{name}’s safety number changed. Compare
/// before sending.") draws the shield too, and no separate bold name or separator: its copy names the contact.
#[gpui::test]
fn the_sentence_alert_uses_the_shield_and_no_separate_name(cx: &mut TestAppContext) {
    struct Alert;
    impl Render for Alert {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(900.0))
                .child(dilla_desktop_ui::components::dms::TrustAlert::sentence(
                    "alert",
                    dilla_desktop::strings::tf("privacy.changedAlert", &[("name", "Mira")]),
                ))
        }
    }
    install(cx);
    let (_view, cx) = cx.add_window_view(|_, _| Alert);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        bounds(cx, "trust-alert-glyph-shield").is_some(),
        "the alert's glyph is the shield"
    );
    assert!(bounds(cx, "trust-alert-glyph-x").is_none(), "not the x");
    assert!(bounds(cx, "trust-alert-copy").is_some(), "the copy");
    assert!(bounds(cx, "trust-alert-name").is_none(), "no separate name");
    assert!(bounds(cx, "trust-alert-sep").is_none(), "no separator");
}

/// Review I1: a changed contact with no key to compare (shared, so no Compare and no not-shared note) still says why under
/// its one state line: `privacy.changedNoKey` as the row's secondary line, not a dead end. Other rows have no such line.
#[gpui::test]
fn a_changed_contact_without_a_key_says_why(cx: &mut TestAppContext) {
    let mut no_key = contact(1, "Ada");
    no_key.blocked = Some(dilla_client::state::trust::TrustBlock::UmkChanged);
    let mut with_key = contact(2, "Bo");
    with_key.changed_umk = Some("cc".repeat(32));
    let (_host, cx) = host(cx, state_with(vec![no_key, with_key]));
    cx.simulate_resize(gpui::size(px(1400.0), px(900.0)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    let state = bounds(cx, "settings-row-trust-0-tag").expect("row 0's state");
    let detail = bounds(cx, "settings-row-trust-0-hint")
        .expect("row 0 says why there is nothing to compare");
    assert!(
        detail.top() >= state.bottom(),
        "the reason sits under the state"
    );
    assert!(
        state.size.height < px(2.0 * 11.0 * 1.2),
        "the state stays one line"
    );
    assert!(
        bounds(cx, "trust-0-compare").is_none(),
        "no Compare without a key"
    );
    assert!(
        bounds(cx, "trust-1-compare").is_some(),
        "Compare with a key"
    );
    assert!(
        bounds(cx, "settings-row-trust-1-hint").is_none(),
        "a row with Compare needs no reason"
    );
}

/// Batch 4 (T15): Settings -> Privacy lists the people this device blocked, by name, each with Unblock, under the title
/// and the note that the list stays here; with nobody blocked it says so.
#[gpui::test]
fn the_privacy_section_lists_blocked_people_and_unblocks(cx: &mut TestAppContext) {
    use dilla_client::state::{Community, CommunityId};
    let c = CommunityId([7; 16]);
    let member = |n: u8, name: &str| Member {
        user_id: UserId([n; 16]),
        username: name.to_lowercase(),
        display: name.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    };
    let mut state = state_with(Vec::new());
    state.communities.push(Community {
        id: c,
        name: "crew".into(),
        owner: UserId([1; 16]),
        policy_version: 0,
    });
    state
        .members
        .insert(c, vec![member(2, "Mira"), member(3, "Ada")]);
    // Nobody blocked: the empty line, no rows.
    let (_, vcx) = host(cx, state.clone());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("blocked-empty").is_some());
    assert!(vcx.debug_bounds("blocked-0-unblock").is_none());
    // Two blocked: a row each, by name (Ada before Mira), each with Unblock, and no empty line.
    state.blocked.insert(UserId([2; 16]));
    state.blocked.insert(UserId([3; 16]));
    assert_eq!(
        privacy::blocked_people(&state)
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["Ada", "Mira"]
    );
    let (_, vcx) = host(cx, state);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("blocked-empty").is_none());
    let first = vcx
        .debug_bounds("blocked-0-unblock")
        .expect("Unblock on Ada");
    let second = vcx
        .debug_bounds("blocked-1-unblock")
        .expect("Unblock on Mira");
    assert!(first.top() < second.top(), "the rows are in name order");
}

/// Task 9: Settings > Privacy > Link previews. With a source of previews the row is there, the switch is off by default,
/// the help says what a preview costs, and turning it on reaches the source; with none (a fixture) the row is not drawn.
#[gpui::test]
fn link_previews_are_off_by_default_and_the_switch_says_why(cx: &mut TestAppContext) {
    use dilla_desktop::screens::messages::previews::{PreviewSource, set_test_source};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Switch(Cell<bool>);
    struct Src(Rc<Switch>);

    impl PreviewSource for Src {
        fn enabled(&self) -> bool {
            self.0.0.get()
        }
        fn set_enabled(&self, on: bool) {
            self.0.0.set(on);
        }
        fn own_host(&self) -> String {
            String::new()
        }
        fn want(
            &self,
            _: String,
        ) -> tokio::sync::watch::Receiver<
            Option<Option<dilla_client::features::preview::LinkPreview>>,
        > {
            tokio::sync::watch::channel(Some(None)).1
        }
    }

    // The copy is the spec's, word for word: the site sees the sender's address.
    assert_eq!(
        dilla_desktop::strings::t("previews.settingHelp"),
        "Show a preview of links you write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it."
    );
    let (_host, vcx) = host(cx, state_with(vec![contact(1, "Ada")]));
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("privacy-link-previews").is_none(),
        "no source of previews, no row"
    );
    let switch = Rc::new(Switch(Cell::new(false)));
    set_test_source(Some(Rc::new(Src(switch.clone()))));
    vcx.update(|_, cx| cx.refresh_windows());
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("privacy-link-previews").is_some(),
        "the row is drawn"
    );
    assert!(!switch.0.get(), "off until the person turns it on");
    let toggle = vcx
        .debug_bounds("privacy-link-previews-toggle")
        .expect("the switch");
    vcx.simulate_click(toggle.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(switch.0.get(), "the switch reached the setting");
    set_test_source(None);
}
