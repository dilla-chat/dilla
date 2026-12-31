//! Task 12's parity, behaviour and keyboard tests for the attachments area (standard procedure S4-S6).
//!
//! The parity tests compare `parity/fixtures/attachments/*.json` with their references, stored
//! shots of the retired web client (the parity world posted a message's files with it). The ones still parked (ruling R22) carry their measured
//! numbers and causes.
//!
//! The behaviour tests of `e2e/web/conversation.spec.ts` run at the client level against a real dillad
//! (`dilla-client/tests/attachments.rs`: `images_and_files_go_both_ways`, `file_cap_exact_passes_one_more_refused`);
//! their app-level drive needs the composer's send to carry the tray (Task 9's composer), which goes to Task 28's list.

#[path = "attachments/live.rs"]
mod live;
mod live_support;

use std::path::PathBuf;

use dilla_client::testing::spec::ScreenFixture;
use dilla_parity::screen::assert_screen;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/attachments")
        .join(format!("{name}.json"))
}

const STATES: [&str; 6] = [
    "cards",
    "cards-b",
    "lightbox",
    "lightbox-b",
    "media-player",
    "media-player-b",
];

/// Every fixture parses, and each B fixture varies its A in at least three ways (S3): the window, and longer names or
/// more files.
#[test]
fn fixtures_parse_and_b_varies_a() {
    for name in STATES {
        let raw = std::fs::read_to_string(fixture(name)).unwrap();
        let f: ScreenFixture = serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.name, format!("attachments/{name}"));
    }
    let load = |n: &str| -> ScreenFixture {
        serde_json::from_str(&std::fs::read_to_string(fixture(n)).unwrap()).unwrap()
    };
    let (a, b) = (load("cards"), load("cards-b"));
    assert_eq!((a.window, b.window), ((1280, 800), (1440, 900)));
    let files = |f: &ScreenFixture| {
        f.world
            .messages
            .iter()
            .map(|m| m.attachments.len())
            .sum::<usize>()
    };
    assert!(
        files(&b) >= 10 && files(&a) == 2,
        "nine images and a file against two"
    );
    let longest = |f: &ScreenFixture| {
        f.world
            .messages
            .iter()
            .flat_map(|m| &m.attachments)
            .map(|x| x.name.len())
            .max()
            .unwrap_or(0)
    };
    assert!(longest(&b) > 60 && longest(&a) < 20, "long file names");
}

macro_rules! parity {
    ($($test:ident => $name:literal $(, macos $why:literal)?);* $(;)?) => {$(
        #[test]
        #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), ignore = "references are Linux and macOS only")]
        $(#[cfg_attr(target_os = "macos", ignore = $why)])?  // elsewhere the line above already ignores it
        fn $test() {
            if let Err(e) = assert_screen(&fixture($name)) {
                panic!("{e}");
            }
        }
    )*};
}

parity! {
    parity_attachments_cards => "cards", macos "no macOS limit measured yet for the cards screens (Linux: attachments/cards in tolerance.toml [linux_screens])";
    parity_attachments_cards_b => "cards-b", macos "no macOS limit measured yet for the cards screens (Linux: attachments/cards-b in tolerance.toml [linux_screens])";
    parity_attachments_lightbox => "lightbox";
    parity_attachments_lightbox_b => "lightbox-b";
    parity_attachments_media_player => "media-player";
    parity_attachments_media_player_b => "media-player-b";
}

/// Task 17 (Jonas 2026-11-30): a posted GIF taller than its 4:3 tile (`gif-tall`, 240x320), drawn still with its "GIF"
/// mark. A GPUI reference: the web client never posted a GIF in a fixture.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_attachments_gif_tall() {
    dilla_parity::screen::assert_native_screen(
        &fixture("gif-tall"),
        "attachments-gif-tall",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("attachments/gif-tall differs from its golden shot: {e}"));
}

/// B6 (Claude Design, 2026-12-29): one picture that was not cleaned says so on its card; of ten files, each such picture or
/// video has a mark, and one sentence under the cards names them.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_attachments_not_cleaned() {
    for name in ["not-cleaned-one", "not-cleaned-ten"] {
        dilla_parity::screen::assert_native_screen_of_fixture(
            &fixture(name),
            &format!("attachments-{name}"),
        )
        .unwrap_or_else(|e| panic!("attachments/{name} differs from its golden shot: {e}"));
    }
}

/// Task 17 (Jonas 2026-11-30): a tall GIF's tile is round at all four corners. Just outside the border's arc, the
/// bottom corners show the timeline as the top corners do, not the picture (it was laid out below the tile and cut
/// square by the tile's rectangular clip). The goldens cannot see it: a leaked corner is a few dozen device pixels.
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "the headless renderer is Linux's")]
fn gif_tall_corners_are_round() {
    let mut app = dilla_parity::Driver::launch_fixture(&fixture("gif-tall"), None, &[]);
    app.fixture_line()
        .expect("a fixture launch answers `fixture`");
    app.wait_idle();
    let tile = app.element("attachment-m3-0").expect("the GIF's tile");
    let shot = app.screenshot();
    // 1.5 px in from each outer corner: outside the 8 px arc, inside the 1 px border's box (where the picture leaked).
    let at =
        |x: f32, y: f32| *shot.get_pixel(((tile.x + x) * 2.0) as u32, ((tile.y + y) * 2.0) as u32);
    let (l, r) = (1.5, tile.width - 1.5);
    let (t, b) = (1.5, tile.height - 1.5);
    assert_eq!(at(l, b), at(l, t), "the bottom-left corner is round");
    assert_eq!(at(r, b), at(r, t), "the bottom-right corner is round");
}

/// A moderator's menu of one file and the dialog behind it (`remove-file`), and what stands in place of the files that are
/// gone (`removed`). GPUI references: no web client had them.
mod removals {
    use dilla_parity::Driver;

    fn golden(fixture: &str, name: &str, steps: impl Fn(&mut Driver)) {
        dilla_parity::screen::assert_native_screen_focused(
            &super::fixture(fixture),
            &format!("attachments-{name}"),
            steps,
        )
        .unwrap_or_else(|e| panic!("attachments/{name} differs from its golden shot: {e}"));
    }

    /// Opens the menu of a file, by its message and its place there; for the dialog, picks its last entry.
    fn menu(app: &mut Driver, (message, file): (&str, usize)) {
        app.rest();
        app.click(&format!("attachment-{message}-more-{file}"));
        app.wait_idle();
    }

