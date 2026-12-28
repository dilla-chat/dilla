//! Task 9's parity, behaviour and keyboard tests for the messages area (standard procedure S4-S6).
//!
//! - `parity_messages_*`: one per fixture of `parity/fixtures/messages/`, each the GPUI frame against its reference, a
//!   stored shot of the retired web client. A failure whose cause is another area's component carries `#[ignore = "shared component
//!   parity (T6c)"]` and the cause beside it;
//! - the slow-mode and announcement logic of e2e/web/slowmode-announce.spec.ts runs without a host (the link rule is a
//!   client test, `dilla-client/tests/messages.rs`);
//! - the keyboard tests drive the automation build on a fixture (`--features automation`).

mod support;

use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, DeviceId, MessageId,
    TimelineItem, TimelineItemState, UserId,
};
use dilla_desktop::screens::messages::body;
use dilla_desktop::screens::messages::composing::{self, Blocked};
use dilla_desktop::screens::messages::markdown::{Body, Pill, parse_markdown};
use dilla_desktop::screens::messages::slow;

fn channel(mode: u8, slowmode: u32) -> Channel {
    Channel {
        id: ChannelId([1; 16]),
        community_id: CommunityId([2; 16]),
        kind: 0,
        mode,
        name: "news".into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode,
        text_group_id: None,
        group: ChannelGroupState::Active,
        private: false,
    }
}

fn post(own: bool, state: TimelineItemState, ts: u64) -> TimelineItem {
    TimelineItem {
        provenance: Default::default(),
        previews: Vec::new(),
        key: format!("s{ts}"),
        state,
        reason: String::new(),
        sender_user: Some(UserId([9; 16])),
        sender_device: Some(DeviceId([9; 16])),
        own,
        bot: false,
        ts,
        body: "x".into(),
        msg_id: Some(MessageId([ts as u8; 16])),
        seq: (state != TimelineItemState::Pending).then_some(ts),
        edited: false,
        reply: None,
        reactions: Vec::new(),
        pinned: false,
        attachments: Vec::new(),
        mention: false,
        actions: Vec::new(),
    }
}

/// Task 2 fix round 1: the pins dialog draws a pin's time in the zone the log draws its message in, the clock's. Under a
/// fixture's frozen clock that is UTC whatever the OS zone, so the dialog and the log both say 11:08 for the same message
/// (the dialog read the OS zone before, and said 12:08 on a UTC+1 host). Run under `TZ=Asia/Tokyo` it fails without the
/// fix.
#[test]
fn a_pins_time_is_the_logs_time_under_a_fixture_clock() {
    use dilla_desktop::screens::shell::Clock;
    // 2026-11-12 11:08:50 UTC, the messages/pins fixture's message, read at its clock.
    let ts = 1_794_481_730;
    let clock = Clock::Fixed {
        now: 1_794_481_738,
        utc: true,
    };
    let pin = dilla_desktop::screens::messages::dialogs::pin_time(ts, clock);
    assert_eq!(
        pin, "11:08",
        "the fixture clock's zone (UTC), not the OS zone"
    );
    let mut item = post(false, TimelineItemState::Ok, ts);
    item.body = "rope".into();
    let row = dilla_desktop::screens::timeline::spoken_item(
        &AppState::default(),
        &[],
        CommunityId([2; 16]),
        &item,
        clock,
        false,
    );
    assert!(
        row.contains(&format!(", {pin}: ")),
        "the log reads the same time: {row}"
    );
}

/// e2e/web/slowmode-announce.spec.ts: the composer waits out the channel's slow mode after the own post, a post made
/// meanwhile is queued, the countdown reads as the web reads it, and an announcement channel is read-only for a person
/// who may not post there.
#[test]
fn slow_mode_wait_queue_and_announcement_read_only() {
    // The wait runs from the own stored post and counts down as `m:ss`.
    let now = 1_000_000;
    let ch = channel(0, 30);
    let items = [post(true, TimelineItemState::Ok, now - 10)];
    let wait = composing::slow_state(&ch, &items, None, false, now * 1000);
    assert_eq!(wait.until_ms, (now + 20) * 1000);
    assert!(!wait.queued);
    assert_eq!(
        slow::format_wait(i64::try_from(wait.until_ms).unwrap() - (now * 1000) as i64),
        "0:20"
    );
    // A send made meanwhile sits in the outbox: the line says it is queued.
    let queued = [
        items[0].clone(),
        post(true, TimelineItemState::Pending, now - 1),
    ];
    assert!(composing::slow_state(&ch, &queued, None, false, now * 1000).queued);
    // A person who bypasses slow mode does not wait.
    assert_eq!(
        composing::slow_state(&ch, &items, None, true, now * 1000).until_ms,
        0
    );
    // The wait is over: nothing is shown, nothing is queued.
    assert_eq!(
        composing::slow_state(&ch, &items, None, false, (now + 21) * 1000),
        composing::Slow::default()
    );
    // The countdown is spoken by the minute, then every ten seconds.
    assert_eq!(slow::spoken_step(61_000), "m2");
    assert_eq!(slow::spoken_step(20_000), "s2");

    // An announcement channel: only a person the server lets post may; everyone else gets the read-only line.
    let mut state = AppState::default();
    state.communities.push(Community {
        id: CommunityId([2; 16]),
        name: "S".into(),
        owner: UserId([7; 16]),
        policy_version: 1,
    });
    state.account.user_id = Some(UserId([8; 16]));
    let news = channel(1, 0);
    assert_eq!(composing::may_send(&state, &news), Err(Blocked::ReadOnly));
    assert_eq!(
        dilla_desktop::strings::tf("announce.readOnly", &[("name", "news")]),
        "Only some people can post in #news."
    );
    assert_eq!(composing::may_send(&state, &channel(0, 0)), Ok(()));
}

/// MessageItem.markdown.test.tsx: a body is drawn from its markdown, code never turns into a pill or a link, and the
/// fenced block gets a header with the language and the line count.
#[test]
fn a_body_is_drawn_from_its_markdown() {
    let pill = |t: &str| Pill {
        label: format!("@{}", &t[..t.len().min(3)]),
        me: false,
        broadcast: false,
        user: None,
        channel: None,
    };
    let body_of = |s: &str| {
        parse_markdown(
            s,
            &pill,
            &dilla_desktop::screens::messages::markdown::no_emoji,
        )
    };
    assert!(matches!(&body_of("**x**")[0], Body::Strong(_)));
    assert!(matches!(&body_of("`<@everyone>`")[0], Body::Code(c) if c == "<@everyone>"));
    assert!(matches!(&body_of("hi <@everyone>")[1], Body::Mention(p) if p.label == "@eve"));
    // Every row height follows its content: a code card is taller than the text line it replaces.
    let one = body::layout(
        &body_of("a"),
        400.0,
        dilla_desktop_ui::tokens::color::FG_BODY,
    )
    .height;
    let card = body::layout(
        &body_of("```yaml\na: 1\nb: 2\n```"),
        400.0,
        dilla_desktop_ui::tokens::color::FG_BODY,
    )
    .height;
    assert!(card > 2.0 * one);
}

#[cfg(feature = "automation")]
mod driven {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use dilla_parity::Driver;
    use dilla_parity::screen::assert_screen;