    fn dialog(app: &mut Driver, id: (&str, usize)) {
        menu(app, id);
        for key in ["end", "enter"] {
            app.press(key);
            app.wait_idle();
        }
    }

    /// Opens the dialog for the whole message in the row `row`.
    fn whole(app: &mut Driver, row: usize) {
        app.rest();
        app.hover(&format!("message-row-{row}"));
        app.wait_idle();
        app.click(&format!("message-more-{row}"));
        app.wait_idle();
        for key in ["end", "up", "up", "enter"] {
            app.press(key);
            app.wait_idle();
        }
    }

    /// Types a reason and presses Remove.
    fn remove(app: &mut Driver) {
        app.type_focused("it has an address in it");
        app.wait_idle();
        app.click("message-moderate-confirm");
        app.wait_idle();
    }

    /// A reason of `n` times 128 letters.
    fn reason_of(app: &mut Driver, n: usize) {
        dialog(app, ("m2", 1));
        let words = "it has an address in it, and the door code. ".repeat(3);
        app.type_focused(&words[..128]);
        app.press("secondary-a");
        app.press("secondary-c");
        for _ in 0..n {
            app.press("secondary-v");
        }
        app.wait_idle();
    }

    macro_rules! goldens {
        ($($test:ident: $fixture:literal, $name:literal, $steps:expr);* $(;)?) => {$(
            #[test]
            #[cfg_attr(
                not(any(target_os = "linux", target_os = "macos")),
                ignore = "references are Linux and macOS only"
            )]
            fn $test() {
                golden($fixture, $name, $steps);
            }
        )*};
    }

    goldens! {
        native_file_menu_on_a_card: "remove-file", "file-menu-card", |app| menu(app, ("m2", 1));
        native_file_menu_on_a_picture: "remove-file", "file-menu-picture", |app| menu(app, ("m2", 0));
        native_file_menu_in_the_large_view: "remove-file", "file-menu-large", |app| {
            app.rest();
            app.click("attachment-m2-0");
            app.wait_idle();
            app.click("lightbox-more");
            app.wait_idle();
        };
        native_remove_file: "remove-file", "remove-file", |app| dialog(app, ("m2", 1));
        native_remove_file_long: "remove-file", "remove-file-long", |app| dialog(app, ("m4", 0));
        native_remove_file_done: "remove-file", "remove-file-done", |app| {
            dialog(app, ("m2", 1));
            app.type_focused("it has an address in it");
            app.wait_idle();
            app.click("message-moderate-confirm");
            app.wait_idle();
        };
        native_remove_file_stays: "remove-file-stays", "remove-file-stays", |app| {
            dialog(app, ("m2", 1));
            app.type_focused("it has an address in it");
            app.wait_idle();
            app.click("message-moderate-confirm");
            app.wait_idle();
        };
        native_remove_no_log: "remove-no-log", "remove-no-log", |app| whole(app, 1);
        native_remove_no_log_done: "remove-no-log", "remove-no-log-done", |app| {
            whole(app, 1);
            app.click("message-moderate-confirm");
            app.wait_idle();
        };
        native_remove_changed: "remove-changed", "remove-changed", |app| {
            whole(app, 1);
            remove(app);
        };
        native_remove_sending: "remove-sending", "remove-sending", |app| {
            whole(app, 3);
            remove(app);
        };
        native_remove_kept: "remove-kept", "remove-kept", |app| {
            whole(app, 3);
            remove(app);
        };
        native_remove_reasons_missing: "remove-late", "remove-reasons-missing", |app| {
            for row in [1, 3] {
                whole(app, row);
                remove(app);
                app.press("escape");
                app.wait_idle();
            }
        };
        native_remove_reasons_many: "remove-late-many", "remove-reasons-many", |app| {
            for row in 0..12 {
                whole(app, row);
                remove(app);
                app.press("escape");
                app.wait_idle();
            }
        };
        native_remove_reasons_unsure: "remove-late-files", "remove-reasons-unsure", |app| {
            let asks: [&dyn Fn(&mut Driver); 4] = [
                &|app| dialog(app, ("m2", 0)),
                &|app| dialog(app, ("m2", 1)),
                &|app| whole(app, 2),
                &|app| dialog(app, ("m4", 0)),
            ];
            for ask in asks {
                ask(app);
                remove(app);
                app.press("escape");
                app.wait_idle();
            }
        };
        native_remove_reason_missing: "remove-late", "remove-reason-missing", |app| {
            whole(app, 3);
            remove(app);
            app.press("escape");
            app.wait_idle();
        };
        native_remove_unconfirmed: "remove-unconfirmed", "remove-unconfirmed", |app| {
            whole(app, 1);
            app.click("message-moderate-confirm");
            app.wait_idle();
        };
        native_remove_reason_room: "remove-file", "remove-reason-room", |app| reason_of(app, 7);
        native_remove_reason_full: "remove-file", "remove-reason-full", |app| reason_of(app, 8);
        native_removed_files: "removed", "removed-files", |_| {};
        native_removed_files_beside_a_pane: "removed-narrow", "removed-files-pane", |app| {
            app.click("header-threads");
            app.wait_idle();
        };
    }
}

mod behaviour {
    //! e2e/voice/media-attachments.spec.ts, "bob plays alice's webm and WAV inline; a truncated file shows the error and
    //! save" (the brief's `audio_attachment_plays`), against a real dillad and through this app's own audio path
    //! (symphonia, rodio). The player is rodio's, detached from a device (CI has none): the test pulls its output.

    use std::sync::Arc;
    use std::time::Duration;

    use dilla_client::Client;
    use dilla_client::features::attachments::NewFile;
    use dilla_client::state::attachments::TrayPhase;
    use dilla_client::state::{AppState, ChannelId, CommunityId, TimelineItem, TimelineItemState};
    use dilla_client::testing::host::{
        Host, Person, clear_session, community, sign_up, start, start_host, wait_for,
    };
    use dilla_desktop::screens::attachments::media::{
        MediaDecoder, Playback, open_audio, write_for_system_player,
    };

    const WAIT: Duration = Duration::from_secs(60);