    // Only the automation build draws the fixtures, so the paths live with it (a build without the feature has no use
    // for them: clippy's dead_code otherwise).
    fn parity() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity")
    }

    fn fixture(name: &str) -> PathBuf {
        parity()
            .join("fixtures/messages")
            .join(format!("{name}.json"))
    }

    /// The parity of a fixture against its committed reference. A test with a reason after `ignore` is a measured gap
    /// that is not closed yet; its numbers are in the reason.
    macro_rules! parity {
        ($($test:ident => $name:literal $(, ignore $why:literal)?;)*) => {$(
            #[test]
            #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
            $(#[cfg_attr(any(target_os = "linux", target_os = "macos"), ignore = $why)])?  // elsewhere the line above already ignores it
            fn $test() {
                assert_screen(&fixture($name)).unwrap_or_else(|f| panic!("{f}"));
            }
        )*};
    }

    parity! {
        parity_messages_conversation_actions => "conversation-actions";
        parity_messages_conversation_actions_b => "conversation-actions-b";
        parity_messages_edit => "edit";
        parity_messages_edit_b => "edit-b";
        parity_messages_mention => "mention";
        parity_messages_mention_b => "mention-b";
        parity_messages_code_block => "code-block";
        parity_messages_code_block_b => "code-block-b";
        parity_messages_moderate_remove => "moderate-remove";
        parity_messages_moderate_remove_b => "moderate-remove-b";
        parity_messages_slow_mode => "slow-mode";
        parity_messages_slow_mode_b => "slow-mode-b";
        parity_messages_log_earlier => "log-earlier";
        parity_messages_log_earlier_b => "log-earlier-b";
        // Task 19b: the log at the compact density (`"density": "compact"`, the web shot with `data-density="compact"`).
        parity_messages_compact => "compact";
        // Task 34: the composer foot's typing line, for one person and for several (`world.typing`).
        parity_messages_typing => "typing";
        parity_messages_typing_several => "typing-several";
        // Task 42: the reply action on a hovered row puts the reply chip over the composer.
        parity_messages_reply_compose => "reply-compose";
        parity_messages_reply_compose_b => "reply-compose-b";
    }

    /// A GPUI-only reference (`native/messages-pins`, the docs' pins dialog): #general's row menu → pinned opens "Pinned
    /// in #general" with Mira's packing list, go to message and unpin. The web shooter has no frame of the open dialog.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_pins() {
        dilla_parity::screen::assert_native_screen(&fixture("pins"), "messages-pins", |app| {
            // The row takes the focus, the keyboard opens its menu with the focus on its first item (Mark as read);
            // six Downs pass Mute and the four notify modes to Pinned messages, and Enter opens the dialog.
            app.click("channel-general");
            app.press("shift-f10");
            app.wait_idle();
            for _ in 0..6 {
                app.press("down");
            }
            app.press("enter");
            app.wait_idle();
        })
        .unwrap_or_else(|e| panic!("messages/pins differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-selection`, the docs' text selection): a drag from the middle of Ada's first
    /// message to the middle of Björn's second, then a right-click on the selection: the highlight over both messages and
    /// the message menu with Copy and Copy text.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_selection() {
        dilla_parity::screen::assert_native_screen_focused(
            &fixture("selection"),
            "messages-selection",
            |app| {
                app.rest();
                app.select_text("s1", 6, "s2", 6);
                app.right_click_text("s2", 3);
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| panic!("messages/selection differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-webhook-post`, the docs' webhook post): the pinned Bot's post that ends in a
    /// webhook label reads "via webhook CI" in its head, with the label line gone from its text. No avatar is fetched (the
    /// fixture has no instance), so the row shows the Bot's placeholder.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_webhook_post() {
        dilla_parity::screen::assert_native_screen(
            &fixture("webhook-post"),
            "messages-webhook-post",
            |_| {},
        )
        .unwrap_or_else(|e| panic!("messages/webhook-post differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-release-post`, the docs' release post): the Bot's post of a release's notes
    /// (`docs/deploy/releases/v0.1.0-gpui14.md`) drawn with its headings, lists and code in the message column.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn parity_messages_release_post() {
        dilla_parity::screen::assert_native_screen(
            &fixture("release-post"),
            "messages-release-post",
            |app| {
                // The log opens at its newest message. Scrolled to the top of the post and then 700 px down, the shot
                // opens mid-paragraph, in the paragraph above the "Before you upgrade" list, and shows the list's items
                // (some wrapped onto a line that starts with a code span).
                app.scroll("message-log", 100_000.0);
                app.scroll("message-log", -700.0);
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| panic!("messages/release-post differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-new-divider`): the channel opened with its read marker after Mira's third
    /// message, so the accent "NEW MESSAGES" rule sits above Björn's, the first of someone else's after it (Ada's own message
    /// at 4 does not open it).
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_new_divider() {
        dilla_parity::screen::assert_native_screen(
            &fixture("new-divider"),
            "messages-new-divider",
            |_| {},
        )
        .unwrap_or_else(|e| panic!("messages/new-divider differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-blocked-collapsed`, batch 4): Björn is blocked on this device, so each of his
    /// two messages is one line, "Blocked message — show", and Mira's and Ada's are drawn as before.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_blocked_collapsed() {
        dilla_parity::screen::assert_native_screen(
            &fixture("blocked-collapsed"),
            "messages-blocked-collapsed",
            |_| {},
        )
        .unwrap_or_else(|e| panic!("messages/blocked-collapsed differs from its golden shot: {e}"));
    }

    /// A GPUI-only reference (`native/messages-shared-history`, Part C wave 4): Björn's two messages were shared by Mira, so
    /// each head reads "Shared by Mira"; the one line "Some earlier messages weren’t shared" marks the gap after them, and
    /// Mira's and Ada's live messages follow as before.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_shared_history() {
        dilla_parity::screen::assert_native_screen(
            &fixture("shared-history"),
            "messages-shared-history",
            |_| {},
        )
        .unwrap_or_else(|e| panic!("messages/shared-history differs from its golden shot: {e}"));
    }

    /// A press on a collapsed row shows that message only: its row grows to its text's height, and the blocked person's
    /// other message stays one line.
    #[test]
    fn a_press_shows_one_blocked_message_only() {
        let mut d = launch("blocked-collapsed");
        // Rows: m1..m7 (0..6); Björn's are m5 and m7 (4 and 6).
        let height =
            |d: &mut Driver, row: usize| d.element(&format!("message-row-{row}")).unwrap().height;
        let (one_line, other) = (height(&mut d, 4), height(&mut d, 6));
        assert_eq!(one_line, other, "both blocked messages are one line");
        assert!(
            height(&mut d, 3) > one_line,
            "an ordinary message is taller"
        );
        d.click("message-row-4");
        d.wait_idle();
        assert!(height(&mut d, 4) > one_line, "the pressed message is shown");
        assert_eq!(height(&mut d, 6), other, "the other stays collapsed");
    }

    fn launch(name: &str) -> Driver {
        let path = fixture(name);
        let loaded = dilla_parity::fixture::load(&path, dilla_parity::Os::Linux).unwrap();
        let mut d = Driver::launch_fixture(&path, loaded.shot_path.as_deref(), &[]);
        d.wait_idle();
        d
    }

    /// The divider is in view in a short log: no pill. In a long log opened at its end, with the divider far above the
    /// viewport, the pill shows in the log's top edge, and pressing it brings the divider into view (and the pill goes).
    #[test]
    fn the_pill_shows_while_the_divider_is_out_of_view_and_jumps_to_it() {
        let mut d = launch("new-divider");
        assert!(d.element("jump-unread").is_none(), "the divider is in view");
        let mut d = launch("new-divider-long");
        let pill = d
            .element("jump-unread")
            .expect("the divider is above the viewport");
        assert!(
            pill.y < 40.0 + 45.0 + 16.0,
            "in the log's top edge: {pill:?}"
        );
        d.click("jump-unread");
        d.wait_idle();
        assert!(
            d.element("jump-unread").is_none(),
            "the divider is in view after the jump"
        );
    }

    /// Shift+PageUp does the pill's jump from the log's keyboard focus; plain PageUp only scrolls (the pill stays).
    #[test]
    fn shift_page_up_jumps_to_the_first_unread() {
        let mut d = launch("new-divider-long");
        assert!(d.element("jump-unread").is_some());
        d.click("message-row-39");
        d.wait_idle();
        d.press("pageup");
        d.wait_idle();
        assert!(
            d.element("jump-unread").is_some(),
            "PageUp scrolled a page, the divider is still far above"
        );
        d.press("shift-pageup");
        d.wait_idle();
        assert!(
            d.element("jump-unread").is_none(),
            "Shift+PageUp brought the divider into view"
        );
    }

    /// Saves the frame when `DILLA_SHOT_DIR` names a directory (for a person reading a failure).
    fn dump(d: &mut Driver, name: &str) {
        if let Ok(dir) = std::env::var("DILLA_SHOT_DIR") {
            let _ = d.screenshot().save(format!("{dir}/{name}.png"));
        }
    }

    /// Hovering a row paints its toolbar over the row's top edge: the frame changes inside the toolbar's box.
    #[test]
    fn hovering_a_row_shows_its_toolbar() {
        let mut d = launch("conversation-actions");
        let before = d.screenshot();
        d.hover("message-row-5");
        d.wait_idle();
        dump(&mut d, "hover");
        let bar = d
            .element("message-toolbar-5")
            .expect("the toolbar is laid out over the hovered row");
        let after = d.screenshot();
        let (x0, y0) = ((bar.x * 2.0) as u32, (bar.y * 2.0) as u32);
        let (x1, y1) = (
            x0 + (bar.width * 2.0) as u32,
            y0 + (bar.height * 2.0) as u32,
        );
        let changed = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
            .count();
        assert!(
            changed > 100,
            "the toolbar is painted once hovered ({changed} pixels changed)"
        );
    }

    /// How many pixels of `a` and `b` differ inside the device-pixel box (x0, y0, x1, y1).
    fn differing(
        a: &dilla_parity::RgbaImage,
        b: &dilla_parity::RgbaImage,
        (x0, y0, x1, y1): (u32, u32, u32, u32),
    ) -> usize {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
            .count()
    }

    /// The log (1280x800 at scale 2), right of the sidebar and between the header and the composer.
    const LOG: (u32, u32, u32, u32) = (700, 200, 2500, 1300);
    /// Over the composer's field: where the mention list floats.
    const OVER_COMPOSER: (u32, u32, u32, u32) = (1200, 1180, 2000, 1330);

    /// Up in an empty composer edits the newest own message; Escape cancels it.
    #[test]
    fn keyboard_up_edits_the_last_own_message_and_escape_cancels() {
        let mut d = launch("edit");
        let before = d.screenshot();
        d.click("composer");
        d.press("up");
        d.wait_idle();
        dump(&mut d, "up");
        let editing = d.screenshot();
        assert!(
            differing(&before, &editing, LOG) > 2000,
            "the editor replaces the row's body"
        );
        d.press("escape");
        d.wait_idle();
        let closed = d.screenshot();
        assert_eq!(
            differing(&before, &closed, LOG),
            0,
            "Escape closes the editor and the log is as it was"
        );
    }

    /// Task 6c: the composer's typed text is in the R13 text mask, as a line box exactly its glyphs' advance wide and a
    /// line tall at the field's text origin (the textarea draws it itself, so no `Line` reports it); nothing wider.
    #[test]
    fn typed_text_is_in_the_text_mask_as_its_line_box() {
        let mut d = launch("mention");
        let field = d.element("composer").expect("the composer field");
        let has_line = |d: &mut dilla_parity::Driver| {
            d.text_bounds().iter().any(|e| {
                (e.x - field.x).abs() < 0.01
                    && (e.y - field.y).abs() < 0.01
                    && (e.width - 10.0 * 13.0 * 0.6).abs() < 0.02
                    && (e.height - 20.0).abs() < 0.01
            })
        };
        assert!(!has_line(&mut d), "an empty composer reports no typed line");
        d.type_text("composer", "see you @b");
        d.wait_idle();
        assert!(
            has_line(&mut d),
            "the typed line `see you @b` (10 characters at 7.8px) is a text line at the field's origin: {:?}",
            d.text_bounds()
                .iter()
                .filter(|e| (e.y - field.y).abs() < 2.0)
                .map(|e| (e.x, e.y, e.width, e.height))
                .collect::<Vec<_>>()
        );
    }

    /// The mention list opens on `@`, takes Tab to choose, and Escape closes it.
    #[test]
    fn keyboard_mention_popup_choose_and_escape() {
        let mut d = launch("mention");
        let before = d.screenshot();
        d.type_text("composer", "see you @b");
        d.wait_idle();
        dump(&mut d, "mention");
        assert!(
            differing(&before, &d.screenshot(), OVER_COMPOSER) > 2000,
            "the list floats over the composer"
        );
        d.press("escape");
        d.wait_idle();
        assert_eq!(
            differing(&before, &d.screenshot(), OVER_COMPOSER),
            0,
            "Escape closes the list"
        );
        d.type_focused("j");
        d.wait_idle();
        assert_eq!(
            differing(&before, &d.screenshot(), OVER_COMPOSER),
            0,
            "the closed `@` stays closed while it is typed on"
        );
        // A new @ opens it again; Tab chooses and closes it.
        d.type_focused(" @b");
        d.wait_idle();
        assert!(differing(&before, &d.screenshot(), OVER_COMPOSER) > 2000);
        d.press("tab");
        d.wait_idle();
        assert_eq!(
            differing(&before, &d.screenshot(), OVER_COMPOSER),
            0,
            "Tab chooses and closes it"
        );
    }

    /// The channel list opens on `#`, Enter picks the line and the field reads `#general `, and Escape closes it.
    #[test]
    fn keyboard_channel_popup_choose_and_escape() {
        let mut d = launch("mention");
        let field = |d: &mut Driver| {
            d.a11y_tree()
                .find("MultilineTextInput", "message #general")
                .and_then(|n| n.value.clone())
                .unwrap_or_default()
        };
        assert!(d.element("channel-list").is_none());
        d.type_text("composer", "see #ge");
        d.wait_idle();
        assert!(d.element("channel-list").is_some(), "# opens the list");
        assert!(d.element("mention-list").is_none());
        d.press("enter");
        d.wait_idle();
        assert_eq!(field(&mut d), "see #general ");
        assert!(d.element("channel-list").is_none(), "a pick closes it");
        d.type_focused("#ge");
        d.wait_idle();
        assert!(d.element("channel-list").is_some());
        d.press("escape");
        d.wait_idle();
        assert!(d.element("channel-list").is_none(), "Escape closes it");
    }

    /// `:smi` offers the emoji list, Tab inserts the first match as the emoji itself and closes the list.
    #[test]
    fn typing_a_shortcode_offers_a_list_and_tab_inserts() {
        let mut d = launch("mention");
        let field = |d: &mut Driver| {
            d.a11y_tree()
                .find("MultilineTextInput", "message #general")
                .and_then(|n| n.value.clone())
                .unwrap_or_default()
        };
        assert!(d.element("emoji-list").is_none());
        d.type_text("composer", "hello :thumbsu");
        d.wait_idle();
        assert!(d.element("emoji-list").is_some(), ": opens the list");
        d.press("tab");
        d.wait_idle();
        assert!(d.element("emoji-list").is_none(), "Tab closes it");
        let text = field(&mut d);
        assert!(
            text.starts_with("hello ") && text.contains('\u{1F44D}') && !text.contains(':'),
            "the shortcode became its emoji: {text:?}"
        );
    }

    /// Each popup list carries its accessible name: `#` the channels, `@` the people.
    #[test]
    fn keyboard_popup_lists_carry_their_accessible_names() {
        let mut d = launch("mention");
        d.type_text("composer", "see #ge");
        d.wait_idle();
        let tree = d.a11y_tree();
        assert!(tree.has("ListBox", "channels to link"));
        assert!(!tree.has("ListBox", "people to mention"));
        d.press("escape");
        d.type_focused(" @b");
        d.wait_idle();
        let tree = d.a11y_tree();
        assert!(tree.has("ListBox", "people to mention"));
        assert!(!tree.has("ListBox", "channels to link"));
    }

    /// Tab walks the area in its order: the composer's field, then whatever follows it.
    #[test]
    fn keyboard_messages_focus_order() {
        let mut d = launch("conversation-actions");
        d.click("composer");
        assert_eq!(d.focused().as_deref(), Some("composer"));
    }

    /// Wire 10 (`native/messages-shortcodes`): ":pa" typed in the composer opens the shortcode list, Midgard's
    /// :party: first, then the Unicode emoji whose shortcodes start so.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_shortcodes() {
        dilla_parity::screen::assert_native_screen(
            &fixture("shortcodes"),
            "messages-shortcodes",
            |app| {
                app.wait_for("composer", Duration::from_secs(30));
                app.click("composer");
                app.wait_idle();
                app.type_focused(":pa");
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| panic!("native/messages-shortcodes differs from its golden shot: {e}"));
    }

    /// Wire 10 (`native/messages-spoiler`): two hidden spoilers, one inside a line and one a whole line, each a
    /// block with no glyph showing.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_spoiler() {
        dilla_parity::screen::assert_native_screen(
            &fixture("spoiler"),
            "messages-spoiler",
            |app| {
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| panic!("native/messages-spoiler differs from its golden shot: {e}"));
    }

    /// Wire 10 (`native/messages-spoiler-revealed`): a click on Mira's spoiler reveals it (its text drawn as the
    /// line's); Björn's stays hidden.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_spoiler_revealed() {
        dilla_parity::screen::assert_native_screen(
            &fixture("spoiler-revealed"),
            "messages-spoiler-revealed",
            |app| {
                app.wait_idle();
                // A hidden spoiler draws no text: it is the block right after the words before it on Mira's line.
                let before = app
                    .text_lines()
                    .into_iter()
                    .find(|l| l.text.contains("the boss in the last room is"))
                    .expect("Mira's line is laid out");
                let b = before.bounds;
                app.click_at(b.x + b.width + 24.0, b.y + b.height / 2.0);
                app.rest();
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| {
            panic!("native/messages-spoiler-revealed differs from its golden shot: {e}")
        });
    }

    /// Wire 10 (`native/messages-custom-emoji`): custom emoji inline on the text's baseline (Mira's line), a
    /// message of one emoji alone (Björn's; jumbo emoji are out of the spec's scope), and a removed emoji's fallback, `:troll:` (Ada's).
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_custom_emoji() {
        dilla_parity::screen::assert_native_screen(
            &fixture("custom-emoji"),
            "messages-custom-emoji",
            |app| {
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| {
            panic!("native/messages-custom-emoji differs from its golden shot: {e}")
        });
    }

    /// Wire 10 (`native/messages-custom-emoji-dm`): the other fallback: a server's emoji in a DM reads `:party:`,
    /// "custom emoji from another server".
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_custom_emoji_dm() {
        dilla_parity::screen::assert_native_screen(
            &fixture("custom-emoji-dm"),
            "messages-custom-emoji-dm",
            |app| {
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| {
            panic!("native/messages-custom-emoji-dm differs from its golden shot: {e}")
        });
    }

    /// Wire 10 (`native/messages-link-preview`): the sender's cards under two messages, one with its picture and
    /// one without.
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_link_preview() {
        dilla_parity::screen::assert_native_screen(
            &fixture("link-preview"),
            "messages-link-preview",
            |app| {
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| {
            panic!("native/messages-link-preview differs from its golden shot: {e}")
        });
    }

    /// Wire 10 (`native/messages-link-preview-draft`): a link typed in the composer gets its draft card above the
    /// field once the draft holds still (the fixture's source answers with the world's card).
    #[test]
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        ignore = "references are Linux and macOS only"
    )]
    fn native_messages_link_preview_draft() {
        dilla_parity::screen::assert_native_screen(
            &fixture("link-preview-draft"),
            "messages-link-preview-draft",
            |app| {
                app.wait_for("composer", Duration::from_secs(30));
                app.click("composer");
                app.wait_idle();
                app.type_focused("read this https://valheim.example.com/patch-notes");
                app.advance(700);
                app.wait_idle();
                // The card itself, so a re-recorded picture cannot lose it unnoticed: the sent card draws the title
                // once, the draft card a second time (a card has no automation probe to wait for by id).
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while app
                    .text_lines()
                    .iter()
                    .filter(|l| l.text == "Ashlands patch notes")
                    .count()
                    != 2
                {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the draft card did not appear within 5s"
                    );
                    std::thread::sleep(Duration::from_millis(100));
                }
            },
        )
        .unwrap_or_else(|e| {
            panic!("native/messages-link-preview-draft differs from its golden shot: {e}")
        });
    }
}

/// PageUp and PageDown are bound in the log's key context.
#[gpui::test]
fn keyboard_page_up_and_down_are_bound_in_the_log(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::timeline::{PageDown, PageUp};
    cx.update(|cx| {
        dilla_desktop::screens::messages::keys::bind(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let keys = |action: &dyn gpui::Action| -> Vec<String> {
            keymap
                .bindings_for_action(action)
                .map(|b| {
                    let k = b.keystrokes()[0].inner();
                    assert!(!k.modifiers.modified(), "a bare key");
                    k.key.clone()
                })
                .collect()
        };
        assert_eq!(keys(&PageUp), ["pageup"]);
        assert_eq!(keys(&PageDown), ["pagedown"]);
    });
}

/// Package 10a: a failed send's retry and discard and the timed-out composer, against a real dillad. The failure is the
/// instance's own refusal of a timed-out member's post (postpolicy.go: `E_FORBIDDEN` "member is timed out").
mod live {
    use std::time::Duration;

    use dilla_client::Client;
    use dilla_client::features::moderation::TimeoutLength;
    use dilla_client::state::{
        AppState, ChannelId, CommunityId, MessageId, TimelineItem, TimelineItemState, UserId,
    };
    use dilla_desktop::screens::messages::composing::{self, Blocked};
    use dilla_desktop::screens::messages::send_state;

    use super::support::world;

    const WITHIN: Duration = Duration::from_secs(30);

    /// The owner, Ada (a member) and their community's #general, both clients in its group.
    struct Room {
        host: world::Host,
        owner: Client,
        ada: Client,
        ada_id: UserId,
        community: CommunityId,
        general: ChannelId,
    }

    async fn room(tag: &'static str) -> Room {
        let host = tokio::task::spawn_blocking(move || world::start_host(tag, "127.0.0.1:0", None))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let olof = world::sign_up(&host, &invite, "olof", "Olof", tag).await;
        let ada = world::sign_up(&host, &invite, "ada", "Ada", tag).await;
        let (host, olof, ada, c) = tokio::task::spawn_blocking(move || {
            let c = world::community(&host, &olof, "crew", &[&ada]);
            world::clear_session(&olof);
            world::clear_session(&ada);
            (host, olof, ada, CommunityId(c))
        })
        .await
        .unwrap();
        let ada_id = UserId(ada.user_id);
        let (owner, ada) = (world::start(&olof).await, world::start(&ada).await);
        let mut general = None;
        for client in [&owner, &ada] {
            let s = world::wait_for(client, WITHIN, "#general", |s| {
                s.channel_named(c, "general").is_some()
                    && s.members.get(&c).is_some_and(|m| m.len() == 2)
            })
            .await;
            let ch = s.channel_named(c, "general").unwrap().id;
            client
                .open_channel(ch)
                .await
                .unwrap()
                .expect("opens #general");
            general = Some(ch);
        }
        Room {
            host,
            owner,
            ada,
            ada_id,
            community: c,
            general: general.unwrap(),
        }
    }

    fn item<'a>(s: &'a AppState, ch: ChannelId, body: &str) -> Option<&'a TimelineItem> {
        s.timelines
            .get(&ch)
            .and_then(|t| t.items.iter().find(|i| i.body == body))
    }

    /// The owner times Ada out; Ada's client reads her own timeout (the composer's advisory read).
    async fn time_out(r: &Room) -> u64 {
        r.owner
            .moderation()
            .timeout(r.community, r.ada_id, TimeoutLength::TenMinutes)
            .await
            .unwrap();
        let expires = r
            .ada
            .moderation()
            .timeout_of(r.community, r.ada_id)
            .await
            .unwrap()
            .expect("timed out");
        world::wait_for(&r.ada, WITHIN, "the own timeout", |s| {
            s.people
                .timeouts
                .get(&r.community)
                .and_then(|m| m.get(&r.ada_id))
                == Some(&expires)
        })
        .await;
        expires
    }

    /// Ada posts `body` while timed out: the instance refuses it, and her log holds it failed, with its reason under it
    /// and retry and discard offered.
    async fn refused(r: &Room, body: &str) -> MessageId {
        r.ada
            .send_text(r.general, body.to_owned())
            .await
            .unwrap()
            .expect("queued");
        let s = world::wait_for(&r.ada, WITHIN, "the refused send", |s| {
            item(s, r.general, body).is_some_and(|i| i.state == TimelineItemState::Failed)
        })
        .await;
        let failed = item(&s, r.general, body).unwrap();
        assert!(
            send_state::offers_retry(failed),
            "a failed send offers retry and discard"
        );
        assert!(!failed.reason.is_empty());
        assert_eq!(
            send_state::detail(failed).as_deref(),
            Some(failed.reason.as_str()),
            "its reason is shown under it"
        );
        failed.msg_id.unwrap()
    }

    async fn lift(r: &Room) {
        r.owner
            .moderation()
            .timeout(r.community, r.ada_id, TimeoutLength::Clear)
            .await
            .unwrap();
        r.ada
            .moderation()
            .timeout_of(r.community, r.ada_id)
            .await
            .unwrap();
    }

    /// e2e/web/timeout.spec.ts and MessageItem.tsx `retry`: a post the instance refused is failed on Ada's device; once
    /// her timeout is lifted, Retry sends that same message and the owner reads it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_failed_send_retries() {
        let r = room("p10a-retry").await;
        time_out(&r).await;
        let msg = refused(&r, "sent again").await;
        lift(&r).await;
        r.ada.messages().retry(msg).await.unwrap().unwrap();
        world::wait_for(&r.owner, WITHIN, "the retried message", |s| {
            item(s, r.general, "sent again").is_some_and(|i| i.state == TimelineItemState::Ok)
        })
        .await;
        let s = world::wait_for(&r.ada, WITHIN, "the stored retry", |s| {
            item(s, r.general, "sent again").is_some_and(|i| i.state == TimelineItemState::Ok)
        })
        .await;
        let sent = item(&s, r.general, "sent again").unwrap();
        assert_eq!(sent.msg_id, Some(msg), "the retry sends the same message");
        assert!(!send_state::offers_retry(sent));
        assert_eq!(
            s.timelines[&r.general]
                .items
                .iter()
                .filter(|i| i.body == "sent again")
                .count(),
            1
        );
    }

    /// MessageItem.tsx `pendingAction` (beta.5): Ada edits her message while she is timed out. The instance refuses the
    /// edit, so the message says "not saved" with retry and discard of the edit (not of the message); once the timeout is
    /// lifted, Retry sends the same edit and the owner reads the new text.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_failed_edit_is_not_saved_and_retries() {
        let r = room("p10a-fold").await;
        r.ada
            .send_text(r.general, "first words".to_owned())
            .await
            .unwrap()
            .expect("queued");
        let s = world::wait_for(&r.owner, WITHIN, "the message", |s| {
            item(s, r.general, "first words").is_some_and(|i| i.state == TimelineItemState::Ok)
        })
        .await;
        let msg = item(&s, r.general, "first words").unwrap().msg_id.unwrap();
        world::wait_for(&r.ada, WITHIN, "the stored message", |s| {
            item(s, r.general, "first words").is_some_and(|i| i.seq.is_some())
        })
        .await;
        time_out(&r).await;
        r.ada
            .messages()
            .edit(r.general, msg, "second words".to_owned())
            .await
            .unwrap()
            .unwrap();
        let s = world::wait_for(&r.ada, WITHIN, "the refused edit", |s| {
            item(s, r.general, "first words").is_some_and(|i| i.actions.iter().any(|a| a.failed))
        })
        .await;
        let row = item(&s, r.general, "first words").unwrap();
        let line = send_state::pending_line(row).expect("a pending line");
        assert_eq!(
            line.label,
            dilla_desktop::strings::t("shell.message.notSaved")
        );
        let fold = row.actions.iter().find(|a| a.failed).unwrap();
        assert_eq!(fold.kind, 1);
        assert_ne!(
            fold.msg_id, msg,
            "retry and discard take the edit's own row"
        );
        assert_eq!(
            line.actions,
            [
                send_state::LineAction::Retry(fold.msg_id),
                send_state::LineAction::Discard(fold.msg_id)
            ]
        );
        let fold = fold.msg_id;
        lift(&r).await;
        r.ada.messages().retry(fold).await.unwrap().unwrap();
        world::wait_for(&r.owner, WITHIN, "the retried edit", |s| {
            s.timelines.get(&r.general).is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.msg_id == Some(msg) && i.body == "second words" && i.edited)
            })
        })
        .await;
        world::wait_for(&r.ada, WITHIN, "the edit saved here", |s| {
            s.timelines.get(&r.general).is_some_and(|t| {
                t.items.iter().any(|i| {
                    i.msg_id == Some(msg) && i.actions.is_empty() && i.body == "second words"
                })
            })
        })
        .await;
    }

    /// MessageItem.tsx `discard`: the failed post leaves Ada's log and never reaches the owner.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn discard_removes_the_failed_message() {
        let r = room("p10a-discard").await;
        time_out(&r).await;
        let msg = refused(&r, "thrown away").await;
        r.ada.messages().discard(msg).await.unwrap().unwrap();
        world::wait_for(&r.ada, WITHIN, "the discarded row gone", |s| {
            item(s, r.general, "thrown away").is_none()
        })
        .await;
        // A second discard (a double click) calls nothing.
        r.ada.messages().discard(msg).await.unwrap().unwrap();
        lift(&r).await;
        r.ada
            .send_text(r.general, "after".to_owned())
            .await
            .unwrap()
            .expect("queued");
        let s = world::wait_for(&r.owner, WITHIN, "the next message", |s| {
            item(s, r.general, "after").is_some_and(|i| i.state == TimelineItemState::Ok)
        })
        .await;
        assert!(
            item(&s, r.general, "thrown away").is_none(),
            "a discarded post never reaches the community"
        );
    }

    /// Shell.tsx `timeoutReason`: a timed-out member's composer says until when (`shell.composer.timedOut`), in a text
    /// channel of that community only, and opens again when the timeout is lifted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn timed_out_member_sees_until() {
        let r = room("p10a-timed-out").await;
        let s = r.ada.state().borrow().clone();
        let ch = s.channel(r.general).unwrap().clone();
        assert_eq!(
            composing::blocked_at(&s, &ch, world::clock_now(&r.host)),
            None
        );
        let expires = time_out(&r).await;
        let s = r.ada.state().borrow().clone();
        assert_eq!(
            composing::blocked_at(&s, &ch, expires - 60),
            Some(Blocked::TimedOut(expires))
        );
        // Past the expiry the line goes by itself (Shell.tsx's expiry timer); a voice channel has no composer line.
        assert_eq!(composing::blocked_at(&s, &ch, expires), None);
        let mut voice = ch.clone();
        voice.kind = 1;
        assert_eq!(composing::timed_out(&s, &voice, expires - 60), None);
        let line = dilla_desktop::strings::tf(
            "shell.composer.timedOut",
            &[("time", &dilla_desktop::format::time(expires))],
        );
        assert!(line.starts_with("You cannot post messages in this community until "));
        lift(&r).await;
        let s = world::wait_for(&r.ada, WITHIN, "the lifted timeout", |s| {
            s.people
                .timeouts
                .get(&r.community)
                .is_none_or(|m| !m.contains_key(&r.ada_id))
        })
        .await;
        assert_eq!(composing::blocked_at(&s, &ch, expires - 60), None);
    }
}

/// Task 5: a hidden spoiler is revealed by a click, and by Enter on its tab stop (`messages/spoilers`: m1 holds one, m2
/// another server's emoji).
#[cfg(feature = "automation")]
mod spoiler_automation {
    use std::path::Path;

    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use dilla_desktop::screens::messages::ui;

    fn app(cx: &mut TestAppContext) -> &mut VisualTestContext {
        use dilla_desktop::app::{AppView, Launch};
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/messages/spoilers.json");
        let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the fixture loads");
        cx.update(dilla_desktop::install);
        let (_app, vcx) =
            cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
        vcx.run_until_parked();
        vcx
    }

    #[gpui::test]
    fn spoiler_reveals_on_click_and_enter(cx: &mut TestAppContext) {
        let vcx = app(cx);
        let hit = vcx
            .debug_bounds("message-spoiler-m1-0-0")
            .expect("a hidden spoiler has a press area");
        vcx.simulate_click(hit.center(), Modifiers::none());
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("message-spoiler-m1-0-0").is_none(),
            "a click revealed it"
        );
    }

    #[gpui::test]
    fn spoiler_reveals_from_the_keyboard(cx: &mut TestAppContext) {
        let vcx = app(cx);
        let hit = vcx
            .debug_bounds("message-spoiler-m1-0-0")
            .expect("a hidden spoiler has a press area");
        // Take the row, then Tab to the spoiler and press Enter.
        vcx.simulate_click(
            gpui::point(hit.origin.x - gpui::px(14.0), hit.center().y),
            Modifiers::none(),
        );
        let focused = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                ui::handle(window, cx)
                    .and_then(|ui| ui.read(cx).links.spoiler_focused("m1", window))
            })
        };
        let mut presses = 0;
        while focused(vcx).is_none() && presses < 8 {
            vcx.simulate_keystrokes("tab");
            vcx.run_until_parked();
            presses += 1;
        }
        assert_eq!(focused(vcx), Some(0), "Tab reaches the hidden spoiler");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("message-spoiler-m1-0-0").is_none());
    }

    #[gpui::test]
    fn custom_emoji_fallback_has_its_tooltip(cx: &mut TestAppContext) {
        let vcx = app(cx);
        let tip = vcx
            .debug_bounds("message-emoji-tip")
            .expect("another server's emoji is `:name:` with a tooltip target");
        assert!(tip.size.width > gpui::px(0.0));
    }
}