    async fn two_people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || start_host(&tag, "127.0.0.1:0", None)
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let a = sign_up(&host, &invite, "alice", "alice", tag).await;
        let b = sign_up(&host, &invite, "bob", "bob", tag).await;
        tokio::task::spawn_blocking(move || {
            let c = community(&host, &a, "gpui", &[&b]);
            clear_session(&a);
            clear_session(&b);
            (host, a, b, c)
        })
        .await
        .unwrap()
    }

    async fn general(client: &Client, c: [u8; 16]) -> ChannelId {
        wait_for(client, WAIT, "the channel list", |s| {
            s.channel_named(CommunityId(c), "general").is_some()
        })
        .await
        .channel_named(CommunityId(c), "general")
        .unwrap()
        .id
    }

    fn row(s: &AppState, channel: ChannelId, body: &str) -> Option<TimelineItem> {
        s.timelines
            .get(&channel)?
            .items
            .iter()
            .find(|i| i.body == body && i.state == TimelineItemState::Ok)
            .cloned()
    }

    /// One second of a 440 Hz tone, 16-bit mono WAV at 8 kHz.
    fn wav() -> Vec<u8> {
        let (rate, n) = (8000u32, 8000u32);
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + n * 2).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(n * 2).to_le_bytes());
        for i in 0..n {
            let s =
                ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 16000.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs dilla-testhost and the WASI core"]
    async fn audio_attachment_plays() {
        let (_host, pa, pb, c) = two_people("t12-audio").await;
        let (alice, bob) = (start(&pa).await, start(&pb).await);
        let channel = general(&alice, c).await;
        general(&bob, c).await;
        alice.open_channel(channel).await.unwrap().unwrap();
        bob.open_channel(channel).await.unwrap().unwrap();

        let tone = wav();
        let truncated = tone[..30].to_vec();
        let webm = b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01webm".to_vec();
        let tray = alice.attachments().tray(channel);
        tray.add(vec![
            NewFile::from_bytes("shanty.wav", "audio/wav", tone),
            NewFile::from_bytes("cut.wav", "audio/wav", truncated),
            NewFile::from_bytes("clip.webm", "video/webm", webm.clone()),
        ])
        .await
        .unwrap();
        assert!(tray.entries().iter().all(|e| e.phase == TrayPhase::Ready));
        let d = tray.take_all().unwrap();
        alice
            .attachments()
            .send(channel, "the shanty".into(), d, None)
            .await
            .unwrap()
            .unwrap();
        let s = wait_for(&bob, WAIT, "alice's three files", |s| {
            row(s, channel, "the shanty").is_some_and(|r| r.attachments.len() == 3)
        })
        .await;
        let seq = row(&s, channel, "the shanty").unwrap().seq.unwrap();

        // The WAV plays inline: the tone comes out; volume, seek and pause work.
        let opened = bob
            .attachments()
            .open(channel, seq, 0, false)
            .await
            .unwrap()
            .unwrap();
        let decoder = open_audio(Arc::new(opened.bytes), "audio/wav").expect("the WAV plays");
        assert_eq!(decoder.duration(), Some(Duration::from_secs(1)));
        let (player, mut out) = Playback::start_detached(Box::new(decoder)).unwrap();
        player.play();
        let first: Vec<f32> = out.by_ref().take(4000).collect();
        let rms = (first.iter().map(|x| x * x).sum::<f32>() / first.len() as f32).sqrt();
        assert!(rms > 0.2, "the tone plays (rms {rms})");
        player.set_volume(0.5);
        assert_eq!(player.volume(), 0.5);
        player.pause();
        assert!(player.is_paused());

        // The truncated WAV cannot play: the card shows the error and save.
        let cut = bob
            .attachments()
            .open(channel, seq, 1, false)
            .await
            .unwrap()
            .unwrap();
        assert!(open_audio(Arc::new(cut.bytes), "audio/wav").is_err());

        // The webm goes to the system player: a checked file under a random name in the instance's directory.
        let clip = bob
            .attachments()
            .open(channel, seq, 2, false)
            .await
            .unwrap()
            .unwrap();
        let dir = std::env::temp_dir().join(format!("dilla-t12-audio-{}", std::process::id()));
        let path = write_for_system_player(&dir, "video/webm", &clip.bytes).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), webm);
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("webm"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// e2e/voice/media-attachments.spec.ts, "bob plays alice's webm … inline" (parity plan Package 12): a real VP8 and
    /// Opus WebM goes through a real dillad, bob's copy plays in its card through the app's own path (libwebrtc's VP8
    /// decoder, Opus through rodio): its pictures advance with the clock, its sound plays and pause holds.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs dilla-testhost and the WASI core"]
    async fn webm_plays_inline() {
        use dilla_desktop::screens::attachments::video::{self, VideoPlayback};

        let (_host, pa, pb, c) = two_people("p12-video").await;
        let (alice, bob) = (start(&pa).await, start(&pb).await);
        let channel = general(&alice, c).await;
        general(&bob, c).await;
        alice.open_channel(channel).await.unwrap().unwrap();
        bob.open_channel(channel).await.unwrap().unwrap();

        let clip =
            include_bytes!("../src/screens/attachments/testdata/video-vp8-opus.webm").to_vec();
        let tray = alice.attachments().tray(channel);
        tray.add(vec![NewFile::from_bytes(
            "clip.webm",
            "video/webm",
            clip.clone(),
        )])
        .await
        .unwrap();
        let d = tray.take_all().unwrap();
        alice
            .attachments()
            .send(channel, "the clip".into(), d, None)
            .await
            .unwrap()
            .unwrap();
        let s = wait_for(&bob, WAIT, "alice's clip", |s| {
            row(s, channel, "the clip").is_some_and(|r| r.attachments.len() == 1)
        })
        .await;
        let seq = row(&s, channel, "the clip").unwrap().seq.unwrap();
        let opened = bob
            .attachments()
            .open(channel, seq, 0, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.bytes.as_slice(), clip.as_slice());

        let video =
            video::open(Arc::new(opened.bytes), "video/webm").expect("the WebM plays inline");
        assert!(video.has_audio());
        assert_eq!((video.poster.width, video.poster.height), (96, 64));
        let (mut p, out) = VideoPlayback::start_detached(video);
        // The sound: the tone comes out of the detached player (CI has no device).
        let samples: Vec<f32> = out.expect("a sound track").take(24_000).collect();
        let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        assert!(rms > 0.05, "the tone plays (rms {rms})");
        // The pictures follow the clock.
        let start = std::time::Instant::now();
        while p.frame().pts < Duration::from_millis(500) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the pictures advance"
            );
            let _ = p.tick();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        p.pause();
        let held = p.position();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(p.position(), held, "pause holds the clock");
    }

    /// The former Electron shell (tag desktop-v0.1.0-beta.5, packages/desktop/test/electron/shell.spec.ts), "downloads a decrypted local attachment while refusing blob document
    /// navigation", for the native shell (it has no document to navigate): the card's Save opens bob's copy of alice's
    /// file, asks the save dialog for a path, and writes the decrypted bytes there, and nothing before the person picks
    /// the path. The blob-navigation half has no native counterpart.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn save_writes_the_decrypted_attachment_to_disk(cx: &mut gpui::TestAppContext) {
        use dilla_desktop::screens::attachments::ui::{self, CardKey};
        cx.executor().allow_parking();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (_host, pa, pb, c) = rt.block_on(two_people("t28-save"));
        let (alice, bob) = rt.block_on(async { (start(&pa).await, start(&pb).await) });
        let channel = rt.block_on(general(&alice, c));
        rt.block_on(general(&bob, c));
        rt.block_on(alice.open_channel(channel)).unwrap().unwrap();
        rt.block_on(bob.open_channel(channel)).unwrap().unwrap();
        let body = b"decrypted local attachment".to_vec();
        let seq = rt.block_on(async {
            let tray = alice.attachments().tray(channel);
            tray.add(vec![NewFile::from_bytes(
                "attachment.txt",
                "text/plain",
                body.clone(),
            )])
            .await
            .unwrap();
            assert!(tray.entries().iter().all(|e| e.phase == TrayPhase::Ready));
            let d = tray.take_all().unwrap();
            alice
                .attachments()
                .send(channel, "the file".into(), d, None)
                .await
                .unwrap()
                .unwrap();
            let s = wait_for(&bob, WAIT, "alice's file", |s| {
                row(s, channel, "the file").is_some_and(|r| r.attachments.len() == 1)
            })
            .await;
            row(&s, channel, "the file").unwrap().seq.unwrap()
        });

        let dir = std::env::temp_dir().join(format!("dilla-t28-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("saved.txt");
        cx.update(dilla_desktop::install);
        let bob = std::rc::Rc::new(bob);
        let key = CardKey {
            client: bob.serial(),
            channel,
            seq,
            index: 0,
        };
        cx.update(|cx| ui::save(&bob, key, "the file.txt", cx));
        // The save dialog asks (before the file is opened); nothing is written before the person answers it.
        let deadline = std::time::Instant::now() + WAIT;
        while !cx.did_prompt_for_new_path() {
            assert!(
                std::time::Instant::now() < deadline,
                "the save dialog never asked"
            );
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "nothing written before the answer"
        );
        cx.simulate_new_path_selection(|_| Some(target.clone()));
        let deadline = std::time::Instant::now() + WAIT;
        while !target.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the file was never written"
            );
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.run_until_parked();
        assert_eq!(std::fs::read(&target).unwrap(), body, "the decrypted bytes");
        let _ = std::fs::remove_dir_all(&dir);
        drop(alice);
    }
}