/// Task 9: link previews in the composer and under a message (spec § 5). The source of previews is a fake: the draft card
/// appears when its link settles and goes with its ×, a send never waits for a pending card, and a message's card is one
/// link with a menu. A receiver never fetches.
#[cfg(feature = "automation")]
mod link_preview_automation {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext};

    use dilla_client::features::preview::LinkPreview;
    use dilla_desktop::screens::messages::previews::{
        PreviewSource, SETTLE, set_test_source, take_sent,
    };
    use tokio::sync::watch;

    type Slot = watch::Sender<Option<Option<LinkPreview>>>;

    /// A source whose answers the test decides: `ready` links answer a card at once, the others stay pending.
    struct Fake {
        on: std::cell::Cell<bool>,
        ready: Vec<String>,
        asked: RefCell<Vec<String>>,
        held: RefCell<HashMap<String, Slot>>,
    }

    impl Fake {
        fn new(ready: &[&str]) -> Rc<Self> {
            Rc::new(Fake {
                on: std::cell::Cell::new(true),
                ready: ready.iter().map(|s| (*s).to_owned()).collect(),
                asked: RefCell::default(),
                held: RefCell::default(),
            })
        }
    }

    fn card(url: &str) -> LinkPreview {
        LinkPreview {
            url: url.into(),
            title: "A title".into(),
            description: "About it".into(),
            image: None,
        }
    }

    struct Src(Rc<Fake>);

    impl PreviewSource for Src {
        fn enabled(&self) -> bool {
            self.0.on.get()
        }
        fn set_enabled(&self, _: bool) {}
        fn own_host(&self) -> String {
            "dilla.example.org".into()
        }
        fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>> {
            self.0.asked.borrow_mut().push(url.clone());
            let first = self.0.ready.contains(&url).then(|| Some(card(&url)));
            let (tx, rx) = watch::channel(first);
            self.0.held.borrow_mut().insert(url, tx);
            rx
        }
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../parity/fixtures")
            .join(format!("{name}.json"))
    }

    fn app(
        cx: &mut TestAppContext,
        edit: impl FnOnce(&mut dilla_client::state::AppState),
    ) -> &mut VisualTestContext {
        use dilla_desktop::app::{AppView, Launch};
        let mut loaded = dilla_desktop::fixture::Fixture::load(&fixture("messages/links"), None)
            .expect("the fixture loads");
        edit(&mut loaded.state);
        cx.update(dilla_desktop::install);
        let (_app, vcx) =
            cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
        vcx.run_until_parked();
        vcx
    }

    fn click(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    }

    fn bounds(vcx: &mut VisualTestContext, id: &'static str) -> Option<gpui::Bounds<Pixels>> {
        vcx.debug_bounds(id)
    }

    /// Types `text` in the composer and lets the draft hold still for the settle time.
    fn type_and_settle(vcx: &mut VisualTestContext, text: &str) {
        let edge = bounds(vcx, "composer-field").expect("the composer is drawn");
        click(vcx, edge.center());
        vcx.simulate_input(text);
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(SETTLE + Duration::from_millis(50));
        vcx.run_until_parked();
    }

    const URL: &str = "https://a.example.com/x";

    #[gpui::test]
    fn a_draft_card_appears_and_x_drops_it(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        assert!(
            bounds(vcx, "composer-previews").is_none(),
            "no card before a link"
        );
        type_and_settle(vcx, &format!("look {URL} now"));
        assert_eq!(
            fake.asked.borrow().as_slice(),
            [URL],
            "the link was asked for once"
        );
        assert!(
            bounds(vcx, "draft-preview-0").is_some(),
            "the ready card shows above the field"
        );
        let x = bounds(vcx, "draft-preview-0-dismiss").expect("the card has its x");
        click(vcx, x.center());
        assert!(
            bounds(vcx, "composer-previews").is_none(),
            "the x drops the card"
        );
        set_test_source(None);
    }

    const SECOND: &str = "https://b.example.com/y";

    /// The name of the node that has the focus.
    fn focused_name(vcx: &mut VisualTestContext) -> Option<String> {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            let update = window.a11y_tree_update().expect("a tree");
            update
                .nodes
                .iter()
                .find(|(id, _)| *id == update.focus)
                .and_then(|(_, node)| node.label().map(str::to_owned))
        })
    }

    /// The accessibility id of the node that has the focus: what tells a reader that the focus moved.
    fn focused_id(vcx: &mut VisualTestContext) -> gpui::accesskit::NodeId {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.a11y_tree_update().expect("a tree").focus
        })
    }

    /// A key's press and release: GPUI clicks a focused button on the release.
    fn press(vcx: &mut VisualTestContext, key: &'static str) {
        vcx.simulate_keystrokes(key);
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        vcx.run_until_parked();
    }

    /// Board S06-900: the draft card in a narrow window is wrapped for its column, so a description that fits three
    /// lines of the full card takes the three it may there, not one line cut short.
    #[gpui::test]
    fn the_draft_card_is_wrapped_for_the_composers_column(cx: &mut TestAppContext) {
        let fake = Fake::new(&[]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, URL);
        let mut card = card(URL);
        card.description = "The crew list for every Saturday until the ice comes.".into();
        fake.held.borrow()[URL].send_replace(Some(Some(card)));
        vcx.run_until_parked();
        let mut height = |width: f32| {
            vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(600.0)));
            vcx.run_until_parked();
            bounds(vcx, "draft-preview-0-group")
                .expect("the card")
                .size
                .height
        };
        let (wide, narrow) = (height(1280.0), height(760.0));
        assert!(narrow > wide, "{narrow:?} at 760, {wide:?} at 1280");
        assert_eq!(height(1280.0), wide, "and back");
    }

    #[gpui::test]
    fn removing_a_card_moves_to_the_next_x_then_the_composer(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL, SECOND]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} and {SECOND} now"));
        assert!(bounds(vcx, "draft-preview-1").is_some(), "two cards");
        // Back from the field: the second card's x, its link, then the first card's x.
        for _ in 0..3 {
            vcx.simulate_keystrokes("shift-tab");
        }
        vcx.run_until_parked();
        assert_eq!(focused_name(vcx).as_deref(), Some("Remove preview"));
        let first = focused_id(vcx);
        press(vcx, "enter");
        assert!(bounds(vcx, "draft-preview-0").is_none(), "one card left");
        assert!(bounds(vcx, "draft-preview-1").is_some());
        assert_ne!(focused_id(vcx), first, "a reader is told of the next x");
        assert_eq!(
            focused_name(vcx).as_deref(),
            Some("Remove preview"),
            "on the next card's x"
        );
        // Held down, the key removes nothing more.
        vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("backspace").expect("a key"),
            is_held: true,
            prefer_character_input: false,
        });
        vcx.run_until_parked();
        assert!(bounds(vcx, "draft-preview-1").is_some(), "a held key");
        press(vcx, "delete");
        assert!(bounds(vcx, "composer-previews").is_none(), "no card left");
        let w = vcx.update(|window, _| window.window_handle().window_id());
        // The field has the keyboard again: Enter sends from it.
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(take_sent(w).is_empty(), "both were removed");
        assert_eq!(
            focused_name(vcx),
            focused_after_click_on_the_field(vcx),
            "the field"
        );
        set_test_source(None);
    }

    #[gpui::test]
    fn the_x_pressed_while_the_link_has_the_keyboard_moves_it_to_the_field(
        cx: &mut TestAppContext,
    ) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, URL);
        // Back from the field: the x, then the card's link.
        vcx.simulate_keystrokes("shift-tab shift-tab");
        vcx.run_until_parked();
        assert!(
            focused_name(vcx).is_some_and(|n| n.starts_with("Link preview")),
            "on the link"
        );
        let x = bounds(vcx, "draft-preview-0-dismiss").expect("the x");
        click(vcx, x.center());
        let after = focused_name(vcx);
        assert_eq!(after, focused_after_click_on_the_field(vcx), "the field");
        set_test_source(None);
    }

    /// Board W15: a notice stands 12px above the composer, in the message column, at any window width, and goes to the
    /// toast's place on a screen without one.
    #[gpui::test]
    fn a_notice_stands_above_the_composer(cx: &mut TestAppContext) {
        use dilla_desktop_ui::components::toast::{NOTICE_ABOVE, show_notice_in};
        cx.update(|cx| cx.set_reduce_motion(true));
        let vcx = app(cx, |_| {});
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| {
            show_notice_in(Some(w), "A moderator disconnected you.", None, cx);
        });
        for width in [1280.0, 900.0, 1280.0] {
            vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(600.0)));
            vcx.run_until_parked();
            let notice = bounds(vcx, "toast-notice").expect("the notice");
            let composer = bounds(vcx, "composer-area").expect("the composer");
            assert_eq!(
                notice.bottom(),
                composer.top() - gpui::px(NOTICE_ABOVE),
                "at {width}: {notice:?} over {composer:?}"
            );
            assert!(
                (notice.center().x - composer.center().x).abs() <= gpui::px(1.0),
                "at {width}: in the column"
            );
        }
        // A draft of many lines grows the composer; the notice stays above it.
        let before = bounds(vcx, "composer-area").expect("the composer").top();
        let field = bounds(vcx, "composer-field").expect("the field");
        click(vcx, field.center());
        vcx.simulate_input("one");
        vcx.simulate_keystrokes("shift-enter shift-enter shift-enter");
        vcx.run_until_parked();
        let composer = bounds(vcx, "composer-area").expect("the composer");
        assert!(composer.top() < before, "it grew");
        let notice = bounds(vcx, "toast-notice").expect("the notice");
        assert_eq!(notice.bottom(), composer.top() - gpui::px(NOTICE_ABOVE));
    }

    /// A hover in the channel list, or the voice dock's pulse, asks for the sidebar alone: the window is drawn once, no
    /// second time for the notice's column, and the notice stays where it was.
    #[gpui::test]
    fn a_redraw_of_the_sidebar_alone_moves_no_notice(cx: &mut TestAppContext) {
        use dilla_desktop::app::AppView;
        use dilla_desktop_ui::components::toast::show_notice_in;
        cx.update(|cx| cx.set_reduce_motion(true));
        let vcx = app(cx, |_| {});
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| {
            show_notice_in(Some(w), "A moderator disconnected you.", None, cx);
        });
        vcx.run_until_parked();
        let shell = vcx.update(|window, cx| {
            let root = window.root::<AppView>().flatten().expect("the app");
            root.read(cx).shell().expect("the shell")
        });
        let at = bounds(vcx, "toast-notice").expect("the notice");
        let drawn = |vcx: &mut VisualTestContext| {
            shell.read_with(vcx, |s, cx| (s.shell_renders(), s.part_renders(cx)))
        };
        let (all, (sidebar, main)) = drawn(vcx);
        shell.update(vcx, |s, cx| s.redraw_sidebar_for_tests(cx));
        vcx.run_until_parked();
        assert_eq!(
            drawn(vcx),
            (all + 1, (sidebar + 1, main + 1)),
            "one draw of each"
        );
        assert_eq!(bounds(vcx, "toast-notice"), Some(at));
    }

    /// The smallest window, two cards and ten lines of draft: no room over the composer, so the notice stands under the
    /// header, over the messages and the cards, whole and inside the window.
    #[gpui::test]
    fn a_notice_never_covers_the_header_or_leaves_the_window(cx: &mut TestAppContext) {
        use dilla_desktop_ui::components::toast::{NOTICE_ABOVE, show_notice_in};
        cx.update(|cx| cx.set_reduce_motion(true));
        let fake = Fake::new(&[URL, SECOND]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        vcx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(600.0)));
        type_and_settle(vcx, &format!("look {URL} and {SECOND} now"));
        vcx.simulate_keystrokes(&["shift-enter"; 9].join(" "));
        vcx.run_until_parked();
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| {
            show_notice_in(Some(w), "You were removed from voice. ".repeat(6), None, cx);
        });
        vcx.run_until_parked();
        let notice = bounds(vcx, "toast-notice").expect("the notice");
        let header = bounds(vcx, "channel-header").expect("the header");
        let composer = bounds(vcx, "composer-area").expect("the composer");
        assert!(
            composer.top() - gpui::px(NOTICE_ABOVE) < notice.bottom(),
            "no room: {notice:?}, {composer:?}"
        );
        assert!(
            notice.top() >= header.bottom(),
            "{notice:?} under {header:?}"
        );
        assert!(notice.bottom() <= gpui::px(600.0), "{notice:?}");
        set_test_source(None);
    }

    fn focused_after_click_on_the_field(vcx: &mut VisualTestContext) -> Option<String> {
        let field = bounds(vcx, "composer-field").expect("the composer");
        click(vcx, field.center());
        focused_name(vcx)
    }

    #[gpui::test]
    fn the_removal_is_read_out(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} now"));
        // Back from the field to the x, and the key a Mac laptop labels delete.
        vcx.simulate_keystrokes("shift-tab");
        vcx.run_until_parked();
        press(vcx, "backspace");
        vcx.update(|window, cx| {
            assert_eq!(
                dilla_desktop_ui::a11y::last_announcement(window, cx).as_deref(),
                Some("Preview removed.")
            );
            assert_eq!(
                dilla_desktop_ui::a11y::last_announcement_assertive(window, cx),
                Some(false),
                "politely"
            );
        });
        set_test_source(None);
    }

    #[gpui::test]
    fn typing_inside_the_settle_time_asks_nothing_yet(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        let edge = bounds(vcx, "composer-field").expect("the composer");
        click(vcx, edge.center());
        vcx.simulate_input(&format!("look {URL}"));
        vcx.run_until_parked();
        assert!(
            fake.asked.borrow().is_empty(),
            "still typing: nothing is fetched"
        );
        vcx.executor()
            .advance_clock(SETTLE + Duration::from_millis(50));
        vcx.run_until_parked();
        assert_eq!(fake.asked.borrow().len(), 1);
        set_test_source(None);
    }

    #[gpui::test]
    fn send_never_waits_for_a_pending_preview(cx: &mut TestAppContext) {
        // The link is never answered.
        let fake = Fake::new(&[]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} now"));
        assert!(
            bounds(vcx, "composer-previews").is_none(),
            "a pending card is not drawn"
        );
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(
            take_sent(w).is_empty(),
            "the post goes at once, with no card"
        );
        set_test_source(None);
    }

    #[gpui::test]
    fn a_ready_card_goes_with_the_send(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} now"));
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        let sent = take_sent(w);
        assert_eq!(sent.len(), 1, "the ready card rode along");
        assert_eq!(sent[0].url, URL);
        set_test_source(None);
    }

    #[gpui::test]
    fn a_dropped_card_is_not_sent(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} now"));
        let x = bounds(vcx, "draft-preview-0-dismiss").expect("the card has its x");
        click(vcx, x.center());
        let w = vcx.update(|window, _| window.window_handle().window_id());
        let edge = bounds(vcx, "composer-field").expect("the composer");
        click(vcx, edge.center());
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(take_sent(w).is_empty(), "the x took it out of the post");
        set_test_source(None);
    }

    #[gpui::test]
    fn the_card_is_one_focusable_link_with_its_menu(cx: &mut TestAppContext) {
        // m1 reads "see https://example.com/a now"; its sender's app made a card for the link.
        let url = "https://example.com/a";
        let vcx = app(cx, |state| {
            for tl in state.timelines.values_mut() {
                for item in &mut tl.items {
                    if item.key == "m1" {
                        item.previews = vec![card(url)];
                    }
                }
            }
        });
        let at = bounds(vcx, "link-preview-m1-0").expect("m1 shows its card under the body");
        // A right-click offers Open link and Copy link.
        vcx.simulate_mouse_down(at.center(), MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at.center(), MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
        assert!(bounds(vcx, "menu-item-open").is_some(), "Open link");
        let copy = bounds(vcx, "menu-item-copy").expect("Copy link");
        click(vcx, copy.center());
        let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(copied.as_deref(), Some(url));
        assert_eq!(vcx.opened_url(), None, "copying opens nothing");
        // A click opens the address at once.
        click(vcx, at.center());
        assert_eq!(vcx.opened_url().as_deref(), Some(url));
    }

    /// The tree of the window's last frame: (focused node, the Link nodes' (id, name)).
    fn links_and_focus(vcx: &mut VisualTestContext) -> (u64, Vec<(u64, String)>) {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let update = window
                .a11y_tree_update()
                .expect("a frame with accessibility on");
            let links = update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::Link)
                .filter_map(|(id, n)| n.label().map(|l| (id.0, l.to_owned())))
                .collect();
            (update.focus.0, links)
        })
    }

    #[gpui::test]
    fn the_card_takes_the_keyboard_and_opens_through_safe_link(cx: &mut TestAppContext) {
        let url = "https://example.com/a";
        let vcx = app(cx, |state| {
            for tl in state.timelines.values_mut() {
                for item in &mut tl.items {
                    if item.key == "m1" {
                        item.previews = vec![card(url)];
                    }
                }
            }
        });
        let (_, links) = links_and_focus(vcx);
        let (id, name) = links
            .iter()
            .find(|(_, n)| n.starts_with("Link preview:"))
            .cloned()
            .expect("the card is a Link node");
        assert_eq!(name, "Link preview: A title, example.com");
        // The log is one Tab stop that enters at its current row (the newest, m5). A click on m1's text, left of its
        // address, makes m1 the current row, and Tab then goes through m1's own stops.
        let link = bounds(vcx, "message-link-m1-0-0").expect("m1's address");
        let advance = f32::from(link.size.width) / url.len() as f32;
        click(
            vcx,
            gpui::point(link.origin.x - gpui::px(2.5 * advance), link.center().y),
        );
        let mut reached = false;
        for _ in 0..12 {
            vcx.simulate_keystrokes("tab");
            if links_and_focus(vcx).0 == id {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches the card");
        vcx.simulate_keystrokes("enter");
        vcx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").expect("a key"),
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.opened_url().as_deref(),
            Some(url),
            "Enter opens the address safe_link gives back"
        );
    }

    #[gpui::test]
    fn rendering_a_message_with_a_card_never_asks_the_source(cx: &mut TestAppContext) {
        let url = "https://example.com/a";
        let fake = Fake::new(&[url]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |state| {
            for tl in state.timelines.values_mut() {
                for item in &mut tl.items {
                    if item.key == "m1" {
                        item.previews = vec![card(url)];
                    }
                }
            }
        });
        assert!(
            bounds(vcx, "link-preview-m1-0").is_some(),
            "the card is drawn"
        );
        vcx.executor().advance_clock(SETTLE * 3);
        vcx.run_until_parked();
        assert!(fake.asked.borrow().is_empty(), "a receiver never fetches");
        set_test_source(None);
    }

    #[gpui::test]
    fn turning_previews_off_stops_a_ready_card_without_an_edit(cx: &mut TestAppContext) {
        let fake = Fake::new(&[URL]);
        set_test_source(Some(Rc::new(Src(fake.clone()))));
        let vcx = app(cx, |_| {});
        type_and_settle(vcx, &format!("look {URL} now"));
        assert!(
            bounds(vcx, "draft-preview-0").is_some(),
            "the card is ready"
        );
        fake.on.set(false);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(
            bounds(vcx, "composer-previews").is_none(),
            "no draft card once the switch is off"
        );
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(take_sent(w).is_empty(), "and nothing is sent with the post");
        set_test_source(None);
    }

    #[gpui::test]
    fn a_card_whose_link_is_not_in_the_body_is_not_drawn(cx: &mut TestAppContext) {
        let vcx = app(cx, |state| {
            for tl in state.timelines.values_mut() {
                for item in &mut tl.items {
                    if item.key == "m1" {
                        item.previews = vec![card("https://elsewhere.example.com/")];
                    }
                }
            }
        });
        assert!(bounds(vcx, "link-preview-m1-0").is_none());
    }
}