mod two_accounts {
    //! Task 28 items 9 and 10 (reviews M2, M4): two instance windows, two accounts of one server, against a real dillad.
    //! What a window's composer and cards hold is its own client's: the trays and their previews are keyed by client and
    //! channel, and each window's target is its own client.

    use std::rc::Rc;
    use std::time::Duration;

    use dilla_client::Client;
    use dilla_client::features::attachments::NewFile;
    use dilla_client::state::{AppState, ChannelId, CommunityId};
    use dilla_client::testing::host::{
        Host, clear_session, community, sign_up, start, start_host, wait_for,
    };
    use dilla_desktop::screens::attachments::ui::{self, Target};
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div};

    const WAIT: Duration = Duration::from_secs(60);

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// Alice and bob in one community, both clients running, and the general channel both see.
    struct World {
        _rt: tokio::runtime::Runtime,
        _host: Host,
        alice: Rc<Client>,
        bob: Rc<Client>,
        general: ChannelId,
    }

    fn world(tag: &'static str) -> World {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (host, alice, bob, general) = rt.block_on(async {
            let host = tokio::task::spawn_blocking(move || start_host(tag, "127.0.0.1:0", None))
                .await
                .unwrap();
            let invite = host.invites.last().unwrap().clone();
            let a = sign_up(&host, &invite, "alice", "alice", tag).await;
            let b = sign_up(&host, &invite, "bob", "bob", tag).await;
            let (host, a, b, c) = tokio::task::spawn_blocking(move || {
                let c = community(&host, &a, "gpui", &[&b]);
                clear_session(&a);
                clear_session(&b);
                (host, a, b, c)
            })
            .await
            .unwrap();
            let (alice, bob) = (start(&a).await, start(&b).await);
            let mut general = None;
            for client in [&alice, &bob] {
                general = wait_for(client, WAIT, "the channel list", |s| {
                    s.channel_named(CommunityId(c), "general").is_some()
                })
                .await
                .channel_named(CommunityId(c), "general")
                .map(|ch| ch.id);
            }
            (host, alice, bob, general.unwrap())
        });
        World {
            _rt: rt,
            _host: host,
            alice: Rc::new(alice),
            bob: Rc::new(bob),
            general,
        }
    }

    fn file(name: &str) -> NewFile {
        NewFile::from_bytes(name, "application/octet-stream", vec![7u8; 100])
    }

    /// Review M2: alice's file attached in her window never shows in bob's tray of the same channel, and a release of
    /// bob lets go of his tray only.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn two_accounts_in_one_channel_keep_their_own_trays(cx: &mut TestAppContext) {
        let w = world("t28-trays");
        let channel = w.general;
        cx.update(|cx| {
            ui::attach(
                Target {
                    client: Some(w.alice.clone()),
                    channel: Some(channel),
                    window: None,
                },
                vec![file("alice.bin")],
                vec![None],
                cx,
            );
            let alices = ui::tray_of(&w.alice, channel, cx);
            let bobs = ui::tray_of(&w.bob, channel, cx);
            assert_eq!(alices.entries().len(), 1, "alice's file is in her tray");
            assert!(bobs.entries().is_empty(), "bob's tray is his own");
            ui::release(&w.bob, cx);
            assert_eq!(
                ui::tray_of(&w.alice, channel, cx).entries().len(),
                1,
                "a release of bob keeps alice's tray"
            );
        });
        drop(w);
    }

    /// The test GIF (two 1x1 frames).
    fn gif_bytes() -> Vec<u8> {
        include_bytes!("../src/screens/attachments/testdata/two-frames.gif").to_vec()
    }

    /// Runs the UI's (test) executor, whose timers move only with its clock, while the client's runtime works, until
    /// `done` holds for alice's state.
    fn pump(cx: &mut TestAppContext, w: &World, what: &str, done: impl Fn(&AppState) -> bool) {
        let start = std::time::Instant::now();
        while !done(&w.alice.state().borrow()) {
            assert!(start.elapsed() < WAIT, "{what}");
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The channel's stored messages that carry files, as (body, the files' names).
    fn posts(s: &AppState, channel: ChannelId) -> Vec<(String, Vec<String>)> {
        s.timelines.get(&channel).map_or_else(Vec::new, |t| {
            t.items
                .iter()
                .filter(|i| !i.attachments.is_empty() && i.seq.is_some())
                .map(|i| {
                    (
                        i.body.clone(),
                        i.attachments.iter().map(|a| a.name.clone()).collect(),
                    )
                })
                .collect()
        })
    }

    /// A world with alice's channel open (the picker is drawn in an open conversation) and `draft.bin` ready in her
    /// composer's tray.
    fn with_a_file_in_the_tray(cx: &mut TestAppContext, tag: &'static str) -> (World, Target) {
        // The client's runtime answers from its own thread.
        cx.executor().allow_parking();
        let w = world(tag);
        let channel = w.general;
        w._rt
            .block_on(w.alice.open_channel(channel))
            .unwrap()
            .unwrap();
        let to = Target {
            client: Some(w.alice.clone()),
            channel: Some(channel),
            window: None,
        };
        cx.update(|cx| ui::attach(to.clone(), vec![file("draft.bin")], vec![None], cx));
        let start = std::time::Instant::now();
        while !cx.update(|cx| ui::tray_of(&w.alice, channel, cx).all_ready()) {
            assert!(start.elapsed() < WAIT, "the file is ready");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        (w, to)
    }

    /// Task 11 ("Click sends at once", Jonas 2026-11-26): a pick sends the GIF at once, alone, as its own message with no
    /// text, and a second pick while the first is fetched is ignored (one fetch, one message); the file in the composer's
    /// tray stays there, ready, and the tray never holds the GIF (the draft's text is the message box's and the pick
    /// never touches it). The fetch is given (no Giphy in tests): `pick_gif` fetches the same way through the instance.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn a_picked_gif_is_sent_alone_at_once(cx: &mut TestAppContext) {
        use dilla_client::features::gifs::GifItem;
        use dilla_client::state::CommunityId;
        use dilla_desktop::screens::attachments::ui::GifState;

        let (w, _) = with_a_file_in_the_tray(cx, "t11-gifsend");
        let channel = w.general;
        cx.update(|cx| {
            ui::ui(cx).gif = Some(GifState {
                channel: Some(channel),
                community: Some(CommunityId([1; 16])),
                items: vec![GifItem {
                    id: "abc".into(),
                    title: "cat".into(),
                    width: 1,
                    height: 1,
                }],
                client: Some(w.alice.clone()),
                ..GifState::default()
            });
        });
        let fetches = std::rc::Rc::new(std::cell::Cell::new(0));
        for _ in 0..2 {
            let fetches = fetches.clone();
            cx.update(|cx| {
                ui::pick_gif_with(
                    0,
                    move |_, _, _| {
                        fetches.set(fetches.get() + 1);
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        let _ = tx.send(Ok(gif_bytes()));
                        rx
                    },
                    cx,
                )
            });
        }
        assert_eq!(fetches.get(), 1, "the second pick is ignored");
        pump(cx, &w, "the GIF's message", |s| {
            !posts(s, channel).is_empty()
        });
        // Long enough for a second message to have come, had there been one.
        for _ in 0..50 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        let posted = posts(&w.alice.state().borrow(), channel);
        assert_eq!(
            posted,
            [(String::new(), vec!["cat.gif".to_owned()])],
            "the GIF alone, once"
        );
        assert!(
            cx.read(|cx| cx.global::<ui::AttachmentsUi>().gif.is_none()),
            "the picker closed"
        );
        cx.update(|cx| {
            let left = ui::tray_of(&w.alice, channel, cx).entries();
            assert_eq!(left.len(), 1, "the other file stays in the tray");
            assert_eq!(left[0].name, "draft.bin");
            assert!(ui::tray_of(&w.alice, channel, cx).all_ready());
        });
        drop(w);
    }

    /// Reviewer I1: Enter on the draft while a picked GIF uploads sends the draft at once (not "not ready"), with the
    /// tray's own file and without the GIF, which then goes as its own message.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn enter_during_a_gif_upload_sends_the_draft_alone(cx: &mut TestAppContext) {
        let (w, to) = with_a_file_in_the_tray(cx, "t11-gifenter");
        let channel = w.general;
        cx.update(|cx| ui::send_gif(to.clone(), "cat.gif".to_owned(), gif_bytes(), cx));
        // The composer's send, as `Shell::send` does it, at once.
        let files = cx
            .update(|cx| ui::take_for_send(&w.alice, channel, cx))
            .expect("the draft's files are ready");
        assert_eq!(files.len(), 1, "only the tray's own file");
        let rx = w
            .alice
            .attachments()
            .send(channel, "the draft".into(), files, None);
        pump(cx, &w, "both messages", |s| posts(s, channel).len() == 2);
        let mut posted = posts(&w.alice.state().borrow(), channel);
        posted.sort();
        assert_eq!(
            posted,
            [
                (String::new(), vec!["cat.gif".to_owned()]),
                ("the draft".to_owned(), vec!["draft.bin".to_owned()]),
            ]
        );
        drop(rx);
        drop(w);
    }

    /// A GIF that could not be sent goes into the composer's tray, so nothing is lost (here: a channel this account
    /// has no group of, which refuses the upload).
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn a_gif_not_sent_goes_into_the_tray(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let w = world("t11-giffail");
        let nowhere = ChannelId([9; 16]);
        let to = Target {
            client: Some(w.alice.clone()),
            channel: Some(nowhere),
            window: None,
        };
        cx.update(|cx| ui::send_gif(to, "cat.gif".to_owned(), gif_bytes(), cx));
        assert!(
            cx.update(|cx| ui::gif_sending(&w.alice, nowhere, cx)),
            "the composer says the GIF is on its way"
        );
        let start = std::time::Instant::now();
        while cx.update(|cx| ui::tray_of(&w.alice, nowhere, cx).entries().is_empty()) {
            assert!(start.elapsed() < WAIT, "the GIF went into the tray");
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        let names: Vec<String> = cx.update(|cx| {
            ui::tray_of(&w.alice, nowhere, cx)
                .entries()
                .into_iter()
                .map(|e| e.name)
                .collect()
        });
        assert_eq!(names, ["cat.gif"]);
        // Final review R2 (Jonas 2026-11-26): the sending line goes, and the toast says where the GIF is.
        assert!(!cx.update(|cx| ui::gif_sending(&w.alice, nowhere, cx)));
        assert_eq!(
            cx.read(dilla_desktop_ui::components::toast::current)
                .as_deref(),
            Some(dilla_desktop::strings::t("gif.notSent")),
        );
        assert_eq!(
            dilla_desktop::strings::t("gif.notSent"),
            "GIF not sent: it's in your attachments."
        );
        drop(w);
    }

    /// A GIF whose send failed and which a full tray refuses is not "in your attachments": the toast is the tray's own
    /// refusal, and the tray keeps only its ten files.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn a_gif_the_full_tray_refuses_does_not_say_it_is_in_the_attachments(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let w = world("t11-giffull");
        let nowhere = ChannelId([9; 16]);
        let to = Target {
            client: Some(w.alice.clone()),
            channel: Some(nowhere),
            window: None,
        };
        let files: Vec<NewFile> = (0..10).map(|i| file(&format!("f{i}.bin"))).collect();
        let none = vec![None; 10];
        assert!(cx.update(|cx| ui::attach(to.clone(), files, none, cx)));
        cx.update(|cx| ui::send_gif(to, "cat.gif".to_owned(), gif_bytes(), cx));
        let start = std::time::Instant::now();
        while cx.update(|cx| ui::gif_sending(&w.alice, nowhere, cx)) {
            assert!(start.elapsed() < WAIT, "the failed send ends");
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| ui::tray_of(&w.alice, nowhere, cx).entries().len()),
            10
        );
        let toast = cx.read(dilla_desktop_ui::components::toast::current);
        assert_eq!(
            toast.as_deref(),
            Some(dilla_desktop::strings::t("shell.tray.tooMany"))
        );
        drop(w);
    }

    /// Final review R2 (Jonas 2026-11-26, "Show sending GIF"): from the pick until the GIF is sent, its composer says
    /// "Sending GIF…" (the line over the message box) and it is read out politely once; sent, the line goes and
    /// "gif sent." is read out. The draft's tray meanwhile stays usable (Enter is never blocked: see
    /// [`enter_during_a_gif_upload_sends_the_draft_alone`]).
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn a_gif_on_its_way_says_sending_until_it_is_sent(cx: &mut TestAppContext) {
        let (w, to) = with_a_file_in_the_tray(cx, "r2-gifsending");
        let channel = w.general;
        let window = cx.add_window(|_, _| Blank);
        let id = window.window_id();
        let to = Target {
            window: Some(id),
            ..to
        };
        cx.update(|cx| ui::send_gif(to, "cat.gif".to_owned(), gif_bytes(), cx));
        cx.run_until_parked();
        assert!(cx.update(|cx| ui::gif_sending(&w.alice, channel, cx)));
        let read = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, win, cx| {
                    dilla_desktop_ui::a11y::last_announcement(win, cx).map(|s| s.to_string())
                })
                .unwrap()
        };
        assert_eq!(read(cx).as_deref(), Some("Sending GIF…"));
        // The line is drawn over the message box while it goes: the tray slot has it even with the tray's own file.
        let drawn = |cx: &mut TestAppContext| {
            let ctx = dilla_desktop::slots::SlotCx {
                state: w.alice.state().borrow().clone(),
                client: Some(w.alice.clone()),
                channel: Some(channel),
                ..Default::default()
            };
            window
                .update(cx, |_, win, cx| {
                    dilla_desktop::screens::attachments::tray(&ctx, win, cx).is_some()
                })
                .unwrap()
        };
        assert!(drawn(cx));
        // Another channel of the same client says nothing.
        assert!(!cx.update(|cx| ui::gif_sending(&w.alice, ChannelId([9; 16]), cx)));
        pump(cx, &w, "the GIF's message", |s| {
            posts(s, channel)
                .iter()
                .any(|(_, files)| files == &["cat.gif".to_owned()])
        });
        let start = std::time::Instant::now();
        while cx.update(|cx| ui::gif_sending(&w.alice, channel, cx)) {
            assert!(
                start.elapsed() < WAIT,
                "the sending line goes once it is sent"
            );
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.run_until_parked();
        assert_eq!(read(cx).as_deref(), Some("gif sent."));
        drop(w);
    }

    /// Final review R5: a GIF picked before a sign-out or Forget released its client is never posted, though its upload
    /// was already running; the sending line goes with the release.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn a_gif_picked_before_a_release_is_never_posted(cx: &mut TestAppContext) {
        let (w, to) = with_a_file_in_the_tray(cx, "r5-gifrelease");
        let channel = w.general;
        cx.update(|cx| ui::send_gif(to, "cat.gif".to_owned(), gif_bytes(), cx));
        assert!(cx.update(|cx| ui::gif_sending(&w.alice, channel, cx)));
        cx.update(|cx| ui::release(&w.alice, cx));
        assert!(
            !cx.update(|cx| ui::gif_sending(&w.alice, channel, cx)),
            "the release takes the sending line"
        );
        // Long enough for the upload and its post (a few hundred ms against the test host), had it gone on.
        for _ in 0..150 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        let gifs = posts(&w.alice.state().borrow(), channel)
            .into_iter()
            .filter(|(_, files)| files == &["cat.gif".to_owned()])
            .count();
        assert_eq!(gifs, 0, "the released client's GIF was posted");
        drop(w);
    }

    /// Review M4 (the security half of each window's target): with two clients in two windows on the same channel, a
    /// paste or a drop in each window goes through that window's own client.
    #[gpui::test]
    #[ignore = "needs dilla-testhost and the WASI core"]
    fn each_window_attaches_through_its_own_client(cx: &mut TestAppContext) {
        let w = world("t28-targets");
        let channel = w.general;
        let a = cx.add_window(|_, _| Blank);
        let b = cx.add_window(|_, _| Blank);
        a.update(cx, |_, win, cx| {
            ui::track(win, Some(w.alice.clone()), Some(channel), cx)
        })
        .unwrap();
        b.update(cx, |_, win, cx| {
            ui::track(win, Some(w.bob.clone()), Some(channel), cx)
        })
        .unwrap();
        let in_a = a.update(cx, |_, win, cx| ui::target(win, cx)).unwrap();
        let in_b = b.update(cx, |_, win, cx| ui::target(win, cx)).unwrap();
        assert!(
            in_a.client
                .as_ref()
                .is_some_and(|c| Rc::ptr_eq(c, &w.alice)),
            "A's paste goes through alice's client"
        );
        assert!(
            in_b.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, &w.bob)),
            "B's paste goes through bob's client"
        );
        assert_eq!((in_a.channel, in_b.channel), (Some(channel), Some(channel)));
        // A drop in B lands in bob's tray only.
        cx.update(|cx| {
            ui::attach(in_b, vec![file("bob.bin")], vec![None], cx);
            assert_eq!(ui::tray_of(&w.bob, channel, cx).entries().len(), 1);
            assert!(ui::tray_of(&w.alice, channel, cx).entries().is_empty());
        });
        drop(w);
    }
}

/// Final review I5: the DM GIF notice belongs to the window it asks in, and a release of its client (Forget, Sign out,
/// an instance's Remove) drops it, so the store can close; an answer that comes back after the release shows nothing.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_dm_gif_notice_is_per_window_and_goes_with_its_client(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;

    use dilla_client::state::{ChannelId, CommunityId};
    use dilla_client::testing::host as world;
    use dilla_desktop::screens::attachments::ui::{self, DmNotice};

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("i5-notice", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "i5"));
    let client = Rc::new(rt.block_on(world::start(&alice)));
    cx.update(dilla_desktop::install);
    let one = cx
        .add_empty_window()
        .update(|window, _| window.window_handle().window_id());
    let two = cx
        .add_empty_window()
        .update(|window, _| window.window_handle().window_id());
    let notice = |owner| DmNotice {
        channel: ChannelId([3; 16]),
        community: CommunityId([1; 16]),
        server: "Midgard".into(),
        client: client.clone(),
        owner,
    };
    let (a, b) = (notice(one), notice(two));
    cx.update(|cx| ui::show_dm_notice(a, cx));
    assert!(cx.update(|cx| ui::dm_notice(one, cx)).is_some());
    assert!(
        cx.update(|cx| ui::dm_notice(two, cx)).is_none(),
        "only the window it asked in shows it"
    );
    // The other window's own notice does not replace or close the first.
    cx.update(|cx| ui::show_dm_notice(b, cx));
    assert!(cx.update(|cx| ui::dm_notice(one, cx)).is_some());
    cx.update(|cx| ui::dismiss_dm_notice(two, cx));
    assert!(cx.update(|cx| ui::dm_notice(one, cx)).is_some());
    assert!(cx.update(|cx| ui::dm_notice(two, cx)).is_none());

    cx.update(|cx| dilla_desktop::release::release_client(&client, cx));
    assert!(
        cx.update(|cx| ui::dm_notice(one, cx)).is_none(),
        "the notice went"
    );
    // A notice whose read answered after the release is not shown.
    let late = notice(one);
    cx.update(|cx| ui::show_dm_notice(late, cx));
    assert!(cx.update(|cx| ui::dm_notice(one, cx)).is_none());
    assert_eq!(
        Rc::strong_count(&client),
        1,
        "nothing but the caller holds the client"
    );
    Rc::try_unwrap(client).ok().expect("the last handle").stop();
}

/// Re-review N2: a DM GIF notice whose read answers after its window closed is not kept anywhere (not in the closed
/// window's spare slot either), so it holds no client: a later release of that client finds nothing holding it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_dm_gif_notice_for_a_closed_window_holds_no_client(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;

    use dilla_client::state::{ChannelId, CommunityId};
    use dilla_client::testing::host as world;
    use dilla_desktop::screens::attachments::ui::{self, DmNotice};

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("n2-notice", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "n2"));
    let client = Rc::new(rt.block_on(world::start(&alice)));
    cx.update(dilla_desktop::install);
    let vcx = cx.add_empty_window();
    let window = vcx.update(|window, _| window.window_handle().window_id());
    // The window closes (the close hook's fan-out) while the notice's read is out.
    vcx.update(|window, cx| {
        dilla_desktop::windows::on_closed(cx, window.window_handle().window_id());
        window.remove_window();
    });
    cx.run_until_parked();
    let late = DmNotice {
        channel: ChannelId([3; 16]),
        community: CommunityId([1; 16]),
        server: "Midgard".into(),
        client: client.clone(),
        owner: window,
    };
    cx.update(|cx| ui::show_dm_notice(late, cx));
    assert!(cx.update(|cx| ui::dm_notice(window, cx)).is_none());
    assert_eq!(
        Rc::strong_count(&client),
        1,
        "nothing holds the client for a closed window"
    );
    Rc::try_unwrap(client).ok().expect("the last handle").stop();
}

/// Task 17 (Jonas 2026-11-30, the Signal prototype): a posted GIF that plays keeps its "GIF" mark at the top left. The
/// mark went whenever the whole GIF had landed and played (`moving`), which is nearly always.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_playing_gif_still_shows_its_label(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::Client;
    use dilla_client::state::messages::Attachment;
    use dilla_client::state::{ChannelId, TimelineItem, TimelineItemState};
    use dilla_client::testing::host as world;
    use dilla_desktop::screens::attachments::attachment_cards;
    use dilla_desktop::screens::attachments::ui::{self, CardKey, GifPlay, ImageKey, Slot};
    use dilla_desktop::slots::SlotCx;
    use gpui::{Context, Image, ImageFormat, IntoElement, ParentElement, Render, Styled, Window};

    /// A 1x1 GIF89a of two frames, 100ms each.
    const TWO_FRAMES: &[u8] = &[
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x21, 0xf9, 0x04,
        0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x02, 0x02, 0x4c, 0x01, 0x00, 0x3b,
    ];

    struct Card {
        client: Rc<Client>,
        channel: ChannelId,
        item: TimelineItem,
    }

    impl Render for Card {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ctx = SlotCx {
                client: Some(self.client.clone()),
                channel: Some(self.channel),
                ..SlotCx::default()
            };
            let extra = attachment_cards(&self.item, &ctx, window, cx);
            gpui::div().size_full().children(extra.map(|e| e.element))
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t17-gif-label", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "t17"));
    let client = Rc::new(rt.block_on(world::start(&alice)));
    cx.update(dilla_desktop::install);

    let channel = ChannelId([3; 16]);
    let seq = 5;
    let owner = ui::owner_of(&client);
    let gif = Arc::new(Image::from_bytes(ImageFormat::Gif, TWO_FRAMES.to_vec()));
    // The thumbnail and the whole GIF have landed, and the card may play: it is visible and has not played yet.
    cx.update(|cx| {
        let u = ui::ui(cx);
        for thumb in [true, false] {
            let key = ImageKey {
                client: owner,
                channel,
                seq,
                index: 0,
                thumb,
            };
            u.images.insert(key, Slot::Ready(gif.clone()));
        }
        u.gif_plays.insert(
            CardKey {
                client: owner,
                channel,
                seq,
                index: 0,
            },
            GifPlay {
                visible: true,
                since: None,
            },
        );
    });
    let item = TimelineItem {
        provenance: Default::default(),
        previews: Vec::new(),
        key: "m1".into(),
        state: TimelineItemState::Ok,
        reason: String::new(),
        sender_user: None,
        sender_device: None,
        own: false,
        bot: false,
        ts: 0,
        body: String::new(),
        msg_id: None,
        seq: Some(seq),
        edited: false,
        reply: None,
        reactions: Vec::new(),
        pinned: false,
        attachments: vec![Attachment {
            index: 0,
            size: 1024,
            mime: "image/gif".into(),
            name: "tall.gif".into(),
            state: Default::default(),
        }],
        mention: false,
        actions: Vec::new(),
    };
    let card_client = client.clone();
    let (_, vcx) = cx.add_window_view(move |_, _| Card {
        client: card_client,
        channel,
        item,
    });
    vcx.run_until_parked();
    let played = vcx.update(|_, cx| ui::ui(cx).gif_plays.values().next().and_then(|p| p.since));
    assert!(played.is_some(), "the GIF plays");
    assert!(
        vcx.debug_bounds("attachment-m1-0-gif").is_some(),
        "a playing GIF keeps its mark"
    );
}

/// Task 4 (spec §2, "Play only while visible"), drawn: a playing GIF card holds its decoded frames while it is drawn; once
/// its row is no longer drawn, the frame end after the log (`gifs_frame_end`) lets them go (the slot, and GPUI's decode
/// through `release_pictures`) while its still and its five minutes stay.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_gif_card_off_screen_lets_go_of_its_frames(cx: &mut gpui::TestAppContext) {
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::Client;
    use dilla_client::state::messages::Attachment;
    use dilla_client::state::{ChannelId, TimelineItem, TimelineItemState};
    use dilla_client::testing::host as world;
    use dilla_desktop::screens::attachments::ui::{self, CardKey, GifPlay, ImageKey, Slot};
    use dilla_desktop::screens::attachments::{attachment_cards, gifs_frame_end};
    use dilla_desktop::slots::SlotCx;
    use gpui::{Context, Image, ImageFormat, IntoElement, ParentElement, Render, Styled, Window};

    /// A 1x1 GIF89a of two frames, 100ms each.
    const TWO_FRAMES: &[u8] = &[
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x21, 0xf9, 0x04,
        0x00, 0x0a, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x02, 0x02, 0x4c, 0x01, 0x00, 0x3b,
    ];
    /// Its still: one frame.
    const STILL: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x4c\x01\x00\x3b";

    /// The card's row, drawn while `shown`, then the frame end, as the shell places it after the log.
    struct Log {
        client: Rc<Client>,
        channel: ChannelId,
        item: TimelineItem,
        shown: bool,
    }

    impl Render for Log {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ctx = SlotCx {
                client: Some(self.client.clone()),
                channel: Some(self.channel),
                ..SlotCx::default()
            };
            let extra = self
                .shown
                .then(|| attachment_cards(&self.item, &ctx, window, cx))
                .flatten();
            gpui::div()
                .relative()
                .size_full()
                .children(extra.map(|e| e.element))
                .child(gifs_frame_end(window.window_handle().window_id()))
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t4-gif-memory", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "t4"));
    let client = Rc::new(rt.block_on(world::start(&alice)));
    cx.update(dilla_desktop::install);

    let channel = ChannelId([3; 16]);
    let seq = 5;
    let owner = ui::owner_of(&client);
    let key = |thumb| ImageKey {
        client: owner,
        channel,
        seq,
        index: 0,
        thumb,
    };
    let card = CardKey {
        client: owner,
        channel,
        seq,
        index: 0,
    };
    // The still and the whole GIF have landed, and the card may play: it is visible and has not played yet.
    cx.update(|cx| {
        let u = ui::ui(cx);
        let still = Arc::new(Image::from_bytes(ImageFormat::Gif, STILL.to_vec()));
        let gif = Arc::new(Image::from_bytes(ImageFormat::Gif, TWO_FRAMES.to_vec()));
        u.images.insert(key(true), Slot::Ready(still));
        u.images.insert(key(false), Slot::Ready(gif));
        u.gif_plays.insert(
            card,
            GifPlay {
                visible: true,
                since: None,
            },
        );
    });
    let item = TimelineItem {
        provenance: Default::default(),
        previews: Vec::new(),
        key: "m1".into(),
        state: TimelineItemState::Ok,
        reason: String::new(),
        sender_user: None,
        sender_device: None,
        own: false,
        bot: false,
        ts: 0,
        body: String::new(),
        msg_id: None,
        seq: Some(seq),
        edited: false,
        reply: None,
        reactions: Vec::new(),
        pinned: false,
        attachments: vec![Attachment {
            index: 0,
            size: 1024,
            mime: "image/gif".into(),
            name: "tall.gif".into(),
            state: Default::default(),
        }],
        mention: false,
        actions: Vec::new(),
    };
    let log_client = client.clone();
    let (log, vcx) = cx.add_window_view(move |_, _| Log {
        client: log_client,
        channel,
        item,
        shown: true,
    });
    vcx.run_until_parked();
    let since = vcx.update(|_, cx| ui::ui(cx).gif_plays[&card].since);
    assert!(since.is_some(), "the GIF plays");
    vcx.update(|_, cx| {
        let u = ui::ui(cx);
        assert!(
            matches!(u.images.get(&key(false)), Some(Slot::Ready(_))),
            "drawn, it keeps its frames"
        );
        assert!(
            u.holders.get(&key(false)).is_some_and(|h| h.card),
            "its card holds them"
        );
    });
    let before = ui::released_count();
    // Its row is no longer drawn (scrolled out of the log).
    vcx.update(|_, cx| {
        log.update(cx, |l, cx| {
            l.shown = false;
            cx.notify();
        })
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let u = ui::ui(cx);
        assert!(!u.images.contains_key(&key(false)), "its frames went");
        assert!(!u.holders.contains_key(&key(false)));
        assert!(!u.image_bytes.contains_key(&key(false)));
        assert!(
            matches!(u.images.get(&key(true)), Some(Slot::Ready(_))),
            "its still stays"
        );
        assert_eq!(
            u.gif_plays[&card].since, since,
            "its five minutes keep counting"
        );
    });
    assert_eq!(
        ui::released_count(),
        before + 1,
        "GPUI's decode was released"
    );
}
