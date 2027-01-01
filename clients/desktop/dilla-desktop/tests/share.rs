//! Parity plan Package 1: a share's capture belongs to one window's call (beta.5 `screen-capture.spec.ts`).
//!
//! The windows run real instances (dillad and its SFU, as tests/voice.rs's call tests); the share's source is a
//! recording one ([`Recorder`]): it counts the sources opened and alive, so a test sees the capture start and stop
//! without a screen.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::state::{AppState, ChannelId};
use dilla_desktop::screens::share_picker::{self, Found, Listing, apps};
use dilla_desktop::screens::voice::session::{MediaSession, SourceFactory};
use dilla_desktop::screens::voice::{self, ShareSources, TileKey};
use dilla_desktop_ui::components::share_picker::{PrimaryLabel, TileKind};
use dilla_media::app_audio::{AppSource, NoWindowSound};
use dilla_media::sources::desktop::{DesktopSource, SourceKind};
use dilla_media::{CaptureSource, Pull, ShareKind, ShareOptions, ShareResolution, TestPattern};
use gpui::{App, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div};

#[path = "../../dilla-client/tests/support/call_world.rs"]
mod call_world;

#[path = "support/media.rs"]
mod media_slot;

#[path = "../../dilla-media/tests/support/tone.rs"]
mod tone;
use media_slot::{MediaSlot, media_slot};

const CALL_WAIT: Duration = Duration::from_secs(45);

/// Counts the share sources opened, and those alive (not yet dropped).
#[derive(Default)]
struct Recorder {
    opened: AtomicUsize,
    /// By kind: the cameras, the screens.
    alive: Arc<[AtomicUsize; 2]>,
    /// How many times the picker listed the sources.
    listed: Arc<AtomicUsize>,
    /// The cancel flag the picker handed its latest listing (review I2).
    cancel: Arc<std::sync::Mutex<Option<share_picker::Cancel>>>,
}

/// A moving test pattern that tells its [`Recorder`] when it goes.
struct Tracked {
    pattern: TestPattern,
    alive: Arc<[AtomicUsize; 2]>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.alive[self.pattern.kind() as usize].fetch_sub(1, Ordering::SeqCst);
    }
}

impl CaptureSource for Tracked {
    fn kind(&self) -> ShareKind {
        self.pattern.kind()
    }
    fn size(&self) -> (u32, u32) {
        self.pattern.size()
    }
    fn fps(&self) -> u32 {
        self.pattern.fps()
    }
    fn pull(&mut self) -> Pull {
        self.pattern.pull()
    }
}

impl Recorder {
    fn install(self: &Arc<Self>, cx: &mut TestAppContext) {
        let rec = self.clone();
        let listed = self.listed.clone();
        let cancel = self.cancel.clone();
        cx.update(|cx| {
            // No application plays (the sound row's list; never the real audio server's here).
            apps::set_lister(Arc::new(|| Ok(Vec::new())), cx);
            // The picker offers one screen and one window (no thumbnails: no display here).
            share_picker::set_lister(
                Arc::new(move |flag: share_picker::Cancel| {
                    listed.fetch_add(1, Ordering::SeqCst);
                    *cancel.lock().unwrap() = Some(flag);
                    vec![
                        Found {
                            source: DesktopSource {
                                kind: SourceKind::Screen,
                                id: 1,
                                title: "Display 1".to_owned(),
                                owner: None,
                            },
                            thumbnail: None,
                        },
                        Found {
                            source: DesktopSource {
                                kind: SourceKind::Window,
                                id: 7,
                                title: "Notes".to_owned(),
                                owner: None,
                            },
                            thumbnail: None,
                        },
                    ]
                    .into()
                }),
                cx,
            );
            cx.set_global(ShareSources(Arc::new(move |r| {
                rec.opened.fetch_add(1, Ordering::SeqCst);
                rec.alive[r.kind as usize].fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Tracked {
                    pattern: TestPattern::new(r.kind, 320, 180, 15),
                    alive: rec.alive.clone(),
                }) as Box<dyn CaptureSource>)
            })));
        });
    }

    fn alive(&self) -> usize {
        self.alive_of(ShareKind::Camera) + self.alive_of(ShareKind::Screen)
    }

    fn alive_of(&self, kind: ShareKind) -> usize {
        self.alive[kind as usize].load(Ordering::SeqCst)
    }

    fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    fn listed(&self) -> usize {
        self.listed.load(Ordering::SeqCst)
    }

    /// Whether the latest listing was told to stop (its picker closed).
    fn listing_cancelled(&self) -> bool {
        self.cancel
            .lock()
            .unwrap()
            .as_ref()
            .expect("a listing ran")
            .load(Ordering::SeqCst)
    }
}

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A window that draws its open picker over nothing, as the shell draws its overlays.
struct PickerHost;

impl Render for PickerHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(share_picker::overlay(window, cx))
    }
}

struct World {
    rt: tokio::runtime::Runtime,
    _host: call_world::Host,
    alice: Rc<dilla_client::Client>,
    bob: Rc<dilla_client::Client>,
    voice: ChannelId,
    /// A second voice channel of the community (only [`world_with_two`]'s): where a move goes.
    upstairs: Option<ChannelId>,
    _slot: MediaSlot,
}

fn world(tag: &'static str) -> World {
    world_of(tag, false)
}

/// [`world`] with a second voice channel ([`World::upstairs`]).
fn world_with_two(tag: &'static str) -> World {
    world_of(tag, true)
}

fn world_of(tag: &'static str, two: bool) -> World {
    let slot = media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (host, alice, bob, voice, upstairs) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let bob = call_world::sign_up(&host, &invite, "bob", tag).await;
        let (host, alice, bob, voice, upstairs) = tokio::task::spawn_blocking(move || {
            let (c, v) = call_world::voice_community(&host, &alice, &[&bob]);
            let upstairs = two.then(|| {
                let (u, _, _) = call_world::ds_of(&host, &alice)
                    .create_channel(&c, 1, "upstairs")
                    .unwrap();
                ChannelId(u)
            });
            call_world::clear_session(&alice);
            call_world::clear_session(&bob);
            (host, alice, bob, ChannelId(v), upstairs)
        })
        .await
        .unwrap();
        let a = call_world::start(&alice).await;
        call_world::connected(&a).await;
        a.voice().start();
        let b = call_world::start(&bob).await;
        call_world::connected(&b).await;
        b.voice().start();
        for c in [&a, &b] {
            until(c, "the voice channels are listed", |s| {
                s.channel(voice).is_some() && upstairs.is_none_or(|u| s.channel(u).is_some())
            })
            .await;
        }
        (host, a, b, voice, upstairs)
    });
    World {
        rt,
        _host: host,
        alice: Rc::new(alice),
        bob: Rc::new(bob),
        voice,
        upstairs,
        _slot: slot,
    }
}

async fn until(
    client: &dilla_client::Client,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    let mut rx = client.state();
    let deadline = Instant::now() + CALL_WAIT;
    loop {
        let s = rx.borrow_and_update().clone();
        if pred(&s) {
            return s;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            call_world::never(client, what);
        }
        let _ = tokio::time::timeout(left.min(Duration::from_millis(500)), rx.changed()).await;
    }
}

/// A member's row reaches the host: the server mute and its undo, Move to (out of the room they are in, into the one that
/// was chosen), Disconnect, and Kick with its question. Each is seen in Bob's own state too, which the host tells him.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_member_row_s_menu_acts_at_the_host(cx: &mut TestAppContext) {
    use dilla_client::features::voice_moderation::moderated;
    use dilla_desktop::screens::members;
    use dilla_desktop::screens::person_menu::{self, Origin, PersonAt};
    let w = world_with_two("t-row-menu");
    cx.executor().allow_parking();
    let upstairs = w.upstairs.expect("a second voice channel");
    cx.update(dilla_desktop::install);
    let (a, b) = (window_for(cx, &w.alice), window_for(cx, &w.bob));
    let bob = w.bob.state().borrow().account.user_id.expect("bob is in");
    let community = {
        let s = w.alice.state().borrow().clone();
        s.channel(w.voice).expect("the channel").community_id
    };
    // Runs both windows until `pred` holds for Alice and for Bob.
    let both = |cx: &mut TestAppContext, what: &str, pred: &dyn Fn(&AppState) -> bool| {
        let deadline = Instant::now() + CALL_WAIT;
        let mut moved = Instant::now();
        loop {
            resync(cx, a.window_id(), &w.alice);
            resync(cx, b.window_id(), &w.bob);
            cx.run_until_parked();
            let holds = |c: &dilla_client::Client| pred(&c.state().borrow());
            if holds(&w.alice) && holds(&w.bob) {
                return;
            }
            if Instant::now() >= deadline {
                let toast = cx.update(|cx| {
                    dilla_desktop_ui::components::toast::current_in(a.window_id(), cx)
                });
                panic!("{what}: never; {toast:?}");
            }
            std::thread::sleep(Duration::from_millis(30));
            cx.executor().advance_clock(moved.elapsed());
            moved = Instant::now();
        }
    };
    // The item `id` of the menu of Bob's row, chosen as the menu does it.
    let choose = |cx: &mut TestAppContext, id: &str| {
        let ctx = dilla_desktop::slots::SlotCx {
            state: w.alice.state().borrow().clone(),
            client: Some(w.alice.clone()),
            community: Some(community),
            ..Default::default()
        };
        a.update(cx, |_, window, cx| {
            let wa = window.window_handle().window_id();
            let at = PersonAt::listed(&ctx.state, community, bob, Origin::Members);
            let items = person_menu::items(&ctx, community, &at, Default::default());
            let ids: Vec<_> = items.into_iter().flatten().map(|i| i.id).collect();
            assert!(ids.iter().any(|i| i == id), "{id} is offered: {ids:?}");
            person_menu::choose(wa, &ctx, community, &at, id, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    let rooms_of_bob = |s: &AppState| -> Vec<ChannelId> {
        let there = |c: &ChannelId| s.voice.participants(*c).iter().any(|p| p.user_id == bob);
        [w.voice, upstairs].into_iter().filter(there).collect()
    };
    cx.update(|cx| voice::join(w.voice, b.window_id(), cx));
    both(cx, "bob is in the first room", &|s| {
        rooms_of_bob(s) == [w.voice]
    });
    both(cx, "bob hears the room", &|s| {
        s.account.user_id != Some(bob) || s.voice.call.ping_ms.is_some()
    });
    // As the shell and the member list ask for it when they open.
    drop(w.alice.server_admin().load_access(community));
    let members = w.alice.members();
    w.rt.spawn(async move { members.open(community).await });
    w.rt.block_on(until(&w.alice, "alice's rights are read", |s| {
        let read = s.roles.access.get(&community).is_some_and(|a| a.loaded);
        let there = s.members.get(&community).into_iter().flatten();
        read && there.into_iter().any(|m| m.user_id == bob)
    }));
    choose(cx, "server-mute");
    both(cx, "bob is muted by the server", &|s| {
        moderated(s, community, bob) != 0
    });
    choose(cx, "server-unmute");
    both(cx, "bob is not muted any more", &|s| {
        moderated(s, community, bob) == 0
    });
    choose(cx, &format!("mod-move:{}", upstairs.hex()));
    both(cx, "bob is upstairs", &|s| rooms_of_bob(s) == [upstairs]);
    choose(cx, "disconnect");
    both(cx, "bob is in no room", &|s| rooms_of_bob(s).is_empty());
    choose(cx, "kick");
    cx.update(|cx| members::confirm(a.window_id(), cx));
    both(cx, "bob is out of the server", &|s| {
        let is_bob = s.account.user_id == Some(bob);
        !is_bob || s.communities.iter().all(|c| c.id != community)
    });
}

/// Runs the UI until `pred` holds (the window's voice area follows its client's state on each sync).
fn wait(cx: &mut TestAppContext, what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + CALL_WAIT;
    while !pred() {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "{what}: never");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Opens a window whose voice area follows `client`, as its shell does.
fn window_for(
    cx: &mut TestAppContext,
    client: &Rc<dilla_client::Client>,
) -> gpui::WindowHandle<Host> {
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    let state = client.state().borrow().clone();
    cx.update(|cx| voice::sync(id, state, Some(client), cx));
    w
}

/// Keeps `window`'s voice area on `client`'s newest state (the shell does it on every change).
fn resync(cx: &mut TestAppContext, w: gpui::WindowId, client: &Rc<dilla_client::Client>) {
    let state = client.state().borrow().clone();
    cx.update(|cx| voice::sync(w, state, Some(client), cx));
}

/// Runs the UI until `window`'s picker has listed the sources.
fn wait_listed(cx: &mut TestAppContext, window: gpui::WindowId) {
    let deadline = Instant::now() + CALL_WAIT;
    while !cx.read(|cx| share_picker::enumerated(window, cx)) {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "the picker never listed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The window becomes the focused one (the system's window activation).
fn focus(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>) {
    w.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

/// A press on the window's Share (the voice panel's, the DM box's): the share dialog opens.
fn press_share(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>) {
    focus(cx, w);
    w.update(cx, |_, window, cx| {
        voice::toggle_share(ShareKind::Screen, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

/// Joins alice's window to the call and opens her call and starts a screen share there; answers once it runs.
fn alice_shares(cx: &mut TestAppContext, w: &World, rec: &Recorder) -> gpui::WindowHandle<Host> {
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    press_share(cx, &a);
    wait_listed(cx, wa);
    assert_eq!(rec.opened(), 0, "nothing opens before a choice");
    assert!(share_screen_silently(cx, wa));
    w.rt.block_on(until(&w.alice, "alice's share is on", |s| {
        s.voice.share.screen
    }));
    resync(cx, wa, &w.alice);
    wait(cx, "the capture runs", || rec.alive() == 1);
    a
}

/// Holds (or lets go) the window's media session before it takes up a call's media link (`voice::hold_media_pickup`).
fn hold_pickup(cx: &mut TestAppContext, w: gpui::WindowId, hold: bool) {
    assert!(
        cx.update(|cx: &mut App| voice::session_of(w, cx)).is_some(),
        "the window has a media session"
    );
    cx.update(|cx| voice::hold_media_pickup(w, hold, cx));
}

/// Presses Share in `a` and picks the first screen in its picker; answers once the pick was made.
fn press_and_pick(cx: &mut TestAppContext, a: &gpui::WindowHandle<Host>) {
    let wa = a.window_id();
    press_share(cx, a);
    wait_listed(cx, wa);
    assert!(share_screen_silently(cx, wa));
    cx.run_until_parked();
}

/// Shares the first screen as the dialog offers it, untouched: without sound (share flow, 2026-12-16); whether it
/// started.
fn share_screen_silently(cx: &mut TestAppContext, window: gpui::WindowId) -> bool {
    cx.update(|cx| share_picker::share(window, &"screen:1".into(), cx))
}

/// Runs the UI (its clock following real time: a join from the UI waits on its timers) and keeps `window` on alice's
/// newest state until `pred` holds on it.
fn pump(
    cx: &mut TestAppContext,
    w: &World,
    window: gpui::WindowId,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    let deadline = Instant::now() + CALL_WAIT;
    let mut moved = Instant::now();
    loop {
        let s = w.alice.state().borrow().clone();
        if pred(&s) {
            resync(cx, window, &w.alice);
            return s;
        }
        if Instant::now() >= deadline {
            call_world::never(&w.alice, what);
        }
        resync(cx, window, &w.alice);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(30));
        cx.executor().advance_clock(moved.elapsed());
        moved = Instant::now();
    }
}

/// Share-drop flake (2026-11-26): the client reports the call `In` before the window's media session has taken up the
/// call's media link. A share pressed and picked in that gap is kept for the call and starts once the media is up (it
/// was dropped without a word, and the share never came on).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_share_pressed_before_the_media_takes_the_call_still_starts(cx: &mut TestAppContext) {
    let w = world("t-share-held");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    hold_pickup(cx, wa, true);
    cx.update(|cx| voice::join(w.voice, wa, cx));
    pump(cx, &w, wa, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    press_and_pick(cx, &a);
    assert!(
        w.alice.state().borrow().voice.call.ping_ms.is_none(),
        "the press came before the media took the call"
    );
    hold_pickup(cx, wa, false);
    w.rt.block_on(until(&w.alice, "alice's share is on", |s| {
        s.voice.share.screen
    }));
    wait(cx, "the capture runs", || rec.alive() == 1);
    assert_eq!(rec.opened(), 1);
}

/// As above, after a move: alice moves to another voice channel and her session takes up the new call only after a
/// while (as when the old room's close holds it). A share pressed in the new call meanwhile starts there.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_share_pressed_while_a_move_closes_the_old_room_starts_in_the_new_call(
    cx: &mut TestAppContext,
) {
    let w = world_with_two("t-share-move");
    cx.executor().allow_parking();
    let upstairs = w.upstairs.expect("a second voice channel");
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    let s = pump(cx, &w, wa, "alice's media is up in the first call", |s| {
        s.voice.call.phase == CallPhase::In
            && s.voice.call.channel == Some(w.voice)
            && s.voice.call.ping_ms.is_some()
    });
    let first = s.voice.call.call_id;
    hold_pickup(cx, wa, true);
    cx.update(|cx| voice::join(upstairs, wa, cx));
    let s = pump(cx, &w, wa, "alice is in the second call", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.channel == Some(upstairs)
    });
    assert_ne!(s.voice.call.call_id, first, "a new call");
    press_and_pick(cx, &a);
    hold_pickup(cx, wa, false);
    w.rt.block_on(until(
        &w.alice,
        "alice's share is on in the second call",
        |s| s.voice.share.screen && s.voice.call.channel == Some(upstairs),
    ));
    wait(cx, "the capture runs", || rec.alive() == 1);
    assert_eq!(rec.opened(), 1);
}

/// The other side of the same rule: a share pressed for one call never carries into the next. Alice presses and picks
/// while her session has not taken up the call, then leaves and joins another voice channel (a new call id: a rejoin of
/// the same channel within seconds is the same call, whose room has not finished): nothing opens there.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_press_for_an_earlier_call_does_not_carry_over(cx: &mut TestAppContext) {
    let w = world_with_two("t-share-earlier");
    cx.executor().allow_parking();
    let upstairs = w.upstairs.expect("a second voice channel");
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    hold_pickup(cx, wa, true);
    cx.update(|cx| voice::join(w.voice, wa, cx));
    let s = pump(cx, &w, wa, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    let first = s.voice.call.call_id;
    press_and_pick(cx, &a);
    cx.update(|cx| voice::leave(wa, cx));
    pump(cx, &w, wa, "alice left the call", |s| {
        s.voice.call.phase == CallPhase::Idle
    });
    cx.update(|cx| voice::join(upstairs, wa, cx));
    let s = pump(cx, &w, wa, "alice is in the other channel's call", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.channel == Some(upstairs)
    });
    assert!(s.voice.call.call_id.is_some() && s.voice.call.call_id != first);
    hold_pickup(cx, wa, false);
    w.rt.block_on(until(&w.alice, "the new call's media is up", |s| {
        s.voice.call.ping_ms.is_some()
    }));
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(rec.opened(), 0, "the earlier call's press opened nothing");
    assert!(
        !w.alice.state().borrow().voice.share.screen,
        "nothing is shared"
    );
}

/// Security review S2: the person's leave cancels a share pressed in the call that the media session has not run yet,
/// even when the rejoin of the same channel is the same call (its room has not finished): nothing opens there.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_cancels_a_press_the_media_has_not_run(cx: &mut TestAppContext) {
    let w = world("t-share-leave");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    hold_pickup(cx, wa, true);
    cx.update(|cx| voice::join(w.voice, wa, cx));
    pump(cx, &w, wa, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    });
    press_and_pick(cx, &a);
    cx.update(|cx| voice::leave(wa, cx));
    pump(cx, &w, wa, "alice left the call", |s| {
        s.voice.call.phase == CallPhase::Idle
    });
    cx.update(|cx| voice::join(w.voice, wa, cx));
    pump(cx, &w, wa, "alice is in the channel's call again", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.channel == Some(w.voice)
    });
    hold_pickup(cx, wa, false);
    w.rt.block_on(until(&w.alice, "the rejoined call's media is up", |s| {
        s.voice.call.ping_ms.is_some()
    }));
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(rec.opened(), 0, "the left call's press opened nothing");
    assert!(
        !w.alice.state().borrow().voice.share.screen,
        "nothing is shared"
    );
}

/// screen-capture.spec.ts "owner navigation releases its native broker": closing the window whose call shares the
/// screen stops the capture at once (its media session goes, and with it the share's source).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn closing_the_owner_window_stops_its_capture(cx: &mut TestAppContext) {
    let w = world("t-share-close");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    cx.update(|cx| {
        dilla_desktop::windows::open_manager(cx, &dilla_desktop::Launch::empty(), false)
            .expect("the manager opens")
    });
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    assert_eq!(rec.opened(), 1);
    a.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    // At once, as the window goes: its media session's drop ends the call's media before it returns (only the room's
    // close runs on after), so the source is let go and the process's media router is free for the next call.
    assert_eq!(rec.alive(), 0, "the capture outlived its window");
    let router = dilla_media::transform::Router::get().expect("the dilla frame hook installs");
    let probe = dilla_media::transform::CallMedia::new();
    assert!(
        router.begin(probe.clone()).is_ok(),
        "the closed window's call media still holds the router"
    );
    router.end(&probe);
    w.rt.block_on(until(&w.alice, "the closed window's call is left", |s| {
        s.voice.call.phase == CallPhase::Idle
    }));
}

/// screen-capture.spec.ts "a foreign instance cannot stop or reconfigure the capture and stopping its track destroys the
/// broker": alice's window shares; bob's window (another instance) asks to stop a share and to change the stream quality.
/// Its requests go to its own session only: alice's capture runs on, opened once, and her share stays on. Alice's own
/// stop ends it and lets the source go.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn another_instance_cannot_stop_or_reconfigure_a_capture(cx: &mut TestAppContext) {
    let w = world("t-share-foreign");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    let b = window_for(cx, &w.bob);
    let wb = b.window_id();
    // Bob's window asks to share (which would stop a share it had) and to change the quality.
    press_share(cx, &b);
    cx.run_until_parked();
    // Bob's picker is bob's: a choice in it starts nothing in alice's call.
    if cx.read(|cx| share_picker::is_open(wb, cx)) {
        wait_listed(cx, wb);
        share_screen_silently(cx, wb);
    }
    let session_b = cx
        .update(|cx: &mut App| voice::session_of(wb, cx))
        .expect("bob's session");
    // Bob's request even names alice's call: it still reaches only his own session.
    let alices_call = w
        .alice
        .state()
        .borrow()
        .voice
        .call
        .call_id
        .expect("alice's call id");
    session_b.quality(
        ShareOptions {
            resolution: ShareResolution::P720,
            fps: 15,
        },
        alices_call,
    );
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(rec.opened(), 1, "nothing else was opened");
    assert_eq!(rec.alive(), 1, "alice's capture runs on");
    assert!(
        w.alice.state().borrow().voice.share.screen,
        "alice still shares"
    );
    // Alice's own stop ends her share and its source.
    press_share(cx, &a);
    w.rt.block_on(until(&w.alice, "alice's share is off", |s| {
        !s.voice.share.screen
    }));
    wait(cx, "alice's source is let go", || rec.alive() == 0);
    drop(session_b);
}

/// share.spec.ts "cancelling native screen selection publishes no video or sound and leaves the voice call usable": alice
/// presses Share, the picker lists the sources, and she cancels. Nothing was opened, her share stays off, and the call
/// goes on (she can still mute, and her microphone stays published).
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn cancel_publishes_nothing_and_the_call_goes_on(cx: &mut TestAppContext) {
    let w = world("t-share-cancel");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    press_share(cx, &a);
    wait_listed(cx, wa);
    cx.update(|cx| share_picker::cancel(wa, cx));
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!cx.read(|cx| share_picker::is_open(wa, cx)));
    assert_eq!(rec.opened(), 0, "no source was opened");
    let s = w.alice.state().borrow().clone();
    assert!(
        !s.voice.share.screen && !s.voice.share.camera,
        "nothing is shared"
    );
    assert_eq!(s.voice.call.phase, CallPhase::In, "the call goes on");
    w.alice.voice().set_muted(true);
    w.rt.block_on(until(&w.alice, "alice mutes", |s| s.voice.self_mute));
}

/// Jonas 2026-11-25 (the old client's session.ts `localScreen`): alice's window gets the frames her share sends, at the
/// size it sends them, for her own screen tile; once she stops, it holds none. Sizes only, never pixels.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_own_share_s_sent_frames_reach_its_window_until_it_stops(cx: &mut TestAppContext) {
    let w = world("t-share-self-view");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    let session = cx
        .update(|cx: &mut App| voice::session_of(a.window_id(), cx))
        .expect("alice's session");
    let sent = |kind| {
        session
            .local_videos()
            .get(&kind)
            .map(|f| (f.width, f.height, f.bgra.len()))
    };
    wait(cx, "alice's own share frame", || {
        sent(ShareKind::Screen).is_some()
    });
    assert_eq!(
        sent(ShareKind::Screen),
        Some((320, 180, 320 * 180 * 4)),
        "the sent size"
    );
    assert_eq!(sent(ShareKind::Camera), None, "no camera is sent");
    press_share(cx, &a);
    w.rt.block_on(until(&w.alice, "alice's share is off", |s| {
        !s.voice.share.screen
    }));
    wait(cx, "the own share frame goes", || {
        session.local_videos().is_empty()
    });
    drop(session);
}

/// A press on the window's Camera.
fn press_camera(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>) {
    focus(cx, w);
    w.update(cx, |_, window, cx| {
        voice::toggle_share(ShareKind::Camera, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

/// "Camera on takes forever" (2026-12-12): alice's camera through the real media session, instance and SFU. Her own
/// tile has the camera's picture first (the preview), then the instance grants the slot and the camera is up, opened
/// once. Pressed again, it stops: the own picture goes and the capture is let go.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_camera_shows_on_the_own_tile_then_goes_live(cx: &mut TestAppContext) {
    use dilla_client::state::voice::CameraStart;
    let w = world("t-camera-up");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("alice's session");
    press_camera(cx, &a);
    wait(cx, "alice's own camera frame", || {
        session.local_videos().contains_key(&ShareKind::Camera)
    });
    w.rt.block_on(until(&w.alice, "alice's camera is up", |s| {
        s.voice.share.camera && s.voice.camera_start == CameraStart::Idle
    }));
    assert_eq!(rec.opened(), 1, "opened once");
    assert_eq!(rec.alive(), 1);
    resync(cx, wa, &w.alice);
    press_camera(cx, &a);
    w.rt.block_on(until(&w.alice, "alice's camera is off", |s| {
        !s.voice.share.camera
    }));
    wait(cx, "the own camera frame goes", || {
        session.local_videos().is_empty()
    });
    wait(cx, "the capture is let go", || rec.alive() == 0);
    assert_eq!(rec.opened(), 1, "never opened again");
    drop(session);
}

/// Alice's window in the call, her microphone open at the audio path.
fn alice_talks(cx: &mut TestAppContext, w: &World) -> (gpui::WindowHandle<Host>, Rc<MediaSession>) {
    talks(cx, w, &w.alice)
}

/// The window of `who` in the call, their microphone open at the audio path.
fn talks(
    cx: &mut TestAppContext,
    w: &World,
    who: &Rc<dilla_client::Client>,
) -> (gpui::WindowHandle<Host>, Rc<MediaSession>) {
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    Arc::new(Recorder::default()).install(cx);
    let a = window_for(cx, who);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(who, "the call is joined", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, who);
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("the session");
    // Held from here in push-to-talk mode; nothing in the other mode.
    who.voice().set_ptt_held(true);
    wait(cx, "the microphone is open", || {
        session.mic_muted() == Some(false)
    });
    (a, session)
}

/// Runs the UI until the held share request was reached: the call's loop awaits its answer from here on.
fn wait_reached(cx: &mut TestAppContext, mut reached: tokio::sync::oneshot::Receiver<()>) {
    wait(cx, "the share request goes out", || {
        reached.try_recv().is_ok()
    });
}

/// 2026-12-25: a mute was applied only between two things the call's loop did, so everything said while a camera start
/// waited for the instance was sent, with the interface showing "muted". The microphone closes while the start waits.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_mute_closes_the_microphone_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world("t-mute-camera");
    let (a, session) = alice_talks(cx, &w);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(session.mic_muted(), Some(false), "open until the press");
    w.alice.voice().set_muted(true);
    wait(
        cx,
        "the microphone closes while the camera start waits",
        || session.mic_muted() == Some(true),
    );
    assert!(!w.alice.state().borrow().voice.share.camera, "still held");
    let _ = release.send(());
    drop(session);
}

/// As above, in push-to-talk mode: the key is let go while a camera start waits.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn letting_go_of_push_to_talk_closes_it_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world("t-ptt-camera");
    w.alice.prefs().set("voice.mode", &"ptt").unwrap();
    let (a, session) = alice_talks(cx, &w);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(
        session.mic_muted(),
        Some(false),
        "open while the key is held"
    );
    w.alice.voice().set_ptt_held(false);
    wait(
        cx,
        "the microphone closes while the camera start waits",
        || session.mic_muted() == Some(true),
    );
    assert!(!w.alice.state().borrow().voice.share.camera, "still held");
    let _ = release.send(());
    drop(session);
}

/// As above, for a deafen while a camera stop waits for the instance to take the slot back.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_deafen_closes_it_while_a_camera_stop_waits(cx: &mut TestAppContext) {
    use dilla_client::state::voice::CameraStart;
    let w = world("t-deafen-camera");
    let (a, session) = alice_talks(cx, &w);
    press_camera(cx, &a);
    w.rt.block_on(until(&w.alice, "alice's camera is up", |s| {
        s.voice.share.camera && s.voice.camera_start == CameraStart::Idle
    }));
    resync(cx, a.window_id(), &w.alice);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(session.mic_muted(), Some(false), "open until the press");
    w.alice.voice().set_deafened(true);
    wait(
        cx,
        "the microphone closes while the camera stop waits",
        || session.mic_muted() == Some(true),
    );
    wait(cx, "and the speaker with it", || {
        session.speaker_deafened() == Some(true)
    });
    assert!(
        !w.alice.state().borrow().voice.share.camera,
        "off from the press on"
    );
    let _ = release.send(());
    drop(session);
}

/// The client's publisher is busy, so no state says what was pressed: each press closes the microphone all the same. (That
/// an unmute waits for the state is `an_unmute_waits_for_the_state`'s, in dilla-call-session's `mic.rs`.)
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_mute_closes_the_microphone_while_the_publisher_is_busy(cx: &mut TestAppContext) {
    let w = world("t-mute-publisher");
    let (_a, session) = alice_talks(cx, &w);
    let voice = w.alice.voice();
    let hold = w.alice.hold_publisher();
    voice.set_muted(true);
    wait(cx, "the mute closes the microphone", || {
        session.mic_muted() == Some(true)
    });
    assert_eq!(session.speaker_deafened(), Some(false));
    voice.toggle_deafen();
    wait(cx, "the deafen closes the speaker", || {
        session.speaker_deafened() == Some(true)
    });
    let state = w.alice.state().borrow().clone();
    assert!(!state.voice.self_mute && !state.voice.self_deaf, "held");
    // The state catches up, and is held again: the unmute waits for it.
    let _ = hold.send(());
    w.rt.block_on(until(&w.alice, "the presses are published", |s| {
        s.voice.self_mute && s.voice.self_deaf
    }));
    let hold = w.alice.hold_publisher();
    voice.set_muted(false);
    let _ = hold.send(());
    wait(cx, "it opens with the state", || {
        session.mic_muted() == Some(false)
    });
    drop(session);
}

/// `/mute` typed right after an unmute that is not published yet: it is no call that "changes nothing", the microphone ends
/// muted. `/undeafen` typed right after a mute that is not published yet keeps that mute, and so does one after a `/mute`
/// typed while only deafened.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_typed_mute_right_after_an_unmute_is_not_lost(cx: &mut TestAppContext) {
    use dilla_desktop::screens::commands;
    let w = world("t-typed-mute");
    let (a, session) = alice_talks(cx, &w);
    let voice = w.alice.voice();
    voice.set_muted(true);
    // Also shows that the call's follower runs: until the join first waits, it does not.
    wait(cx, "the microphone closes", || {
        session.mic_muted() == Some(true)
    });
    let state =
        w.rt.block_on(until(&w.alice, "alice mutes", |s| s.voice.self_mute));
    let ctx = dilla_desktop::slots::SlotCx {
        community: state.voice.call.community,
        channel: Some(w.voice),
        state,
        client: Some(w.alice.clone()),
        ..Default::default()
    };
    let hold = w.alice.hold_publisher();
    voice.set_muted(false);
    let id = a.window_id();
    cx.update(|cx| commands::on_send(&ctx, "/mute", &|t| t.to_owned(), id, cx));
    let ask = *voice.mic_ask().borrow();
    assert!(ask.muted, "the command mutes again");
    // The last press of the queue shows that the ones before it are applied.
    voice.set_ptt_held(false);
    let _ = hold.send(());
    let s =
        w.rt.block_on(until(&w.alice, "the presses are published", |s| {
            !s.voice.ptt_held
        }));
    assert!(s.voice.self_mute, "and she ends muted");
    assert_eq!(session.mic_muted(), Some(true));

    // Open again, then a mute that is not published yet and `/undeafen`.
    voice.set_muted(false);
    wait(cx, "the microphone opens", || {
        session.mic_muted() == Some(false)
    });
    let ctx = dilla_desktop::slots::SlotCx {
        state: w.alice.state().borrow().clone(),
        ..ctx
    };
    let typed = |cx: &mut TestAppContext, draft: &str| {
        cx.update(|cx| commands::on_send(&ctx, draft, &|t| t.to_owned(), id, cx));
        *voice.mic_ask().borrow()
    };
    let hold = w.alice.hold_publisher();
    voice.set_muted(true);
    let ask = typed(cx, "/undeafen");
    assert!(ask.muted && !ask.deafened, "the mute is kept");
    voice.set_ptt_held(true);
    let _ = hold.send(());
    let s = w.rt.block_on(until(&w.alice, "the mute is published", |s| {
        s.voice.ptt_held
    }));
    assert!(s.voice.self_mute, "she ends muted");
    // It was open before this mute, and closes on another thread.
    wait(cx, "the microphone closes", || {
        session.mic_muted() == Some(true)
    });

    // Only deafened, `/mute`, `/undeafen`.
    voice.set_muted(false);
    voice.set_deafened(true);
    let ask = typed(cx, "/mute");
    assert!(ask.muted && ask.deafened, "the mute is recorded");
    let ask = typed(cx, "/undeafen");
    assert!(ask.muted && !ask.deafened, "and outlives the deafen");
    voice.set_ptt_held(false);
    let s =
        w.rt.block_on(until(&w.alice, "all of it is published", |s| {
            !s.voice.ptt_held
        }));
    assert!(s.voice.self_mute && !s.voice.self_deaf, "she ends muted");
    wait(cx, "the speaker is back, the microphone is not", || {
        session.speaker_deafened() == Some(false) && session.mic_muted() == Some(true)
    });
    drop((ctx, session));
}

/// Whether the user panel's button `name` is drawn pressed.
fn panel_pressed(cx: &mut gpui::VisualTestContext, name: &str) -> bool {
    cx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let tree = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        let button = tree.nodes.iter().find(|(_, n)| n.label() == Some(name));
        button.expect("the button is drawn").1.toggled() == Some(gpui::accesskit::Toggled::True)
    })
}

/// The shell's own buttons, with the publisher busy: a press on mute closes the microphone and is drawn at once, though the
/// state still says open, and unmute then mute ends muted.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_user_panel_mutes_and_shows_it_while_the_publisher_is_busy(cx: &mut TestAppContext) {
    use dilla_desktop::screens::shell::{Clock, ShellView};
    let w = world("t-panel-publisher");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    Arc::new(Recorder::default()).install(cx);
    let (state, client) = (w.alice.state().borrow().clone(), w.alice.clone());
    let root = cx.add_window(move |window, cx| {
        let clock = Clock::Fixed { now: 0, utc: true };
        ShellView::new(state, Some(client), None, clock, window, cx)
    });
    let id = root.window_id();
    cx.run_until_parked();
    cx.update(|cx| voice::join(w.voice, id, cx));
    cx.run_until_parked();
    let state = w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    root.update(cx, |s, _, cx| s.set_state(state, cx)).unwrap();
    let session = cx
        .update(|cx: &mut App| voice::session_of(id, cx))
        .expect("the session");
    wait(cx, "the microphone is open", || {
        session.mic_muted() == Some(false)
    });
    let click = |cx: &mut TestAppContext, button: &'static str| {
        let vcx = &mut gpui::VisualTestContext::from_window(root.into(), cx);
        vcx.run_until_parked();
        let at = vcx.debug_bounds(button).expect("the button is drawn");
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let pressed = |cx: &mut TestAppContext, name: &str| {
        panel_pressed(
            &mut gpui::VisualTestContext::from_window(root.into(), cx),
            name,
        )
    };
    assert!(!pressed(cx, "mute") && !pressed(cx, "deafen"), "open");

    let hold = w.alice.hold_publisher();
    click(cx, "user-panel-mute");
    assert!(pressed(cx, "mute"), "drawn muted at the press");
    wait(cx, "the press closes the microphone", || {
        session.mic_muted() == Some(true)
    });
    click(cx, "user-panel-deafen");
    assert!(pressed(cx, "deafen"), "drawn deafened at the press");
    assert!(!w.alice.state().borrow().voice.self_mute, "still held");
    click(cx, "user-panel-deafen");
    let _ = hold.send(());
    let state = w.rt.block_on(until(&w.alice, "the mute is published", |s| {
        s.voice.self_mute && !s.voice.self_deaf
    }));
    root.update(cx, |s, _, cx| s.set_state(state, cx)).unwrap();

    // Unmute, then mute again before the first is published.
    let hold = w.alice.hold_publisher();
    click(cx, "user-panel-mute");
    assert!(pressed(cx, "mute"), "an unmute is drawn with the state");
    click(cx, "user-panel-mute");
    let ask = *w.alice.voice().mic_ask().borrow();
    assert!(ask.muted, "the second press mutes again");
    w.alice.voice().set_ptt_held(true);
    let _ = hold.send(());
    let state =
        w.rt.block_on(until(&w.alice, "the presses are published", |s| {
            s.voice.ptt_held
        }));
    assert!(state.voice.self_mute, "she ends muted");
    assert_eq!(session.mic_muted(), Some(true));
    drop(session);
}

/// Alice leaves with her screen shared while her camera start waits for the instance: the microphone, the screen's capture
/// and the camera's stop at the leave, not when the answer comes, and the late answer shares nothing.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_stops_the_capture_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world("t-left-capture");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    let session = cx
        .update(|cx: &mut App| voice::session_of(a.window_id(), cx))
        .expect("the session");
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(rec.alive(), 2, "the screen and the camera's preview");
    assert_eq!(session.mic_muted(), Some(false), "open until the leave");
    let left = w.alice.voice().leave();
    wait(
        cx,
        "every capture stops while the camera start waits",
        || rec.alive() == 0,
    );
    assert_eq!(session.mic_muted(), Some(true));
    let _ = release.send(());
    w.rt.block_on(left)
        .unwrap()
        .expect("the instance took the leave");
    w.alice.voice().set_ptt_held(true);
    let s =
        w.rt.block_on(until(&w.alice, "all of it is published", |s| {
            s.voice.ptt_held
        }));
    assert_eq!(s.voice.share, Default::default(), "nothing is shared");
    assert_eq!(rec.alive(), 0);
    drop(session);
}

/// Alice stops her screen share while her camera start waits for the instance: the capture ends, her own tile and her
/// buttons say so, all before the answer. The answer brings the camera up, and not the screen.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_running_screen_share_stops_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world("t-stop-screen");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    let session = cx
        .update(|cx: &mut App| voice::session_of(a.window_id(), cx))
        .expect("the session");
    wait(cx, "alice's own screen frame", || {
        session.local_videos().contains_key(&ShareKind::Screen)
    });
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    press_share(cx, &a);
    wait(
        cx,
        "the screen's capture stops while the camera waits",
        || rec.alive_of(ShareKind::Screen) == 0,
    );
    wait(cx, "her own tile and button follow", || {
        !session.local_videos().contains_key(&ShareKind::Screen)
            && !w.alice.state().borrow().voice.share.screen
    });
    assert_eq!(rec.alive_of(ShareKind::Camera), 1, "the camera goes on");
    let _ = release.send(());
    camera_up(&w, "alice's camera is up, and not her screen");
    assert_eq!(rec.alive_of(ShareKind::Screen), 0);
    drop(session);
}

/// The stop of alice's screen waits behind her camera's start, and the state shows neither yet (its publisher is busy) when
/// the call takes the stop up: it takes the screen away, not the camera that just came up.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_camera_that_just_started_outlives_the_stop_behind_it(cx: &mut TestAppContext) {
    let w = world("t-stop-behind");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = alice_shares(cx, &w, &rec);
    let session = cx
        .update(|cx: &mut App| voice::session_of(a.window_id(), cx))
        .expect("the session");
    let call = w.alice.state().borrow().voice.call.call_id;
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    press_share(cx, &a);
    wait(cx, "the screen's capture stops", || {
        rec.alive_of(ShareKind::Screen) == 0
    });
    let busy = w.alice.hold_publisher();
    let _ = release.send(());
    // A screen again: once it opens, the call did what it was asked before.
    let sound = voice::ShareSound::default();
    session.share_screen(None, ShareOptions::default(), 7, sound, call.unwrap());
    wait(cx, "the next screen opens", || {
        rec.alive_of(ShareKind::Screen) == 1
    });
    let _ = busy.send(());
    w.rt.block_on(until(&w.alice, "the camera and the new screen", |s| {
        s.voice.share.camera && s.voice.share.screen
    }));
    drop(session);
}

/// Alice's camera is up and nothing else is shared. The call's loop did everything it was asked before that.
fn camera_up(w: &World, what: &str) {
    use dilla_client::state::voice::{CameraStart, LocalShare};
    w.rt.block_on(until(&w.alice, what, |s| {
        s.voice.camera_start == CameraStart::Idle
            && s.voice.share
                == LocalShare {
                    camera: true,
                    ..LocalShare::default()
                }
    }));
}

/// Alice stops a screen share while its slot is asked for, once for a first share and once for another source chosen while
/// one runs ("Change"): every capture stops at the press, and nothing of the screen is ever shown as on or on her own tile.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_screen_stopped_while_its_slot_is_asked_never_goes_live(cx: &mut TestAppContext) {
    let w = world("t-stop-asked");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    let s = w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    let call = s.voice.call.call_id.expect("the call");
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("the session");
    let options = ShareOptions::default();
    let start = |token| {
        let sound = voice::ShareSound::Person(None);
        session.share_screen(None, options, token, sound, call);
    };
    for (token, running) in [(1, false), (3, true)] {
        if running {
            start(token - 1);
            w.rt.block_on(until(&w.alice, "a share runs", |s| s.voice.share.screen));
            wait(cx, "alice's own screen frame", || {
                session.local_videos().contains_key(&ShareKind::Screen)
            });
        }
        let (reached, release) = w.alice.voice().hold_next_share();
        start(token);
        wait_reached(cx, reached);
        assert_eq!(rec.alive(), 1 + usize::from(running));
        session.share(ShareKind::Screen, false, options, None);
        wait(
            cx,
            "every capture stops while the slot is asked for",
            || rec.alive() == 0,
        );
        wait(cx, "and so does what alice sees", || {
            session.local_videos().is_empty() && !w.alice.state().borrow().voice.share.screen
        });
        let mut states = w.alice.state();
        states.mark_unchanged();
        let _ = release.send(());
        session.share(ShareKind::Camera, true, options, Some(call));
        let deadline = Instant::now() + CALL_WAIT;
        // Every state up to the camera's, which the loop reaches last.
        while !states.borrow_and_update().voice.share.camera {
            assert!(!states.borrow().voice.share.screen, "never on again");
            assert!(!session.local_videos().contains_key(&ShareKind::Screen));
            let left = deadline.saturating_duration_since(Instant::now());
            w.rt.block_on(async { tokio::time::timeout(left, states.changed()).await })
                .expect("alice's camera is up")
                .unwrap();
        }
        camera_up(&w, "alice's camera is up, and not her screen");
        session.share(ShareKind::Camera, false, options, None);
        wait(cx, "nothing is left", || rec.alive() == 0);
    }
    drop(session);
}

/// Alice turns her camera off and on again while the call waits for something else: it is off at once (the capture, her own
/// tile, the button), the second press is a start, and once the wait ends the camera and the screen are both up.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_camera_turned_off_and_on_while_the_call_waits_ends_on(cx: &mut TestAppContext) {
    let w = world("t-camera-again");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("the session");
    press_camera(cx, &a);
    camera_up(&w, "alice's camera is up");
    resync(cx, wa, &w.alice);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_and_pick(cx, &a);
    wait_reached(cx, reached);
    press_camera(cx, &a);
    wait(cx, "the camera is off while the screen waits", || {
        rec.alive_of(ShareKind::Camera) == 0
            && !session.local_videos().contains_key(&ShareKind::Camera)
            && !w.alice.state().borrow().voice.share.camera
    });
    resync(cx, wa, &w.alice);
    press_camera(cx, &a);
    let _ = release.send(());
    w.rt.block_on(until(&w.alice, "both are up", |s| {
        s.voice.share.camera && s.voice.share.screen
    }));
    wait(cx, "and both are captured and shown", || {
        rec.alive_of(ShareKind::Camera) == 1
            && rec.alive_of(ShareKind::Screen) == 1
            && session.local_videos().len() == 2
    });
    drop(session);
}

/// A join of another channel from the window, while the call's camera start waits: it waits for the old call's media to
/// end, and that does not wait for the camera. The late answer shares nothing in the new call.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_join_from_the_window_does_not_wait_for_a_held_camera_start(cx: &mut TestAppContext) {
    let w = world_with_two("t-join-held");
    let upstairs = w.upstairs.expect("a second voice channel");
    let (a, session) = alice_talks(cx, &w);
    let wa = a.window_id();
    let old = session.mic_switch().expect("the first call's switch");
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    cx.update(|cx| voice::join(upstairs, wa, cx));
    pump(cx, &w, wa, "the second call's media is up", |s| {
        s.voice.call.phase == CallPhase::In
            && s.voice.call.channel == Some(upstairs)
            && s.voice.call.ping_ms.is_some()
    });
    assert!(old.is_muted(), "the first call's microphone is closed");
    assert_eq!(session.mic_muted(), Some(false), "the second one's is open");
    let _ = release.send(());
    w.alice.voice().set_ptt_held(false);
    let s =
        w.rt.block_on(until(&w.alice, "all of it is published", |s| {
            !s.voice.ptt_held
        }));
    assert_eq!(s.voice.share, Default::default(), "nothing is shared");
    drop(session);
}

/// Bob is muted by a moderator only, and leaves while his camera start waits. The leave takes that mute out of his state
/// with the call; the left call's microphone never opens. (The speaker's deafen, which the left call gets with it, shows
/// that the state after the leave was taken in.)
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_while_a_camera_start_waits_never_opens_a_moderators_mute(cx: &mut TestAppContext) {
    let w = world("t-left-moderated");
    let (b, session) = talks(cx, &w, &w.bob);
    let (community, bob) = {
        let s = w.bob.state().borrow().clone();
        (
            s.voice.call.community.expect("the call's community"),
            s.account.user_id.expect("bob's account"),
        )
    };
    let (reached, release) = w.bob.voice().hold_next_share();
    press_camera(cx, &b);
    wait_reached(cx, reached);
    w.rt.block_on(w.alice.voice_moderation().set(community, bob, true, false))
        .unwrap()
        .expect("the server mute lands");
    wait(cx, "the moderator's mute closes the microphone", || {
        session.mic_muted() == Some(true)
    });
    assert_eq!(session.speaker_deafened(), Some(false));
    drop(w.bob.voice().leave());
    wait(cx, "the state after the leave is taken in", || {
        assert_eq!(session.mic_muted(), Some(true), "it never opens");
        session.speaker_deafened() == Some(true)
    });
    assert!(!w.bob.state().borrow().voice.self_mute);
    let _ = release.send(());
    drop(session);
}

/// Alice, unmuted, leaves while her camera start waits: the microphone closes at the leave, not when the wait ends.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_closes_an_open_microphone_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world("t-left-open");
    let (a, session) = alice_talks(cx, &w);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(session.mic_muted(), Some(false), "open until the leave");
    drop(w.alice.voice().leave());
    wait(
        cx,
        "the left call's microphone closes while the camera start waits",
        || session.mic_muted() == Some(true),
    );
    assert!(!w.alice.state().borrow().voice.self_mute, "never muted");
    let _ = release.send(());
    drop(session);
}

/// As above, for a move to another voice channel: the old call's microphone closes, and the new call's opens, while the
/// camera start still waits.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_move_closes_the_old_microphone_while_a_camera_start_waits(cx: &mut TestAppContext) {
    let w = world_with_two("t-moved-open");
    let upstairs = w.upstairs.expect("a second voice channel");
    let (a, session) = alice_talks(cx, &w);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    assert_eq!(session.mic_muted(), Some(false), "open until the move");
    let old = session.mic_switch().expect("the first call's switch");
    // By the client itself, as it follows a moderator's move: a join from the window waits for the old call's media.
    w.rt.block_on(w.alice.voice().leave_to(upstairs))
        .unwrap()
        .expect("alice leaves the first call");
    w.rt.block_on(w.alice.voice().join(upstairs))
        .unwrap()
        .expect("alice is in the second call");
    wait(
        cx,
        "the old call's microphone closes while the camera start waits",
        || old.is_muted(),
    );
    wait(cx, "and the new call's opens", || {
        assert!(old.is_muted(), "the old one never opens");
        session.mic_muted() == Some(false)
    });
    assert!(!w.alice.state().borrow().voice.self_mute, "never muted");
    let _ = release.send(());
    drop(session);
}

/// Alice asks from her window to move to `upstairs`, and the move waits for the call she leaves: what holds that leave,
/// and the move's end once it has one.
type Told = Rc<std::cell::RefCell<Option<Result<(), String>>>>;
fn moves_and_waits(
    cx: &mut TestAppContext,
    w: &World,
    wa: gpui::WindowId,
    upstairs: ChannelId,
) -> (tokio::sync::oneshot::Sender<()>, Told) {
    let (mut reached, release) = w.alice.voice().hold_next_leave();
    let told = Told::default();
    let end = told.clone();
    let done: voice::JoinDone =
        Box::new(move |r, _| *end.borrow_mut() = Some(r.map_err(|e| e.to_string())));
    cx.update(|cx| voice::join_then(upstairs, wa, done, cx));
    wait(cx, "the old call is on its way out", || {
        reached.try_recv().is_ok()
    });
    assert!(told.borrow().is_none(), "the move waits");
    (release, told)
}

/// A press on Leave while a move still waits for the old call ends the move: no join follows it, so no microphone opens
/// after the press, muted or not. The panel shows its Leave button all that time.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_leave_while_a_move_waits_ends_the_move(cx: &mut TestAppContext) {
    let w = world_with_two("t-leave-in-move");
    let upstairs = w.upstairs.expect("a second voice channel");
    let (a, session) = alice_talks(cx, &w);
    let wa = a.window_id();
    for muted in [false, true] {
        if muted {
            cx.update(|cx| voice::join(w.voice, wa, cx));
            pump(cx, &w, wa, "alice is in the call again", |s| {
                s.voice.call.phase == CallPhase::In
            });
            w.alice.voice().set_muted(true);
        }
        let (release, told) = moves_and_waits(cx, &w, wa, upstairs);
        cx.update(|cx| voice::leave(wa, cx));
        let _ = release.send(());
        pump(cx, &w, wa, "the move has an end", |_| {
            told.borrow().is_some()
        });
        let end = told.take();
        assert!(
            matches!(&end, Some(Err(e)) if e.contains("E_CANCELLED")),
            "muted {muted}: no join after the leave: {end:?}"
        );
        assert_ne!(session.mic_muted(), Some(false), "nothing is open");
        pump(cx, &w, wa, "alice is in no call", |s| {
            s.voice.call.phase == CallPhase::Idle && s.voice.call.next.is_none()
        });
    }
    drop(session);
}

/// A deafen pressed while a move waits holds in the call it goes to: its microphone never opens.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_deafen_while_a_move_waits_holds_in_the_next_call(cx: &mut TestAppContext) {
    let w = world_with_two("t-deafen-in-move");
    let upstairs = w.upstairs.expect("a second voice channel");
    let (a, session) = alice_talks(cx, &w);
    let wa = a.window_id();
    let old = session.mic_switch().expect("the first call's switch");
    let (release, told) = moves_and_waits(cx, &w, wa, upstairs);
    wait(cx, "the old microphone is closed", || old.is_muted());
    cx.update(|cx| voice::toggle_deafen_in(wa, cx));
    let _ = release.send(());
    pump(cx, &w, wa, "it lands with its microphone closed", |_| {
        assert_ne!(session.mic_muted(), Some(false), "it never opens");
        told.borrow().is_some() && session.mic_muted() == Some(true)
    });
    assert_eq!(told.take(), Some(Ok(())));
    drop(session);
}

/// As above, but alice comes straight back to the same call (bob keeps it alive, so its id stays). The old join does not
/// go on in it with its closed microphone: the rejoin gets a switch of its own, open while the camera start still waits.
/// The old one never opens again, and the late answer shares nothing in the rejoined call.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_rejoin_of_the_same_call_while_a_camera_start_waits_gets_its_own_microphone(
    cx: &mut TestAppContext,
) {
    let w = world("t-rejoined-open");
    let (a, session) = alice_talks(cx, &w);
    // Bob is in the call by signalling only: the process's one media slot is alice's.
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let first = w.alice.state().borrow().voice.call.call_id;
    let old = session.mic_switch().expect("the first join's switch");
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    // By the client itself: a join from the window waits for the old call's media.
    w.rt.block_on(w.alice.voice().leave())
        .unwrap()
        .expect("alice leaves");
    wait(cx, "the left call's microphone closes", || old.is_muted());
    w.rt.block_on(w.alice.voice().join(w.voice))
        .unwrap()
        .expect("alice is in the call again");
    w.rt.block_on(until(&w.alice, "the same call", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.call_id == first
    }));
    wait(cx, "the rejoined call's microphone opens", || {
        assert!(old.is_muted(), "the old one never opens");
        session.mic_muted() == Some(false)
    });
    let _ = release.send(());
    w.alice.voice().set_ptt_held(false);
    let s =
        w.rt.block_on(until(&w.alice, "all of it is published", |s| {
            !s.voice.ptt_held
        }));
    assert_eq!(s.voice.share, Default::default(), "nothing is shared");
    assert_eq!(s.voice.call.phase, CallPhase::In, "still in the call");
    assert!(old.is_muted());
    assert_eq!(session.mic_muted(), Some(false), "the new one stays open");
    drop(session);
}

/// Alice's camera is off and its slot goes back slowly; she leaves, joins the same call again and turns the camera on. The
/// slot of the join before is returned first, so it does not take the new camera with it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_camera_in_a_rejoined_call_outlives_the_late_stop_of_the_one_before(cx: &mut TestAppContext) {
    let w = world("t-camera-rejoin");
    let (a, session) = alice_talks(cx, &w);
    // Bob is in the call by signalling only: the process's one media slot is alice's.
    w.rt.block_on(w.bob.voice().join(w.voice))
        .unwrap()
        .expect("bob joins");
    let first = w.alice.state().borrow().voice.call.call_id;
    press_camera(cx, &a);
    camera_up(&w, "the first camera is up");
    resync(cx, a.window_id(), &w.alice);
    let (reached, release) = w.alice.voice().hold_next_share();
    press_camera(cx, &a);
    wait_reached(cx, reached);
    w.rt.block_on(w.alice.voice().leave())
        .unwrap()
        .expect("alice leaves");
    w.rt.block_on(w.alice.voice().join(w.voice))
        .unwrap()
        .expect("alice is in the call again");
    let s = w.rt.block_on(until(&w.alice, "the same call", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.call_id == first
    }));
    wait(cx, "the rejoined call's microphone opens", || {
        session.mic_muted() == Some(false)
    });
    let options = ShareOptions::default();
    session.share(ShareKind::Camera, true, options, s.voice.call.call_id);
    wait(cx, "the new camera shows on her own tile", || {
        session.local_videos().contains_key(&ShareKind::Camera)
    });
    assert!(!w.alice.state().borrow().voice.share.camera, "it waits");
    let _ = release.send(());
    camera_up(&w, "the new camera is up");
    let kept = w.rt.block_on(w.alice.voice().holds_share_slot());
    assert!(kept, "and keeps its slot");
    drop(session);
}

/// The call's media goes while its camera is starting: nothing is left that would bring the camera up, and the button does
/// not go on saying that one is on its way. The call itself goes on here, so only the media's end can say so.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_camera_start_that_ends_with_its_media_leaves_the_button_off(cx: &mut TestAppContext) {
    use dilla_client::state::voice::CameraStart;
    let w = world("t-camera-gone");
    cx.executor().allow_parking();
    w.rt.block_on(w.alice.voice().join(w.voice))
        .unwrap()
        .expect("alice joins");
    let options = ShareOptions::default();
    let sources: SourceFactory = Arc::new(|r| Ok(Box::new(TestPattern::new(r.kind, 320, 180, 15))));
    let session = MediaSession::start(&w.alice, sources).expect("her media");
    w.rt.block_on(until(&w.alice, "her media is up", |s| {
        s.voice.call.ping_ms.is_some()
    }));
    let (reached, release) = w.alice.voice().hold_next_share();
    let call = w.alice.state().borrow().voice.call.call_id;
    session.share(ShareKind::Camera, true, options, call);
    wait_reached(cx, reached);
    w.rt.block_on(until(&w.alice, "her camera is starting", |s| {
        s.voice.camera_start == CameraStart::Preview
    }));
    drop(session);
    let s = w.rt.block_on(until(&w.alice, "the button is off", |s| {
        s.voice.camera_start == CameraStart::Idle
    }));
    assert_eq!(s.voice.call.phase, CallPhase::In);
    let _ = release.send(());
}

/// A source that sends a frame only when its picture changes and never asks to be repeated (macOS's `SCStream` on a
/// still screen: one complete frame, then only idle ones; `repeats_when_idle` is false there): its first frame, then
/// nothing new.
struct ChangesOnly {
    pattern: TestPattern,
    sent: bool,
}

impl CaptureSource for ChangesOnly {
    fn kind(&self) -> ShareKind {
        self.pattern.kind()
    }
    fn size(&self) -> (u32, u32) {
        self.pattern.size()
    }
    fn fps(&self) -> u32 {
        self.pattern.fps()
    }
    fn pull(&mut self) -> Pull {
        if self.sent {
            return Pull::Idle;
        }
        self.sent = true;
        self.pattern.pull()
    }
}

/// A window that draws the voice channel's stage as the shell does, its voice area following `client`.
struct StageHost {
    client: Rc<dilla_client::Client>,
    voice: ChannelId,
}

impl Render for StageHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ch = self.client.state().borrow().channel(self.voice).cloned();
        div()
            .size_full()
            .flex()
            .children(ch.and_then(|ch| voice::stage(&ch, window, cx)))
    }
}

/// Jonas 2026-11-29 (macOS, 0.2.0-alpha.3/4): sharing his screen, his own screen tile showed nothing. The share runs
/// through the real media session and the stage is drawn as the shell draws it; the own screen tile must hold the
/// picture the share sends. The source is `ChangesOnly` (a still macOS screen). Sizes only, never pixels.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_own_screen_tile_draws_a_still_share(cx: &mut TestAppContext) {
    own_screen_tile_draws(
        cx,
        "t-share-own-still",
        ShareOptions::default(),
        (320, 180),
        |r| {
            Box::new(ChangesOnly {
                pattern: TestPattern::new(r.kind, 320, 180, 15),
                sent: false,
            })
        },
    );
}

/// Jonas 2026-11-29, macOS: a Retina screen is captured at its pixel size (`dilla_screen_mac.mm` `dilla_screen_open`:
/// points x backing scale, e.g. a 16" MacBook Pro's 1728x1117 at 2x is 3456x2234), and a share at the `source`
/// quality was sent at that size, which the self-view (and every viewer) drops as over 4K. It is sent within 4K,
/// keeping its aspect (3456x2234 fits as 3342x2160), and the own screen tile shows it. (A viewer receives it at that size:
/// dilla-media tests/call.rs `a_share_over_4k_reaches_a_viewer_within_4k`.)
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_own_screen_tile_draws_a_retina_share_at_source_quality(cx: &mut TestAppContext) {
    let source = ShareOptions {
        resolution: ShareResolution::Source,
        fps: 30,
    };
    own_screen_tile_draws(cx, "t-share-own-retina", source, (3342, 2160), |r| {
        Box::new(ChangesOnly {
            pattern: TestPattern::new(r.kind, 3456, 2234, 15),
            sent: false,
        })
    });
}

fn own_screen_tile_draws(
    cx: &mut TestAppContext,
    tag: &'static str,
    options: ShareOptions,
    // The size the share is sent (and drawn) at.
    (width, height): (u32, u32),
    source: fn(&voice::session::ShareRequest) -> Box<dyn CaptureSource>,
) {
    let w = world(tag);
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    cx.update(|cx| cx.set_global(ShareSources(Arc::new(move |r| Ok(source(r))))));
    let client = w.alice.clone();
    let voice_id = w.voice;
    let a = cx.add_window(|_, _| StageHost {
        client: client.clone(),
        voice: voice_id,
    });
    let wa = a.window_id();
    resync(cx, wa, &w.alice);
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    a.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    // The quality the person chose in the share panel (it stays for the window's later shares).
    cx.update(|cx: &mut App| voice::ui_mut(wa, cx).share_options = options);
    a.update(cx, |_, window, cx| {
        voice::toggle_share(ShareKind::Screen, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    wait_listed(cx, wa);
    assert!(share_screen_silently(cx, wa));
    w.rt.block_on(until(&w.alice, "alice's share is on", |s| {
        s.voice.share.screen
    }));
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("alice's session");
    let own = w
        .alice
        .state()
        .borrow()
        .account
        .device_id
        .expect("alice's device");
    let key = dilla_media::StreamKey {
        device: own.hex(),
        kind: ShareKind::Screen,
    };
    let screen_tile = |cx: &mut TestAppContext| {
        cx.update(|cx: &mut App| {
            let ui = voice::ui_of(wa, cx).expect("alice's voice area");
            voice::tiles(&ui.state, voice_id)
                .iter()
                .any(|k| k.screen && k.device == own)
        })
    };
    // The shell keeps the window on the newest state and draws it; give it the repaint loop's time.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut drawn = None;
    while Instant::now() < deadline {
        // Only what the app itself does: the shell's sync on a state change, and the repaint loop's timer (33 ms).
        resync(cx, wa, &w.alice);
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        drawn = cx.update(|cx: &mut App| {
            voice::ui_of(wa, cx)
                .and_then(|ui| ui.frame_image_for_tests(&key))
                .and_then(|i| i.as_bytes(0).map(<[u8]>::len))
        });
        if drawn.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(screen_tile(cx), "the own screen tile is on the stage");
    assert_eq!(
        drawn,
        Some((width * height * 4) as usize),
        "the own screen tile draws the share's sent frame (local_videos has {:?})",
        session
            .local_videos()
            .get(&ShareKind::Screen)
            .map(|f| (f.width, f.height, f.frames))
    );
    drop(session);
}

/// share.spec.ts "a share without sound says so on both sides": alice shares a screen (a source without sound). She is
/// told the share carries none (`voice.shareAudio.none.application`); bob's view of her screen tile carries the no-sound
/// mark (a remote screen without a screen-audio stream), and her own tile does not.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_share_without_sound_says_so_on_both_sides(cx: &mut TestAppContext) {
    let w = world("t-share-silent");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let _a = alice_shares(cx, &w, &rec);
    w.rt.block_on(until(&w.alice, "alice is told", |s| {
        s.voice.notice == Some(dilla_client::state::voice::VoiceNotice::ShareWithoutSound)
    }));
    let alice_device = w.alice.state().borrow().account.device_id.unwrap();
    let alice_user = w.alice.state().borrow().account.user_id.unwrap();
    let screen = TileKey {
        user: alice_user,
        device: alice_device,
        screen: true,
    };
    let bob_state = w.bob.state().borrow().clone();
    let none = std::collections::BTreeSet::new();
    assert!(
        voice::silent(&bob_state, &screen, &none),
        "bob sees the no-sound mark on alice's screen"
    );
    let with_sound: std::collections::BTreeSet<String> = [alice_device.hex()].into();
    assert!(
        !voice::silent(&bob_state, &screen, &with_sound),
        "not when it carries sound"
    );
    let alice_state = w.alice.state().borrow().clone();
    assert!(
        !voice::silent(&alice_state, &screen, &none),
        "alice's own screen tile has no mark"
    );
}

/// #37, Review Focus 2: the application chosen for a screen share's sound quits during the share. A real `pw-play`
/// (into a throwaway null sink) is chosen in the live share's sound row; the share comes up carrying its sound; then it is
/// killed. The share keeps going without sound: the screen is still shared and captured, no screen audio is published,
/// nothing else is picked in its place, and alice is told, on her own tile too. Needs a PipeWire session (Linux); without
/// one it says so and does not measure, unless `DILLA_REQUIRE_PIPEWIRE=1` (CI), where it fails.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core, and a PipeWire session (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_chosen_app_quitting_keeps_the_share_silent(cx: &mut TestAppContext) {
    if dilla_media::app_audio::sources().is_err() {
        tone::pipewire_missing("no PipeWire session here");
        return;
    }
    // Before the player starts: it waits its turn for the process's one media slot, and the tone lasts 60 s.
    let w = world("t-share-quit");
    let Some(sink) = tone::NullSink::load() else {
        tone::pipewire_missing("no pactl / null sink here");
        return;
    };
    let wav = tone::scratch("game.wav");
    tone::sine_wav(&wav, 440.0, 60);
    let player = tone::Player::start(&sink.name, &wav);
    let deadline = Instant::now() + Duration::from_secs(10);
    let game = loop {
        let listed = dilla_media::app_audio::sources().expect("the PipeWire list");
        if let Some(game) = listed.into_iter().find(|s| s.pid == player.id()) {
            break game;
        }
        assert!(Instant::now() < deadline, "the player never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    // The live share's chooser lists what really plays.
    cx.update(|cx| apps::set_lister(Arc::new(dilla_media::app_audio::sources), cx));
    let a = window_for(cx, &w.alice);
    let wa = a.window_id();
    cx.update(|cx| voice::join(w.voice, wa, cx));
    cx.run_until_parked();
    w.rt.block_on(until(&w.alice, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    }));
    resync(cx, wa, &w.alice);
    press_share(cx, &a);
    wait_listed(cx, wa);
    assert!(share_screen_silently(cx, wa));
    w.rt.block_on(until(&w.alice, "alice's share is on", |s| {
        s.voice.share.screen
    }));
    resync(cx, wa, &w.alice);
    player.must_play();
    cx.update(|cx| voice::set_share_app(wa, Some(game.clone()), cx));
    wait(cx, "the capture runs", || rec.alive() == 1);
    w.rt.block_on(until(&w.alice, "the share carries the game's sound", |s| {
        s.voice.share.screen_audio && s.voice.notice.is_none()
    }));
    resync(cx, wa, &w.alice);
    let session = cx
        .update(|cx: &mut App| voice::session_of(wa, cx))
        .expect("alice's session");
    assert_eq!(session.app_sound(), Some(game.clone()));
    assert_eq!(cx.read(|cx| voice::own_share_hint(wa, cx)), None);
    // The game quits.
    drop(player);
    let s = w.rt.block_on(until(&w.alice, "alice is told", |s| {
        !s.voice.share.screen_audio
            && s.voice.notice == Some(dilla_client::state::voice::VoiceNotice::ShareWithoutSound)
    }));
    assert!(s.voice.share.screen, "the share goes on");
    resync(cx, wa, &w.alice);
    cx.run_until_parked();
    assert_eq!(rec.alive(), 1, "the screen is still captured");
    assert_eq!(
        sound(cx, wa),
        voice::ShareSound::Person(Some(game)),
        "nothing is picked in its place"
    );
    assert_eq!(
        session.app_sound(),
        None,
        "no application's sound is published"
    );
    assert_eq!(
        cx.read(|cx| voice::own_share_hint(wa, cx)),
        Some(voice::SoundHint::AddSound),
        "her own tile says it shares without sound"
    );
    drop(session);
    drop(sink);
    let _ = std::fs::remove_dir_all(wav.parent().unwrap());
}

/// permissions.spec.ts "cancelling the typed native screen picker returns null without creating a broker": the picker
/// opens on a press, lists, and Cancel closes it; no source is ever asked for.
#[gpui::test]
fn cancelling_the_picker_creates_no_capture(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    focus(cx, &w);
    let opened = w
        .update(cx, |_, window, cx| {
            share_picker::open(ShareOptions::default(), window, cx)
        })
        .unwrap();
    assert!(opened, "a focused window's press opens the picker");
    // Jonas 2026-11-29: the picker opens on its first tab, Windows.
    assert_eq!(
        cx.read(|cx| share_picker::picker_of(id, cx).map(|p| p.tab)),
        Some(dilla_desktop_ui::components::share_picker::TileKind::Window)
    );
    wait_listed(cx, id);
    assert!(rec.listed() >= 1);
    // A source the enumeration never offered is refused, and the picker stays.
    assert!(!cx.update(|cx| share_picker::share(id, &"screen:99".into(), cx)));
    assert!(cx.read(|cx| share_picker::is_open(id, cx)));
    assert!(
        !rec.listing_cancelled(),
        "the open picker's listing goes on"
    );
    cx.update(|cx| share_picker::cancel(id, cx));
    // Review I2: the listing in progress is told at once, so it opens no further thumbnail stream.
    assert!(rec.listing_cancelled(), "Cancel stops the listing");
    cx.run_until_parked();
    assert!(!cx.read(|cx| share_picker::is_open(id, cx)));
    assert_eq!(rec.opened(), 0, "no capture was created");
}

/// Review I2: a pick stops the picker's listing too (only the chosen source is captured from then on).
#[gpui::test]
fn a_pick_stops_the_picker_s_listing(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    assert!(
        w.update(cx, |_, window, cx| {
            share_picker::open(ShareOptions::default(), window, cx)
        })
        .unwrap()
    );
    wait_listed(cx, id);
    let rec = cx
        .read(|cx| share_picker::listing_cancel(id, cx))
        .expect("a listing ran");
    assert!(!rec.load(Ordering::SeqCst));
    assert!(share_screen_silently(cx, id));
    assert!(rec.load(Ordering::SeqCst), "the pick stops the listing");
}

/// permissions.spec.ts "screen capture without a real user gesture is refused without opening a picker": a window that
/// is not the focused one opens no picker and lists nothing.
#[gpui::test]
fn no_picker_without_a_press_on_a_focused_window(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let (_, vcx) = cx.add_window_view(|_, _| Host);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.update(|window, _| window.is_window_active()));
    vcx.deactivate_window();
    assert!(!vcx.update(|window, _| window.is_window_active()));
    let opened = vcx.update(|window, cx| share_picker::open(ShareOptions::default(), window, cx));
    assert!(!opened, "no picker for an unfocused window");
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.run_until_parked();
    assert!(!vcx.read(|cx| share_picker::is_open(id, cx)));
    assert_eq!(rec.listed(), 0, "nothing was listed");
    assert_eq!(rec.opened(), 0);
}

// ---- a shared window brings its application's sound (Task 44, D21) --------------------------------------------------

/// A window with a live call but no client (so no session: nothing is published, only `share_sound` is checked), the
/// recording sources, and a window lookup that finds `Music` for the window with id 7 and nothing for any other. Wayland
/// (the system's dialog chooses) never reaches `share_source`: that is `toggle_share`'s portal branch, and no lookup runs
/// there. macOS has Dilla's own picker since Task 45 (D22), so it takes this path like X11 and Windows.
fn sound_world(
    cx: &mut TestAppContext,
) -> (
    gpui::WindowHandle<Host>,
    gpui::WindowId,
    dilla_media::app_audio::AppSource,
    Arc<AtomicUsize>,
) {
    use dilla_media::app_audio::AppSource;
    capture_codes();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let music = AppSource {
        serial: 40,
        pid: 4000,
        label: "Music".to_owned(),
    };
    let asked = Arc::new(AtomicUsize::new(0));
    let (found, counted, playing) = (music.clone(), asked.clone(), music.clone());
    cx.update(|cx| {
        apps::set_window_sound(
            Arc::new(move |source| {
                counted.fetch_add(1, Ordering::SeqCst);
                (source.id == 7)
                    .then(|| found.clone())
                    .ok_or(NoWindowSound::OwnerNotPlaying)
            }),
            cx,
        );
        // Music plays (the dialog lists it for a screen, and the live share's chooser).
        apps::set_lister(Arc::new(move || Ok(vec![playing.clone()])), cx);
        // A screen may carry every application's sound but Dilla's ("All apps": Linux's capture; here on every system).
        apps::set_all_apps(true, cx);
    });
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    focus(cx, &w);
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    // A recording media session: what the shares ask of the media is kept, not run.
    cx.update(|cx| voice::set_test_session(id, Rc::new(MediaSession::recording()), cx));
    (w, id, music, asked)
}

/// The state of a live call, with or without a screen share.
fn call_state(screen: bool) -> Arc<AppState> {
    let mut state = AppState::default();
    // A call is `In` with its id, as the client sets them: a share start names the call it is for.
    state.voice.call.phase = CallPhase::In;
    state.voice.call.call_id = Some([7; 16]);
    state.voice.share.screen = screen;
    Arc::new(state)
}

/// The picker opens on `w` (a press on the focused window) and lists its sources.
fn open_picker(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>) {
    assert!(
        w.update(cx, |_, window, cx| {
            share_picker::open(ShareOptions::default(), window, cx)
        })
        .unwrap()
    );
    wait_listed(cx, w.window_id());
}

/// The picker opens on `w` and the person picks `key`.
fn pick(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>, key: &str) {
    open_picker(cx, w);
    assert!(cx.update(|cx| share_picker::share(w.window_id(), &key.into(), cx)));
}

fn sound(cx: &mut TestAppContext, id: gpui::WindowId) -> voice::ShareSound {
    cx.read(|cx| voice::ui_of(id, cx).unwrap().share_sound.clone())
}

/// The screen share starts `id`'s recording media session was sent since the last look: whether each names a source
/// (`false`: the system's dialog chooses) and the sound it starts with.
fn starts(cx: &mut TestAppContext, id: gpui::WindowId) -> Vec<(bool, voice::ShareSound)> {
    cx.read(|cx| {
        voice::session_of(id, cx)
            .expect("a media session")
            .screen_starts()
    })
}

/// Draws `w`'s picker as the shell's overlay does (a smoke check of its drawing).
fn draw_picker(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>) {
    w.update(cx, |_, window, cx| {
        assert!(
            share_picker::overlay(window, cx).is_some(),
            "the picker draws"
        );
    })
    .unwrap();
}

/// The "why no sound" codes logged in this test process (the share log line's code, `voice::SOUND_CODE_LOG`).
static CODES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct CodeLog;

impl log::Log for CodeLog {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record<'_>) {
        let line = r.args().to_string();
        if let Some(code) = line.strip_prefix(voice::SOUND_CODE_LOG) {
            CODES.lock().unwrap().push(code.to_owned());
        }
    }
    fn flush(&self) {}
}

/// Keeps this process's "why no sound" codes from now on ([`logged`]).
fn capture_codes() {
    if log::set_logger(&CodeLog).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// Whether `code` was logged at info as why a share brings no window's sound. Every such line carries a code alone:
/// never a pid, a title or an application's name.
fn logged(code: &str) -> bool {
    capture_codes();
    let codes = CODES.lock().unwrap().clone();
    for c in &codes {
        assert!(
            [
                "portal",
                "owner_unknown",
                "owner_not_playing",
                "no_sound_chosen"
            ]
            .contains(&c.as_str()),
            "a code only: {c}"
        );
    }
    codes.iter().any(|c| c == code)
}

// ---- Share flow (2026-12-16): one dialog, its sound defaults and quality --------------------------------------------

/// The share dialog's sound choices for `id`, in order.
fn choices(cx: &mut TestAppContext, id: gpui::WindowId) -> Vec<share_picker::Sound> {
    cx.read(|cx| share_picker::sound_choices(id, cx))
}

/// The dialog's selected sound.
fn chosen(cx: &mut TestAppContext, id: gpui::WindowId) -> Option<share_picker::Sound> {
    cx.read(|cx| share_picker::picker_of(id, cx).map(|p| p.sound.selected.clone()))
}

fn primary(cx: &mut TestAppContext, id: gpui::WindowId) -> Option<PrimaryLabel> {
    cx.read(|cx| share_picker::primary(id, cx))
}

/// Both share buttons open the same dialog: the voice panel's (`toggle_share`) and the call bar's, and neither opens
/// the old quality menu first; on a portal desktop both open its system-picks form.
#[gpui::test]
fn both_entry_points_open_the_same_dialog(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    let menu =
        |cx: &mut TestAppContext| cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share.is_some());
    for portal in [false, true] {
        cx.update(|cx| share_picker::set_portal(portal, cx));
        for bar in [false, true] {
            w.update(cx, |_, window, cx| {
                if bar {
                    voice::press_bar_share(window, cx);
                } else {
                    voice::toggle_share(ShareKind::Screen, window, cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
            let form = cx.read(|cx| share_picker::picker_of(id, cx).map(|p| p.form));
            let want = if portal {
                share_picker::Form::SystemPicks
            } else {
                share_picker::Form::Grid
            };
            assert_eq!(form, Some(want), "portal {portal}, bar {bar}: the dialog");
            assert!(!menu(cx), "portal {portal}, bar {bar}: no menu first");
            draw_picker(cx, &w);
            cx.update(|cx| share_picker::cancel(id, cx));
        }
    }
    assert_eq!(starts(cx, id), vec![], "a dialog starts nothing");
}

/// The primary button says what it will do: "Choose what to share" (disabled) with nothing selected, "Share {name}"
/// with a window or a screen, "Continue" where the system picks; a tab change goes back to Choose.
#[gpui::test]
fn the_primary_label_for_each_state(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    open_picker(cx, &w);
    assert_eq!(primary(cx, id), Some(PrimaryLabel::Choose));
    assert!(!cx.read(|cx| share_picker::can_share(id, cx)));
    cx.update(|cx| share_picker::select(id, "window:7".into(), cx));
    assert_eq!(primary(cx, id), Some(PrimaryLabel::Share("Notes".into())));
    draw_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    assert_eq!(primary(cx, id), Some(PrimaryLabel::Choose), "a tab change");
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    assert_eq!(
        primary(cx, id),
        Some(PrimaryLabel::Share("Display 1".into()))
    );
    assert!(cx.read(|cx| share_picker::can_share(id, cx)));
    cx.update(|cx| share_picker::cancel(id, cx));
    cx.update(|cx| share_picker::set_portal(true, cx));
    w.update(cx, |_, window, cx| {
        voice::toggle_share(ShareKind::Screen, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(primary(cx, id), Some(PrimaryLabel::Continue));
    draw_picker(cx, &w);
}

/// The sound always has one choice: No sound with nothing selected; a window's own sound (selected) and No sound; for a
/// screen No sound (selected), All apps, then each app that plays. Another tile, or another tab, resets it.
#[gpui::test]
fn each_tile_s_sound_default_and_a_tab_change_resets_it(cx: &mut TestAppContext) {
    use share_picker::Sound;
    let (w, id, music, _) = sound_world(cx);
    open_picker(cx, &w);
    assert_eq!(choices(cx, id), vec![Sound::Off]);
    assert_eq!(chosen(cx, id), Some(Sound::Off));
    cx.update(|cx| share_picker::select(id, "window:7".into(), cx));
    assert_eq!(choices(cx, id), vec![Sound::Own, Sound::Off]);
    assert_eq!(chosen(cx, id), Some(Sound::Own));
    cx.update(|cx| share_picker::choose_sound(id, Sound::Off, cx));
    assert_eq!(chosen(cx, id), Some(Sound::Off));
    draw_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    assert_eq!(chosen(cx, id), Some(Sound::Off), "the tab change resets it");
    assert_eq!(choices(cx, id), vec![Sound::Off]);
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    assert_eq!(
        choices(cx, id),
        vec![Sound::Off, Sound::AllApps, Sound::App(music.clone())]
    );
    assert_eq!(chosen(cx, id), Some(Sound::Off));
    cx.update(|cx| share_picker::choose_sound(id, Sound::App(music), cx));
    draw_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Window, cx));
    assert_eq!(chosen(cx, id), Some(Sound::Off));
    cx.update(|cx| share_picker::select(id, "window:7".into(), cx));
    assert_eq!(chosen(cx, id), Some(Sound::Own), "the window's own again");
    // A choice that is not offered is refused.
    cx.update(|cx| share_picker::choose_sound(id, Sound::AllApps, cx));
    assert_eq!(chosen(cx, id), Some(Sound::Own));
}

/// A screen is shared without sound when nothing in the sound row is touched (this reverses #37's "a whole screen
/// waits for a choice" and 2026-12-16's "a screen brings every app's sound"); no window is looked up.
#[gpui::test]
fn a_screen_is_shared_without_sound_untouched(cx: &mut TestAppContext) {
    let (w, id, _, asked) = sound_world(cx);
    open_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    assert!(cx.read(|cx| share_picker::can_share(id, cx)));
    draw_picker(cx, &w);
    assert!(cx.update(|cx| share_picker::share(id, &"screen:1".into(), cx)));
    cx.run_until_parked();
    assert!(!cx.read(|cx| share_picker::is_open(id, cx)));
    let none = voice::ShareSound::Person(None);
    assert_eq!(sound(cx, id), none);
    assert_eq!(starts(cx, id), vec![(true, none)]);
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 0, "no window, no lookup");
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    assert_eq!(
        cx.read(|cx| voice::own_share_hint(id, cx)),
        Some(voice::SoundHint::AddSound),
        "the own tile says it shares without sound, with Add sound"
    );
}

/// "All apps" (every app's sound but Dilla's own) is offered for a screen only where that capture exists, after No
/// sound; chosen, the share carries it from its start.
#[gpui::test]
fn all_apps_is_offered_for_a_screen_only_where_supported(cx: &mut TestAppContext) {
    use share_picker::Sound;
    let (w, id, music, _) = sound_world(cx);
    cx.update(|cx| apps::set_all_apps(false, cx));
    open_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    assert_eq!(choices(cx, id), vec![Sound::Off, Sound::App(music.clone())]);
    cx.update(|cx| share_picker::cancel(id, cx));
    cx.update(|cx| apps::set_all_apps(true, cx));
    open_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    assert_eq!(
        choices(cx, id),
        vec![Sound::Off, Sound::AllApps, Sound::App(music)]
    );
    cx.update(|cx| share_picker::choose_sound(id, Sound::AllApps, cx));
    draw_picker(cx, &w);
    assert!(cx.update(|cx| share_picker::share(id, &"screen:1".into(), cx)));
    let all = voice::ShareSound::Person(Some(AppSource::all_but_own()));
    assert_eq!(sound(cx, id), all);
    assert_eq!(starts(cx, id), vec![(true, all)]);
}

/// A window whose app is silent when the share starts (a game loading): its own sound is the default, the share starts
/// silent, and the late lookup adds the app's sound once it plays; no other app is captured meanwhile.
#[gpui::test]
fn a_silent_window_shares_and_gains_its_sound_later(cx: &mut TestAppContext) {
    use share_picker::Sound;
    let (w, id, music, _) = sound_world(cx);
    let asked = late_sound(cx, 2, music.clone());
    open_picker(cx, &w);
    cx.update(|cx| share_picker::select(id, "window:7".into(), cx));
    assert_eq!(chosen(cx, id), Some(Sound::Own));
    draw_picker(cx, &w);
    assert!(cx.update(|cx| share_picker::share(id, &"window:7".into(), cx)));
    cx.run_until_parked();
    assert_eq!(starts(cx, id), vec![(true, voice::ShareSound::Unset)]);
    assert_eq!(sound(cx, id), voice::ShareSound::Unset, "silent at first");
    advance(cx, voice::SOUND_RETRY);
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    advance(cx, voice::SOUND_RETRY);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music));
}

/// Quality is set in the dialog: a change applies to the dialog at once (no Apply), is remembered for the window's next
/// share, and the share starts at it.
#[gpui::test]
fn quality_chosen_in_the_dialog_reaches_the_share_and_is_remembered(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    let chosen = ShareOptions {
        resolution: ShareResolution::P720,
        fps: 60,
    };
    open_picker(cx, &w);
    cx.update(|cx| share_picker::toggle_quality(id, cx));
    assert!(cx.read(|cx| share_picker::picker_of(id, cx).unwrap().quality_open));
    draw_picker(cx, &w);
    cx.update(|cx| share_picker::set_quality(id, chosen, cx));
    assert_eq!(
        cx.read(|cx| share_picker::picker_of(id, cx).unwrap().options),
        chosen
    );
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_options),
        chosen,
        "remembered at once"
    );
    draw_picker(cx, &w);
    cx.update(|cx| share_picker::toggle_quality(id, cx));
    assert!(!cx.read(|cx| share_picker::picker_of(id, cx).unwrap().quality_open));
    assert!(share_screen_silently(cx, id));
    assert_eq!(starts(cx, id).len(), 1);
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_options),
        chosen,
        "the share's quality"
    );
    // The next dialog opens at it.
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    w.update(cx, |_, window, cx| {
        voice::toggle_share(ShareKind::Screen, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| share_picker::picker_of(id, cx).unwrap().options),
        chosen
    );
}

// ---- Share flow Task 4: stop in one press, change it in "Your share" ---------------------------------------------------

/// Everything `id`'s recording media session was sent since the last look.
fn sent(cx: &mut TestAppContext, id: gpui::WindowId) -> Vec<voice::session::Command> {
    cx.read(|cx| voice::session_of(id, cx).expect("a media session").sent())
}

/// Whether `commands` hold the screen share's stop.
fn stops_screen(commands: &[voice::session::Command]) -> bool {
    commands.iter().any(|c| {
        matches!(
            c,
            voice::session::Command::Share(ShareKind::Screen, false, ..)
        )
    })
}

/// `id` shares the window Notes from the dialog, live (the client said so).
fn share_notes_live(cx: &mut TestAppContext, w: &gpui::WindowHandle<Host>, id: gpui::WindowId) {
    pick(cx, w, "window:7");
    cx.run_until_parked();
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    sent(cx, id);
}

/// The call bar's label while sharing is "Stop sharing": one press stops the share (no dialog, no menu), and a toast says
/// "Stopped sharing {name}" with the shared source's name; where the system's dialog chose, "your screen".
#[gpui::test]
fn one_press_on_the_bar_label_stops_and_toasts(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::toast;
    let (w, id, _, _) = sound_world(cx);
    share_notes_live(cx, &w, id);
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_name.clone()),
        Some("Notes".into())
    );
    w.update(cx, |_, window, cx| voice::press_bar_share(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(stops_screen(&sent(cx, id)), "one press stops the share");
    assert!(!cx.read(|cx| share_picker::is_open(id, cx)), "no dialog");
    assert_eq!(cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share), None);
    assert_eq!(
        cx.read(|cx| toast::current_in(id, cx)).as_deref(),
        Some("Stopped sharing Notes")
    );
    assert_eq!(
        cx.read(|cx| toast::kind_in(id, cx)),
        Some(toast::ToastKind::Success)
    );
    // The system's dialog chose: Dilla never learned the name.
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    cx.update(|cx| voice::share_portal(id, ShareOptions::default(), None, cx));
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_name.clone()),
        None
    );
    w.update(cx, |_, window, cx| voice::press_bar_share(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(stops_screen(&sent(cx, id)));
    assert_eq!(
        cx.read(|cx| toast::current_in(id, cx)).as_deref(),
        Some("Stopped sharing your screen")
    );
}

/// "Your share"'s Stop sharing stops the share, closes the popover and says so.
#[gpui::test]
fn your_share_stop_sharing_stops(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::toast;
    let (w, id, _, _) = sound_world(cx);
    share_notes_live(cx, &w, id);
    w.update(cx, |_, window, cx| {
        voice::toggle_your_share(voice::YourShareAt::Bar, window, cx)
    })
    .unwrap();
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share),
        Some(voice::YourShareAt::Bar)
    );
    w.update(cx, |_, window, cx| voice::stop_share(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(stops_screen(&sent(cx, id)));
    assert_eq!(cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share), None);
    assert_eq!(
        cx.read(|cx| toast::current_in(id, cx)).as_deref(),
        Some("Stopped sharing Notes")
    );
}

/// Review focus 1 (and Task 3's M4): "Change" opens the share dialog over a running share; a quality changed there and
/// then Cancel leave the running share as it was: its quality, its sound, nothing sent to the media.
#[gpui::test]
fn change_then_cancel_keeps_the_share_running(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    share_notes_live(cx, &w, id);
    let ui = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let u = voice::ui_of(id, cx).unwrap();
            (u.share_options, u.share_sound.clone(), u.share_name.clone())
        })
    };
    let before = ui(cx);
    w.update(cx, |_, window, cx| {
        voice::toggle_your_share(voice::YourShareAt::Bar, window, cx)
    })
    .unwrap();
    w.update(cx, |_, window, cx| voice::change_share(window, cx))
        .unwrap();
    wait_listed(cx, id);
    assert!(
        cx.read(|cx| share_picker::is_open(id, cx)),
        "Change opens the dialog"
    );
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share),
        None,
        "and Your share closes"
    );
    let other = ShareOptions {
        resolution: ShareResolution::P720,
        fps: 60,
    };
    cx.update(|cx| share_picker::set_quality(id, other, cx));
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    cx.update(|cx| share_picker::select(id, "screen:1".into(), cx));
    cx.update(|cx| share_picker::choose_sound(id, share_picker::Sound::App(music), cx));
    cx.update(|cx| share_picker::cancel(id, cx));
    cx.run_until_parked();
    assert_eq!(ui(cx), before, "the running share is as it was");
    assert_eq!(sent(cx, id).len(), 0, "nothing was sent to the media");
}

/// While sharing, "Your share"'s quality and sound apply at once: the running share goes on at the new quality, and
/// carries the chosen sound, with no Apply.
#[gpui::test]
fn quality_and_sound_changes_apply_at_once_while_live(cx: &mut TestAppContext) {
    use share_picker::Sound;
    use voice::session::Command;
    let (w, id, music, _) = sound_world(cx);
    open_picker(cx, &w);
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    assert!(share_screen_silently(cx, id));
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    sent(cx, id);
    w.update(cx, |_, window, cx| {
        voice::toggle_your_share(voice::YourShareAt::Bar, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| voice::your_share_sounds(id, cx)),
        (
            vec![Sound::Off, Sound::AllApps, Sound::App(music.clone())],
            0
        ),
        "a screen's pills, No sound chosen"
    );
    let next = ShareOptions {
        resolution: ShareResolution::P1440,
        fps: 15,
    };
    cx.update(|cx| voice::set_share_quality(id, next, cx));
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_options),
        next
    );
    cx.update(|cx| voice::choose_share_sound(id, Sound::App(music.clone()), cx));
    let commands = sent(cx, id);
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::Quality(o, _) if *o == next)),
        "the quality reaches the running share"
    );
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::AppAudio(Some((a, _)), _) if *a == music)),
        "the sound reaches the running share"
    );
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::ShareScreen { .. })),
        "nothing is started again"
    );
    assert_eq!(
        cx.read(|cx| voice::your_share_sounds(id, cx)).1,
        2,
        "the pill shows the choice"
    );
    assert!(cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share.is_some()));
}

/// Task 3's M5: "Your share" closes when the share ends, whoever ended it (here the system: the client says it stopped).
#[gpui::test]
fn your_share_closes_when_the_share_ends(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    share_notes_live(cx, &w, id);
    for at in [voice::YourShareAt::Bar, voice::YourShareAt::Panel] {
        w.update(cx, |_, window, cx| voice::toggle_your_share(at, window, cx))
            .unwrap();
        assert_eq!(
            cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share),
            Some(at)
        );
        cx.update(|cx| voice::sync(id, call_state(false), None, cx));
        assert_eq!(cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share), None);
        // Not sharing: it does not open.
        w.update(cx, |_, window, cx| voice::toggle_your_share(at, window, cx))
            .unwrap();
        assert_eq!(cx.read(|cx| voice::ui_of(id, cx).unwrap().your_share), None);
        cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    }
}

/// Fix round 1 (M3): a shared window whose sound this system cannot share offers No sound alone, and "Your share" says
/// it can't; where it can, it says nothing of the kind.
#[gpui::test]
fn a_window_without_its_sound_says_so_in_your_share(cx: &mut TestAppContext) {
    use share_picker::Sound;
    let (w, id, _, _) = sound_world(cx);
    share_notes_live(cx, &w, id);
    assert!(!cx.read(|cx| voice::sound_unsupported(id, cx)));
    cx.update(apps::set_no_window_sound);
    assert!(cx.read(|cx| voice::sound_unsupported(id, cx)));
    assert_eq!(
        cx.read(|cx| voice::your_share_sounds(id, cx)),
        (vec![Sound::Off], 0)
    );
}

/// Where the system's own dialog picks the source (GNOME and the other portal desktops), the same dialog opens without
/// tabs or grid and lists nothing to share: No sound (selected) and All apps at once, each playing app once read. Continue starts the share with the chosen sound and leaves the source to the system's dialog; Cancel
/// and Escape start nothing.
#[gpui::test]
fn the_system_picks_form_sets_sound_then_continues(cx: &mut TestAppContext) {
    use share_picker::Sound;
    let (w, id, music, asked) = sound_world(cx);
    cx.update(|cx| share_picker::set_portal(true, cx));
    let press = |cx: &mut TestAppContext| {
        w.update(cx, |_, window, cx| {
            voice::toggle_share(ShareKind::Screen, window, cx)
        })
        .unwrap();
    };
    press(cx);
    assert_eq!(
        cx.read(|cx| share_picker::picker_of(id, cx).map(|p| p.form)),
        Some(share_picker::Form::SystemPicks)
    );
    // The apps are read off the UI thread: No sound (and All apps) are there at once.
    assert_eq!(choices(cx, id), vec![Sound::Off, Sound::AllApps]);
    cx.run_until_parked();
    assert!(
        !cx.read(|cx| share_picker::enumerated(id, cx)),
        "nothing to list"
    );
    assert_eq!(
        choices(cx, id),
        vec![Sound::Off, Sound::AllApps, Sound::App(music.clone())]
    );
    assert_eq!(chosen(cx, id), Some(Sound::Off));
    draw_picker(cx, &w);
    // Cancel: nothing starts.
    cx.update(|cx| share_picker::choose_sound(id, Sound::App(music.clone()), cx));
    cx.update(|cx| share_picker::cancel(id, cx));
    assert_eq!(starts(cx, id), vec![]);
    // Music, then Continue: the share starts with it, its source left to the system's dialog.
    press(cx);
    cx.run_until_parked();
    cx.update(|cx| share_picker::choose_sound(id, Sound::App(music.clone()), cx));
    cx.update(|cx| share_picker::continue_system(id, cx));
    assert!(!cx.read(|cx| share_picker::is_open(id, cx)));
    let person = voice::ShareSound::Person(Some(music));
    assert_eq!(sound(cx, id), person);
    assert_eq!(starts(cx, id), vec![(false, person)]);
    assert!(logged("portal"));
    // Untouched, the next one goes without sound.
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    press(cx);
    cx.run_until_parked();
    cx.update(|cx| share_picker::continue_system(id, cx));
    assert_eq!(
        starts(cx, id),
        vec![(false, voice::ShareSound::Person(None))]
    );
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "the portal looks nothing up"
    );
}

/// The system-picks form drawn over its window: Escape closes it and starts nothing.
#[gpui::test]
fn escape_in_the_system_picks_form_starts_nothing(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    cx.update(|cx| share_picker::set_portal(true, cx));
    let (_, vcx) = cx.add_window_view(|_, _| PickerHost);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    vcx.update(|_, cx| {
        voice::sync(id, call_state(false), None, cx);
        voice::set_test_session(id, Rc::new(MediaSession::recording()), cx);
    });
    vcx.update(|window, cx| voice::toggle_share(ShareKind::Screen, window, cx));
    vcx.run_until_parked();
    assert!(vcx.read(|cx| share_picker::is_open(id, cx)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        !vcx.read(|cx| share_picker::is_open(id, cx)),
        "Escape closes it"
    );
    assert_eq!(
        vcx.read(|cx| voice::session_of(id, cx).unwrap().screen_starts()),
        vec![]
    );
    assert_eq!(
        vcx.read(|cx| voice::ui_of(id, cx).unwrap().share_sound.clone()),
        voice::ShareSound::Unset
    );
}

/// Fix round 1 (important 1): a window without a media session (it could not start, and none comes later) opens no
/// dialog on Share, in either form, and a choice that still reaches the share entry points records nothing.
#[gpui::test]
fn a_share_press_without_media_opens_nothing(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    let w = cx.add_window(|_, _| Host);
    let id = w.window_id();
    focus(cx, &w);
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    let press = |cx: &mut TestAppContext| {
        w.update(cx, |_, window, cx| {
            voice::toggle_share(ShareKind::Screen, window, cx)
        })
        .unwrap();
        cx.run_until_parked();
    };
    press(cx);
    assert!(!cx.read(|cx| share_picker::is_open(id, cx)), "no dialog");
    cx.update(|cx| share_picker::set_portal(true, cx));
    press(cx);
    assert!(
        !cx.read(|cx| share_picker::is_open(id, cx)),
        "no system-picks form"
    );
    // Neither entry point records a share.
    cx.update(|cx| voice::share_portal(id, ShareOptions::default(), None, cx));
    let screen = DesktopSource {
        kind: SourceKind::Screen,
        id: 1,
        title: "Display 1".to_owned(),
        owner: None,
    };
    cx.update(|cx| voice::share_source(id, screen, ShareOptions::default(), Some(None), cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    assert_eq!(rec.opened(), 0);
}

/// A window's default brings its own application's sound (D21, unchanged); the live share's sound row can still choose
/// another application, and that choice wins.
#[gpui::test]
fn a_window_share_still_picks_its_own_sound(cx: &mut TestAppContext) {
    let (w, id, music, asked) = sound_world(cx);
    open_picker(cx, &w);
    cx.update(|cx| share_picker::select(id, "window:7".into(), cx));
    assert!(cx.read(|cx| share_picker::can_share(id, cx)));
    draw_picker(cx, &w);
    assert!(cx.update(|cx| share_picker::share(id, &"window:7".into(), cx)));
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(starts(cx, id), vec![(true, voice::ShareSound::Unset)]);
    let radio = AppSource {
        serial: 41,
        pid: 4100,
        label: "Radio".to_owned(),
    };
    cx.update(|cx| voice::set_share_app(id, Some(radio.clone()), cx));
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(sound(cx, id), voice::ShareSound::Person(Some(radio)));
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the person's choice wins");
}

#[gpui::test]
fn sharing_a_window_brings_its_application_sound(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music.clone()));
    // The sound section reads it like a manual choice.
    assert_eq!(
        cx.read(|cx| voice::ui_of(id, cx).unwrap().share_sound.app().cloned()),
        Some(music)
    );
}

/// Review I4 (Jonas 2026-11-25): every share takes the sound of what it shares. A choice in the live panel holds for
/// that share only: when it ends, and when the call ends, it is dropped, so the next window share brings its own
/// application's sound and the next screen share none.
#[gpui::test]
fn each_share_starts_from_its_own_sound(cx: &mut TestAppContext) {
    use dilla_media::app_audio::AppSource;
    let (w, id, music, _) = sound_world(cx);
    let other = AppSource {
        serial: 41,
        pid: 4100,
        label: "Radio".to_owned(),
    };
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music.clone()));
    // The live panel's change holds for this share.
    cx.update(|cx| voice::set_share_app(id, Some(other.clone()), cx));
    assert_eq!(
        sound(cx, id),
        voice::ShareSound::Person(Some(other.clone()))
    );
    // The share ends: nothing is remembered.
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    // The next window share brings its own application's sound again.
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music));
    // Switched off in the live panel, then the call ends (with the share on): dropped as well.
    cx.update(|cx| voice::set_share_app(id, None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Person(None));
    cx.update(|cx| voice::sync(id, Arc::new(AppState::default()), None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    // A choice left with no share running goes when the call ends.
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    cx.update(|cx| voice::set_share_app(id, Some(other.clone()), cx));
    cx.update(|cx| voice::sync(id, Arc::new(AppState::default()), None, cx));
    assert_eq!(sound(cx, id), voice::ShareSound::Unset, "the call ended");
    // A screen share after a choice starts from the dialog's default: no sound.
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::set_share_app(id, Some(other), cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    pick(cx, &w, "screen:1");
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Person(None));
}

/// A choice made in the live panel before the window's own sound was found is kept for that share: the late lookup
/// never replaces the person's choice.
#[gpui::test]
fn the_person_s_live_choice_wins_over_a_late_window_sound(cx: &mut TestAppContext) {
    use dilla_media::app_audio::AppSource;
    let (w, id, _, _) = sound_world(cx);
    let other = AppSource {
        serial: 41,
        pid: 4100,
        label: "Radio".to_owned(),
    };
    pick(cx, &w, "window:7");
    // Before the lookup lands (it runs off the UI thread), the person chooses in the live panel.
    cx.update(|cx| voice::set_share_app(id, Some(other.clone()), cx));
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Person(Some(other)));
}

#[gpui::test]
fn a_window_without_a_playing_owner_shares_no_sound(cx: &mut TestAppContext) {
    // The lookup answers `None`: the no-owner and not-playing fallback (Wayland never gets here).
    let (w, id, _, _) = sound_world(cx);
    cx.update(|cx| apps::set_window_sound(Arc::new(|_| Err(NoWindowSound::OwnerNotPlaying)), cx));
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
}

#[gpui::test]
fn a_late_window_sound_is_dropped(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    // The window's lookup is still running when a screen share starts: it lands late and is dropped.
    pick(cx, &w, "window:7");
    pick(cx, &w, "screen:1");
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Person(None));
    // A lookup that lands after its share ended is dropped too.
    pick(cx, &w, "window:7");
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    cx.run_until_parked();
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
}

// ---- #37: a window whose application starts playing late is found (desktop polish 1, Task 12) ----------------------

/// A window lookup that answers `None` for its first `misses` calls, then `music`; it counts every call.
fn late_sound(
    cx: &mut TestAppContext,
    misses: usize,
    music: dilla_media::app_audio::AppSource,
) -> Arc<AtomicUsize> {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    cx.update(|cx| {
        apps::set_window_sound(
            Arc::new(move |_| {
                let n = counted.fetch_add(1, Ordering::SeqCst);
                (n >= misses)
                    .then(|| music.clone())
                    .ok_or(NoWindowSound::OwnerNotPlaying)
            }),
            cx,
        )
    });
    asked
}

/// Moves the test executor's clock on by `d` and runs what came due (no wall-clock wait).
fn advance(cx: &mut TestAppContext, d: Duration) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

#[gpui::test]
fn a_late_window_sound_is_found(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    let asked = late_sound(cx, 2, music.clone());
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    advance(cx, voice::SOUND_RETRY);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    advance(cx, voice::SOUND_RETRY);
    assert_eq!(asked.load(Ordering::SeqCst), 3, "found on the third try");
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music));
    // Found: no further lookup.
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

/// Jonas 2026-12-16 (a game that plays only once it has loaded): the lookup runs every 2 s for 20 s (the first one,
/// then ten more), says why there is no sound yet, then goes on every 10 s for as long as the share runs, and finds a
/// game that starts playing minutes later.
#[gpui::test]
fn a_game_that_plays_minutes_later_is_still_found(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    let fast = 1 + (voice::SOUND_RETRY_FOR.as_millis() / voice::SOUND_RETRY.as_millis()) as usize;
    assert_eq!(fast, 11);
    // Not playing for the first 20 s and two minutes after.
    let asked = late_sound(cx, fast + 12, music.clone());
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    // The share is up.
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    for _ in 0..10 {
        advance(cx, voice::SOUND_RETRY);
    }
    assert_eq!(asked.load(Ordering::SeqCst), fast);
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    assert!(logged("owner_not_playing"), "the log says why, by its code");
    // Then every 10 s, not every 2 s.
    advance(cx, voice::SOUND_RETRY);
    assert_eq!(asked.load(Ordering::SeqCst), fast, "slower now");
    advance(cx, voice::SOUND_RETRY_LATE);
    assert_eq!(asked.load(Ordering::SeqCst), fast + 1);
    for _ in 0..12 {
        advance(cx, voice::SOUND_RETRY_LATE);
    }
    assert_eq!(asked.load(Ordering::SeqCst), fast + 13, "found 2 min later");
    assert_eq!(sound(cx, id), voice::ShareSound::Window(music));
    // Found: no further lookup.
    advance(cx, voice::SOUND_RETRY_LATE * 6);
    assert_eq!(asked.load(Ordering::SeqCst), fast + 13);
}

/// Fix round 1, m4: a window share whose start never comes up (it failed, so `share_seq` never moves on) is looked up
/// only for the fast 20 s, never for ever.
#[gpui::test]
fn a_share_that_never_came_up_stops_looking(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    let fast = 1 + (voice::SOUND_RETRY_FOR.as_millis() / voice::SOUND_RETRY.as_millis()) as usize;
    let asked = late_sound(cx, usize::MAX, music);
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    // The call goes on, the share never shows as up.
    for _ in 0..10 {
        advance(cx, voice::SOUND_RETRY);
    }
    assert_eq!(asked.load(Ordering::SeqCst), fast);
    for _ in 0..30 {
        advance(cx, voice::SOUND_RETRY_LATE);
    }
    assert_eq!(
        asked.load(Ordering::SeqCst),
        fast,
        "no lookup past the fast ones"
    );
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
}

/// #37: a window whose owner cannot be read brings no sound; when the lookup gives up, the log says `owner_unknown`.
#[gpui::test]
fn a_window_with_an_unknown_owner_says_so_when_it_gives_up(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    cx.update(|cx| apps::set_window_sound(Arc::new(|_| Err(NoWindowSound::OwnerUnknown)), cx));
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    for _ in 0..20 {
        advance(cx, voice::SOUND_RETRY);
    }
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
    assert!(logged("owner_unknown"));
}

#[gpui::test]
fn re_resolve_stops_on_choice_end_or_next_share(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    let asked = late_sound(cx, usize::MAX, music.clone());
    // The person chooses (here: no sound) while the lookup still finds nothing.
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    cx.update(|cx| voice::set_share_app(id, None, cx));
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "after the person's choice");
    // The share ends.
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    cx.update(|cx| voice::sync(id, call_state(true), None, cx));
    cx.update(|cx| voice::sync(id, call_state(false), None, cx));
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 2, "after the share ended");
    // The next share starts (a screen, which looks nothing up).
    pick(cx, &w, "window:7");
    cx.run_until_parked();
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    pick(cx, &w, "screen:1");
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 3, "after the next share");
    assert_eq!(sound(cx, id), voice::ShareSound::Person(None));
}

#[gpui::test]
fn no_lookup_for_a_screen_share(cx: &mut TestAppContext) {
    let (w, id, music, _) = sound_world(cx);
    let asked = late_sound(cx, 0, music);
    pick(cx, &w, "screen:1");
    cx.run_until_parked();
    advance(cx, voice::SOUND_RETRY_FOR);
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert_eq!(sound(cx, id), voice::ShareSound::Person(None));
}

// ---- Dilla's own share picker on macOS (Task 45, D22) ---------------------------------------------------------------

/// A listing the system refused (macOS without Screen Recording) leaves the picker open with no tiles and marks it
/// denied, so its empty state says how to allow Screen Recording; the overlay still draws. A listing that was not
/// refused is not denied, even when it is empty.
#[gpui::test]
fn a_denied_listing_shows_how_to_allow_screen_recording(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    cx.update(|cx| {
        share_picker::set_lister(
            Arc::new(|_: share_picker::Cancel| Listing {
                found: vec![],
                denied: true,
            }),
            cx,
        )
    });
    let (_, vcx) = cx.add_window_view(|_, _| PickerHost);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    assert!(vcx.update(|window, cx| share_picker::open(ShareOptions::default(), window, cx)));
    wait_listed(vcx, id);
    let (denied, tiles) = vcx.read(|cx| {
        let p = share_picker::picker_of(id, cx).expect("the picker stays open");
        (p.denied, p.tiles.as_ref().map(Vec::len))
    });
    assert!(denied, "the refusal reaches the picker");
    assert_eq!(tiles, Some(0), "no tiles without Screen Recording");
    // The window draws its picker, as the shell's overlays do.
    vcx.update(|window, cx| {
        assert!(share_picker::overlay(window, cx).is_some());
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.update(|_, cx| share_picker::cancel(id, cx));

    cx.update(|cx| {
        share_picker::set_lister(
            Arc::new(|_: share_picker::Cancel| Vec::<Found>::new().into()),
            cx,
        )
    });
    let (_, vcx) = cx.add_window_view(|_, _| Host);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    let id = vcx.update(|window, _| window.window_handle().window_id());
    assert!(vcx.update(|window, cx| share_picker::open(ShareOptions::default(), window, cx)));
    wait_listed(vcx, id);
    assert!(
        !vcx.read(|cx| share_picker::picker_of(id, cx).unwrap().denied),
        "an empty listing is not a refusal"
    );
}

/// The owner a window's tile was listed with (macOS: `SCWindow.owningApplication`) is the owner the window's sound is
/// looked up for: the pid travels from the listing through the choice to the lookup unchanged.
#[gpui::test]
fn the_listed_owner_reaches_the_window_sound(cx: &mut TestAppContext) {
    let (w, id, _, _) = sound_world(cx);
    cx.update(|cx| {
        share_picker::set_lister(
            Arc::new(|_: share_picker::Cancel| {
                vec![Found {
                    source: DesktopSource {
                        kind: SourceKind::Window,
                        id: 7,
                        title: "Notes".to_owned(),
                        owner: Some(4000),
                    },
                    thumbnail: None,
                }]
                .into()
            }),
            cx,
        )
    });
    let asked: Arc<std::sync::Mutex<Vec<DesktopSource>>> = Arc::default();
    let seen = asked.clone();
    cx.update(|cx| {
        apps::set_window_sound(
            Arc::new(move |source| {
                seen.lock().unwrap().push(source.clone());
                Err(NoWindowSound::OwnerNotPlaying)
            }),
            cx,
        )
    });
    pick(cx, &w, "window:7");
    let deadline = Instant::now() + Duration::from_secs(10);
    while asked.lock().unwrap().is_empty() {
        cx.run_until_parked();
        assert!(
            Instant::now() < deadline,
            "the window's sound was never looked up"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].owner, Some(4000));
    assert_eq!(sound(cx, id), voice::ShareSound::Unset);
}

// ---- Share flow Task 1: thumbnails fill in as they come and stay (KDE) ----------------------------------------------

fn listed_source(kind: SourceKind, id: u64) -> DesktopSource {
    DesktopSource {
        kind,
        id,
        title: String::new(),
        owner: None,
    }
}

/// A 2 x 2 thumbnail.
fn thumb() -> Option<dilla_media::Frame> {
    Some(dilla_media::Frame::rgba(2, 2, vec![200; 16]))
}

/// A focused window whose picker lists through `lister`, opened.
fn picker_with(
    cx: &mut TestAppContext,
    lister: share_picker::RoundLister,
) -> (gpui::WindowHandle<Host>, gpui::WindowId) {
    // The listing runs on its own thread, as the real one does.
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let rec = Arc::new(Recorder::default());
    rec.install(cx);
    cx.update(|cx| share_picker::set_round_lister(lister, cx));
    let w = cx.add_window(|_, _| Host);
    focus(cx, &w);
    assert!(
        w.update(cx, |_, window, cx| {
            share_picker::open(ShareOptions::default(), window, cx)
        })
        .unwrap()
    );
    let id = w.window_id();
    (w, id)
}

/// Whether `id`'s picker has a tile `key` (`None`: no such tile) and it shows a thumbnail.
fn shows_thumb(cx: &mut TestAppContext, id: gpui::WindowId, key: &str) -> Option<bool> {
    cx.read(|cx| {
        share_picker::picker_of(id, cx)?
            .tiles
            .as_ref()?
            .iter()
            .find(|t| t.key.as_ref() == key)
            .map(|t| t.image.is_some())
    })
}

/// How many listings `id`'s picker has finished.
fn listings(cx: &mut TestAppContext, id: gpui::WindowId) -> u64 {
    cx.read(|cx| share_picker::picker_of(id, cx).map_or(0, |p| p.listings))
}

/// Runs the UI until `pred` holds of it (the picker's listing runs on its own thread).
fn wait_ui(cx: &mut TestAppContext, what: &str, pred: impl Fn(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + CALL_WAIT;
    loop {
        cx.run_until_parked();
        if pred(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: never");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs the UI until `id`'s picker has finished `n` listings.
fn wait_listings(cx: &mut TestAppContext, id: gpui::WindowId, n: u64) {
    wait_ui(cx, "the picker's listings", |cx| listings(cx, id) >= n);
}

/// A refresh whose listing gives no new thumbnail for a source (KWin's stream missed its second, or the source was not
/// asked for) keeps the tile's last thumbnail; a source that goes takes its tile with it.
#[gpui::test]
fn a_refresh_keeps_a_tile_s_last_frame(cx: &mut TestAppContext) {
    let rounds = Arc::new(AtomicUsize::new(0));
    let n = rounds.clone();
    let (_w, id) = picker_with(
        cx,
        Arc::new(move |_: share_picker::Round| {
            let round = n.fetch_add(1, Ordering::SeqCst);
            let found = |id, thumbnail| Found {
                source: listed_source(SourceKind::Window, id),
                thumbnail,
            };
            match round {
                0 => vec![found(7, thumb()), found(8, None)],
                1 => vec![found(7, None), found(8, None)],
                _ => vec![found(8, None)],
            }
            .into()
        }),
    );
    wait_listings(cx, id, 1);
    assert_eq!(shows_thumb(cx, id, "window:7"), Some(true));
    assert_eq!(shows_thumb(cx, id, "window:8"), Some(false));
    advance(cx, share_picker::REFRESH);
    wait_listings(cx, id, 2);
    assert_eq!(
        shows_thumb(cx, id, "window:7"),
        Some(true),
        "the refresh without a frame keeps the last one"
    );
    advance(cx, share_picker::REFRESH);
    wait_listings(cx, id, 3);
    assert_eq!(shows_thumb(cx, id, "window:7"), None, "the window went");
    assert_eq!(shows_thumb(cx, id, "window:8"), Some(false));
}

/// A listing that ends without a result (its thread panicked) leaves the tiles and their thumbnails as they were, and
/// the next refresh lists again.
#[gpui::test]
fn a_failed_listing_keeps_the_tiles(cx: &mut TestAppContext) {
    let rounds = Arc::new(AtomicUsize::new(0));
    let n = rounds.clone();
    let (_w, id) = picker_with(
        cx,
        Arc::new(move |_: share_picker::Round| {
            let round = n.fetch_add(1, Ordering::SeqCst);
            let found = |thumbnail| Found {
                source: listed_source(SourceKind::Window, 7),
                thumbnail,
            };
            match round {
                0 => vec![found(thumb())].into(),
                1 => panic!("a listing that fails (expected by this test)"),
                _ => vec![found(None)].into(),
            }
        }),
    );
    wait_listings(cx, id, 1);
    assert_eq!(shows_thumb(cx, id, "window:7"), Some(true));
    advance(cx, share_picker::REFRESH);
    wait_ui(cx, "the failing listing", |_| {
        rounds.load(Ordering::SeqCst) >= 2
    });
    cx.run_until_parked();
    assert_eq!(
        shows_thumb(cx, id, "window:7"),
        Some(true),
        "the tile stays"
    );
    assert_eq!(listings(cx, id), 1, "a failed listing is not a listing");
    // The next refresh lists again (the failed one no longer counts as running).
    wait_ui(cx, "the next listing", |cx| {
        cx.executor().advance_clock(share_picker::REFRESH);
        listings(cx, id) >= 2
    });
    assert_eq!(shows_thumb(cx, id, "window:7"), Some(true));
}

/// Each thumbnail shows as soon as the listing hands it over, before the listing ends (KDE: one KWin stream at a time,
/// about 6 s for all of them).
#[gpui::test]
fn tiles_fill_in_as_frames_arrive(cx: &mut TestAppContext) {
    let (go, wait_go) = std::sync::mpsc::channel::<()>();
    let wait_go = std::sync::Mutex::new(wait_go);
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (_w, id) = picker_with(
        cx,
        Arc::new(move |round: share_picker::Round| {
            let found = |id| Found {
                source: listed_source(SourceKind::Window, id),
                thumbnail: thumb(),
            };
            if first.swap(false, Ordering::SeqCst) {
                round.landed(found(7));
                // The next stream takes its time.
                let _ = wait_go
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(30));
                round.landed(found(8));
            }
            vec![found(7), found(8)].into()
        }),
    );
    wait_ui(cx, "the first thumbnail", |cx| {
        shows_thumb(cx, id, "window:7") == Some(true)
    });
    assert_ne!(shows_thumb(cx, id, "window:8"), Some(true));
    assert_eq!(listings(cx, id), 0, "the listing has not ended");
    go.send(()).unwrap();
    wait_listings(cx, id, 1);
    assert_eq!(shows_thumb(cx, id, "window:7"), Some(true));
    assert_eq!(shows_thumb(cx, id, "window:8"), Some(true));
}

/// The open tab's sources are taken first; after the first listing, only the open tab's sources are taken again.
#[gpui::test]
fn the_open_tab_is_listed_first(cx: &mut TestAppContext) {
    let asked: Arc<std::sync::Mutex<Vec<(SourceKind, bool, bool)>>> = Arc::default();
    let seen = asked.clone();
    let (_w, id) = picker_with(
        cx,
        Arc::new(move |round: share_picker::Round| {
            let screen = listed_source(SourceKind::Screen, 1);
            let window = listed_source(SourceKind::Window, 7);
            seen.lock().unwrap().push((
                round.first,
                (round.wants)(&screen),
                (round.wants)(&window),
            ));
            vec![
                Found {
                    source: screen,
                    thumbnail: thumb(),
                },
                Found {
                    source: window,
                    thumbnail: thumb(),
                },
            ]
            .into()
        }),
    );
    wait_listings(cx, id, 1);
    assert_eq!(
        asked.lock().unwrap()[0],
        (SourceKind::Window, true, true),
        "the picker opens on Windows and the first listing takes every source"
    );
    cx.update(|cx| share_picker::set_tab(id, TileKind::Screen, cx));
    advance(cx, share_picker::REFRESH);
    wait_listings(cx, id, 2);
    // The screen's thumbnail was taken as the first listing ended, exactly one REFRESH (the executor's clock) before
    // this one started: exactly STALE old, so it is taken again.
    assert_eq!(share_picker::STALE, share_picker::REFRESH);
    assert_eq!(
        asked.lock().unwrap()[1],
        (SourceKind::Screen, true, false),
        "a refresh takes the open tab's sources only, a thumbnail exactly STALE old included"
    );
    assert_eq!(
        shows_thumb(cx, id, "window:7"),
        Some(true),
        "the other tab keeps its thumbnails"
    );
}

/// The counting screen of dilla-media's `call-peer` (`share counting <fps>`, examples/call-peer.rs `Counting`): 1920x1080,
/// its frame's number in [`BITS`] blocks of [`BLOCK`] px along its top edge, lowest bit left.
const RATE_W: u32 = 1920;
const RATE_H: u32 = 1080;
const BITS: u32 = 16;
const BLOCK: u32 = 64;

/// The frame number the counting screen wrote into a decoded frame (at whatever size it arrived).
fn number_of(f: &dilla_media::RemoteFrame) -> u64 {
    let (w, h) = (f.width as usize, f.height as usize);
    let y = (BLOCK / 2) as usize * h / RATE_H as usize;
    (0..BITS).fold(0, |n, bit| {
        let x = (bit * BLOCK + BLOCK / 2) as usize * w / RATE_W as usize;
        let green = f.bgra.get((y * w + x) * 4 + 1).copied().unwrap_or(0);
        if green > 128 { n | (1 << bit) } else { n }
    })
}

/// A window's root as the app draws it (`AppView`): the shell cached, the call's video layer over it.
struct ViewerRoot {
    shell: gpui::Entity<dilla_desktop::screens::shell::ShellView>,
    layer: gpui::Entity<voice::layer::VideoLayer>,
}

impl Render for ViewerRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = voice::layer::child(&self.layer, true, voice::wid(window), cx);
        div()
            .size_full()
            .child(
                div().size_full().child(
                    self.shell
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                ),
            )
            .children(layer)
    }
}

/// Removes the decode probe when the test ends, however it ends.
struct ProbeOff;

impl Drop for ProbeOff {
    fn drop(&mut self) {
        dilla_media::probe::set_decoded(None);
    }
}

/// The gaps between `times` (sorted) in ms: `(events per second over secs, p50, p95, max)`.
fn gap_stats(times: &[Instant], secs: f64) -> (f64, f64, f64, f64) {
    let mut gaps: Vec<f64> = times
        .windows(2)
        .map(|p| (p[1] - p[0]).as_secs_f64() * 1000.0)
        .collect();
    gaps.sort_by(f64::total_cmp);
    let at = |q: f64| {
        gaps.get(((gaps.len().max(1) - 1) as f64 * q).round() as usize)
            .copied()
            .unwrap_or(f64::INFINITY)
    };
    (times.len() as f64 / secs, at(0.5), at(0.95), at(1.0))
}

/// The most decode gaps over [`LONG_GAP_MS`] a share's 10 s window may hold: one. A shared CI runner stalls a decoder
/// for 110 to 175 ms now and then, the sender's gaps clean and the rate held (the nightly of 30 December: one gap of
/// 174.8 ms at 29.4 frames a second); two are a stutter.
const MAX_LONG_GAPS: usize = 1;
/// A decode gap longer than this is one a viewer sees as a hitch.
const LONG_GAP_MS: f64 = 100.0;
/// A decode gap longer than this is a freeze, never a hiccup: none may be.
const FREEZE_MS: f64 = 250.0;

/// What the decode gaps of `times` (in order) break of the rule above: more than [`MAX_LONG_GAPS`] over [`LONG_GAP_MS`]
/// (`count`), and one over [`FREEZE_MS`] (`freeze`). With the count of the long gaps, for the log.
#[derive(Debug, PartialEq)]
struct GapRule {
    long: usize,
    count: Option<String>,
    freeze: Option<String>,
}

fn gap_problems(times: &[Instant]) -> GapRule {
    let gaps: Vec<f64> = times
        .windows(2)
        .map(|p| (p[1] - p[0]).as_secs_f64() * 1000.0)
        .collect();
    let long = gaps.iter().filter(|g| **g > LONG_GAP_MS).count();
    let max = gaps.iter().copied().fold(0.0, f64::max);
    GapRule {
        long,
        count: (long > MAX_LONG_GAPS)
            .then(|| format!("{long} decode gaps over {LONG_GAP_MS} ms, at most {MAX_LONG_GAPS}")),
        freeze: (max > FREEZE_MS).then(|| format!("decode gap max {max:.1} ms > {FREEZE_MS}")),
    }
}

/// How many more long gaps than [`MAX_LONG_GAPS`] earn a second window: a runner's stalls come and go, a stutter stays.
const RETAKE_LONG_GAPS: usize = 2;

/// What a window decides.
#[derive(Debug, PartialEq)]
enum ShareVerdict {
    Met,
    /// Only the long gaps missed, and by at most [`RETAKE_LONG_GAPS`]: the 10 s are measured once more.
    Retake,
    Failed,
}

/// The verdict of a window whose other checks found `other` (the floors, the p95, a freeze, the sender's pacing, the
/// redraws) and whose decode gaps were `rule`. Anything in `other` fails at once; a narrow miss of the long gaps alone is
/// measured again, once (`retaken`: this is the second window), and fails only when that one misses too.
fn share_verdict(other: &[String], rule: &GapRule, retaken: bool) -> ShareVerdict {
    if !other.is_empty() || rule.freeze.is_some() {
        return ShareVerdict::Failed;
    }
    match rule.count {
        None => ShareVerdict::Met,
        Some(_) if !retaken && rule.long <= MAX_LONG_GAPS + RETAKE_LONG_GAPS => {
            ShareVerdict::Retake
        }
        Some(_) => ShareVerdict::Failed,
    }
}

/// A frame every `interval_ms` for 10 s from `t0`, with the gaps `long` (ms) in place of some, spread evenly.
fn frames_with(t0: Instant, interval_ms: f64, long: &[f64]) -> Vec<Instant> {
    let n = (10_000.0 / interval_ms) as usize;
    let places: Vec<usize> = (1..=long.len()).map(|j| j * n / (long.len() + 1)).collect();
    let mut at = 0.0;
    let mut times = vec![t0];
    for i in 0..n {
        at += places
            .iter()
            .position(|p| *p == i)
            .map_or(interval_ms, |j| long[j]);
        times.push(t0 + Duration::from_secs_f64(at / 1000.0));
    }
    times
}

/// The gap rule passes one runner hiccup and fails a stutter: two long gaps, or one freeze.
#[test]
fn one_decoder_hiccup_passes_and_a_stutter_fails() {
    let t0 = Instant::now();
    let verdict = |interval: f64, long: &[f64]| gap_problems(&frames_with(t0, interval, long));
    let clean = |long| GapRule {
        long,
        count: None,
        freeze: None,
    };
    assert_eq!(verdict(33.3, &[]), clean(0));
    // The nightly of 30 December, at 30 and at 60 frames a second.
    assert_eq!(verdict(33.3, &[174.8]), clean(1));
    assert_eq!(verdict(16.7, &[113.7]), clean(1));
    let two = verdict(33.3, &[120.0, 120.0]);
    assert_eq!(two.long, 2);
    assert_eq!(
        two.count.as_deref(),
        Some("2 decode gaps over 100 ms, at most 1")
    );
    assert_eq!(two.freeze, None);
    let frozen = verdict(16.7, &[260.0]);
    assert_eq!((frozen.long, frozen.count), (1, None));
    assert_eq!(
        frozen.freeze.as_deref(),
        Some("decode gap max 260.0 ms > 250")
    );
}

/// A narrow miss of the long gaps alone is measured again, once: the share passes when the second window meets the rule,
/// and fails when it misses too. Anything else fails at once: a floor, the p95, a freeze, or more long gaps than a
/// runner's stalls make.
#[test]
fn a_narrow_miss_of_the_long_gaps_alone_is_measured_once_more() {
    use ShareVerdict::{Failed, Met, Retake};
    let t0 = Instant::now();
    let rule = |long: &[f64]| gap_problems(&frames_with(t0, 33.3, long));
    let none: &[String] = &[];
    // The two windows of #334's 30 fps runs: two gaps over 100 ms, the floors met.
    let narrow = rule(&[196.2, 113.5]);
    assert_eq!(share_verdict(none, &narrow, false), Retake);
    assert_eq!(
        share_verdict(none, &rule(&[150.0]), true),
        Met,
        "the retake passes"
    );
    assert_eq!(
        share_verdict(none, &narrow, true),
        Failed,
        "the retake misses too"
    );
    assert_eq!(
        share_verdict(none, &rule(&[120.0, 120.0, 120.0]), false),
        Retake
    );
    assert_eq!(
        share_verdict(none, &rule(&[120.0; 4]), false),
        Failed,
        "a stutter"
    );
    let floor = ["decoded 26.0/s < 27.5".to_owned()];
    assert_eq!(
        share_verdict(&floor, &narrow, false),
        Failed,
        "a floor missed too"
    );
    assert_eq!(share_verdict(&floor, &rule(&[]), false), Failed);
    assert_eq!(
        share_verdict(none, &rule(&[120.0, 260.0]), false),
        Failed,
        "a freeze"
    );
    assert_eq!(share_verdict(none, &rule(&[]), false), Met);
}

/// Smooth video (Jonas 2026-12-16, "You need to test 60 fps"): alice shares a 1080p screen at `fps` (the quality menu's
/// 1080p/`fps`) through dilla-media's pacing, VP8 encoder and sframe under her call group's keys, and dilla-testhost's
/// SFU; bob watches it on his shell's stage through his window's real media session. Alice's media runs in a `call-peer`
/// process (the counting screen, `share counting`): the frame hook routes one call per process, and bob's is this one.
/// Over 10 s (after 2 s from bob's first frame, for the link's bandwidth estimate to ramp up, and once bob's window told
/// the call it watches the share: that tell, `voice::watching::STEADY` after the share's first draw, adds bob to its
/// watchers and so draws the stage once, as it should; it is no frame's draw, and it took 7 ms with the video at 60/s):
/// - bob decodes at least 55/60 of `fps` frames a second, each a new frame (the number the sender wrote in its pixels
///   moves on: no repeat of a frame fakes the rate), at the top layer (1920x1080);
/// - the gaps between decoded frames are at most 1.5 intervals at p95, at most one of them is over 100 ms, and none is
///   over 250 ms ([`gap_problems`]: one runner hiccup passes, a stutter does not). A window that misses only on the
///   long gaps, by at most [`RETAKE_LONG_GAPS`], is measured once more and fails only if that one misses too
///   ([`share_verdict`]); both windows are in the log;
/// - the video's own view (the window's video layer, under a root drawn as the app's) draws at least 55/60 of `fps`
///   times a second;
/// - the frames redraw nothing but the video: the shell, its sidebar and main parts, the log, the voice panel and the
///   members list draw 0 times (bob's state is not synced in the window, so only frames could draw them);
/// - alice's pacing sends at gaps of at most 1.2 intervals at p95.
fn a_share_reaches_the_viewer_at(cx: &mut TestAppContext, tag: &'static str, fps: u32) {
    use dilla_desktop::screens::redraws::{self, Panel};
    use dilla_desktop::screens::shell::{Clock, ShellView};
    use gpui::AppContext as _;
    // The decode probe is process-wide: the world holds the process's one media slot, so no other test decodes.
    let w = world(tag);
    // The call's frames wake the window's repaint loop from the call's threads (real time, not the test scheduler's).
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let decoded = Arc::new(std::sync::Mutex::new(Vec::<(Instant, u64, u32, u32)>::new()));
    let d = decoded.clone();
    dilla_media::probe::set_decoded(Some(Arc::new(move |f: &dilla_media::RemoteFrame| {
        let at = Instant::now();
        let n = number_of(f);
        d.lock().unwrap().push((at, n, f.width, f.height));
    })));
    let _probe = ProbeOff;

    // Alice joins with her media in a `call-peer` of its own: the frame hook routes one call per process, and bob's
    // window holds this one's.
    let mut alice = w.rt.block_on(async {
        tokio::task::spawn_blocking(call_world::MediaPeer::build)
            .await
            .unwrap();
        w.alice
            .voice()
            .join(w.voice)
            .await
            .unwrap()
            .expect("alice joins");
        let link = w
            .alice
            .voice()
            .media()
            .borrow()
            .clone()
            .expect("a media link");
        let url = w._host.rtc_url(&link.url);
        let token = link.token.to_string();
        let first = link.epochs.borrow().clone().expect("the join epoch");
        tokio::task::spawn_blocking(move || {
            // No microphone: no audio level or speaking ring moves on bob's screen, only the video.
            let mut m = call_world::MediaPeer::listen(&url, &token);
            m.epoch(&first);
            m.next("connected", CALL_WAIT);
            m
        })
        .await
        .unwrap()
    });
    // Alice's media follows her call group's keys (bob's join moves them), as her desktop's session would.
    let alice_epoch = |w: &World| {
        w.alice
            .voice()
            .media()
            .borrow()
            .clone()
            .and_then(|l| l.epochs.borrow().clone())
    };
    let mut keyed = alice_epoch(&w).map(|e| e.epoch);

    // Bob's shell shows the voice channel's stage and joins its call.
    let bob_state = w.bob.state().borrow().clone();
    let community = bob_state
        .channel(w.voice)
        .expect("the voice channel")
        .community_id;
    let (bob, voice_id) = (w.bob.clone(), w.voice);
    let root = cx.add_window(move |window, cx| {
        let shell = cx.new(|cx| {
            ShellView::new(
                bob_state,
                Some(bob),
                Some(voice_id),
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let layer = cx.new(|cx| voice::layer::VideoLayer::new(window, cx));
        ViewerRoot { shell, layer }
    });
    let wb = root.window_id();
    let shell = root.update(cx, |r, _, _| r.shell.clone()).unwrap();
    shell.update(cx, |s, cx| {
        s.navigate(
            dilla_desktop::router::Route::Channel {
                community,
                channel: Some(voice_id),
            },
            cx,
        )
    });
    cx.run_until_parked();
    cx.update(|cx| voice::join(w.voice, wb, cx));
    cx.run_until_parked();
    let bob_epoch =
        w.rt.block_on(until(&w.bob, "bob is in the call", |s| {
            s.voice.call.phase == CallPhase::In
        }))
        .voice
        .call
        .epoch
        .expect("bob's epoch");
    // Bob is muted: this machine's microphone must not make him speak (a speaking change redraws the sidebar).
    w.bob.voice().set_muted(true);
    w.rt.block_on(until(&w.bob, "bob mutes", |s| s.voice.self_mute));
    w.rt.block_on(until(&w.alice, "alice reaches bob's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= bob_epoch)
    }));
    if let Some(e) = alice_epoch(&w) {
        keyed = Some(e.epoch);
        alice.epoch(&e);
    }
    // The instance grants alice a sharing slot, as her desktop's share asks before it publishes.
    w.rt.block_on(
        w.alice
            .voice()
            .set_share(dilla_client::state::voice::LocalShare {
                camera: false,
                screen: true,
                screen_audio: false,
            }),
    )
    .unwrap()
    .expect("the instance gives alice a sharing slot");
    alice.send(&format!("share counting {fps}"));
    let shared = alice.next("share", CALL_WAIT);
    assert!(shared["error"].is_null(), "alice's share: {shared}");
    // The pull times come in Unix µs from the peer: this pair places them on this process's clock.
    let (ref_instant, ref_unix) = (Instant::now(), std::time::SystemTime::now());

    // The app's own loop: the shell follows bob's state (not inside the window), the UI runs as frames wake it.
    // Alice is asked from the loop and between the windows.
    let alice = std::cell::RefCell::new(alice);
    let mut seen = w.bob.state().borrow().clone();
    let mut moved = Instant::now();
    let mut step = |cx: &mut TestAppContext, sync_bob: bool| -> bool {
        if let Some(e) = alice_epoch(&w).filter(|e| Some(e.epoch) != keyed) {
            keyed = Some(e.epoch);
            alice.borrow_mut().epoch(&e);
        }
        let nb = w.bob.state().borrow().clone();
        let bob_moved = !Arc::ptr_eq(&nb, &seen);
        if bob_moved && sync_bob {
            shell.update(cx, |s, cx| s.set_state(nb.clone(), cx));
        }
        seen = nb;
        cx.run_until_parked();
        cx.executor().advance_clock(moved.elapsed());
        moved = Instant::now();
        std::thread::sleep(Duration::from_micros(500));
        bob_moved
    };
    let deadline = Instant::now() + CALL_WAIT;
    let first = loop {
        step(cx, true);
        let top = decoded
            .lock()
            .unwrap()
            .iter()
            .find(|f| (f.2, f.3) == (RATE_W, RATE_H))
            .map(|f| f.0);
        if let Some(t) = top {
            break t;
        }
        assert!(Instant::now() < deadline, "bob never decoded a 1080p frame");
    };
    let panels = [
        Panel::Shell,
        Panel::Sidebar,
        Panel::Main,
        Panel::Timeline,
        Panel::VoicePanel,
        Panel::Members,
    ];
    let snap = |cx: &mut TestAppContext| {
        cx.update(|cx: &mut App| {
            (
                Instant::now(),
                voice::layer::renders(wb, cx),
                panels.map(|p| redraws::draws(wb, p, cx)),
                voice::ui_of(wb, cx).map_or(0, |u| u.video_draws_for_tests()),
            )
        })
    };
    // The share's state settles: 2 s of ramp-up, and bob's watching told (its draw of the stage done, a few frames on).
    let told = |cx: &mut TestAppContext| {
        cx.update(|cx: &mut App| !voice::watching::told(wb, cx).is_empty())
    };
    let told_by = Instant::now() + CALL_WAIT;
    while Instant::now() < first + Duration::from_secs(2) || !told(cx) {
        step(cx, true);
        assert!(
            Instant::now() < told_by,
            "bob's window never told the call it watches the share"
        );
    }
    let settled = Instant::now();
    while Instant::now() < settled + Duration::from_millis(250) {
        step(cx, true);
    }
    let interval = 1000.0 / f64::from(fps);
    let least = f64::from(fps) * 55.0 / 60.0;
    let (mut number, mut first_window) = (1, None::<String>);
    let fails = loop {
        let start = snap(cx);
        let mut bob_states = 0u32;
        while Instant::now() < start.0 + Duration::from_secs(10) {
            bob_states += u32::from(step(cx, false));
        }
        let end = snap(cx);
        let (t0, t1) = (start.0, end.0);
        let secs = (t1 - t0).as_secs_f64();

        let inside = |t: &Instant| *t >= t0 && *t <= t1;
        let frames: Vec<(Instant, u64, u32, u32)> = decoded
            .lock()
            .unwrap()
            .iter()
            .filter(|f| inside(&f.0))
            .copied()
            .collect();
        let times: Vec<Instant> = frames.iter().map(|f| f.0).collect();
        let (dec_fps, p50, p95, max) = gap_stats(&times, secs);
        let gap_rule = gap_problems(&times);
        let long_gaps = gap_rule.long;
        let low_layer = frames
            .iter()
            .filter(|f| (f.2, f.3) != (RATE_W, RATE_H))
            .count();
        let numbers: Vec<u64> = frames.iter().map(|f| f.1).collect();
        let mut distinct = numbers.clone();
        distinct.dedup();
        let backwards = numbers.windows(2).filter(|p| p[1] < p[0]).count();
        let repeats = numbers.len() - distinct.len();
        let longest_run = numbers
            .chunk_by(|a, b| a == b)
            .map(<[u64]>::len)
            .max()
            .unwrap_or(0);
        let skipped: u64 = distinct
            .windows(2)
            .map(|p| p[1].saturating_sub(p[0]).saturating_sub(1))
            .sum();
        let distinct_fps = distinct.len() as f64 / secs;
        alice.borrow_mut().send("pulls");
        let pulls = alice.borrow_mut().next("pulls", CALL_WAIT);
        let ref_us = ref_unix
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros() as i128;
        let sent: Vec<Instant> = pulls["us"]
            .as_array()
            .expect("the pull times")
            .iter()
            .filter_map(serde_json::Value::as_u64)
            .filter_map(|us| {
                let off = i128::from(us) - ref_us;
                let d = Duration::from_micros(off.unsigned_abs() as u64);
                if off >= 0 {
                    ref_instant.checked_add(d)
                } else {
                    ref_instant.checked_sub(d)
                }
            })
            .filter(inside)
            .collect();
        let (sent_fps, s50, s95, smax) = gap_stats(&sent, secs);
        // The video's own view (the window's video layer) draws the stage's pictures; `video_draws` counts its reads of
        // the newest images.
        let draws = end.1 - start.1;
        let draw_fps = draws as f64 / secs;
        let image_reads = end.3 - start.3;
        let redrawn: Vec<u64> = (0..panels.len()).map(|i| end.2[i] - start.2[i]).collect();

        eprintln!("window {number} of at most 2");
        eprintln!("fps {fps} window_s {secs:.2}");
        eprintln!(
            "decoded fps {dec_fps:.1} distinct_fps {distinct_fps:.1} gap_ms p50 {p50:.1} p95 {p95:.1} max {max:.1} over_100 {long_gaps} low_layer {low_layer}"
        );
        eprintln!(
            "numbers backwards {backwards} repeats {repeats} longest_run {longest_run} skipped {skipped}"
        );
        eprintln!("sent fps {sent_fps:.1} gap_ms p50 {s50:.1} p95 {s95:.1} max {smax:.1}");
        eprintln!("layer_draws {draws} per_s {draw_fps:.1} image_reads {image_reads}");
        eprintln!(
            "redraws shell {} sidebar {} main {} timeline {} voice_panel {} members {} bob_states {bob_states}",
            redrawn[0], redrawn[1], redrawn[2], redrawn[3], redrawn[4], redrawn[5]
        );

        let mut fails = Vec::new();
        let mut check = |ok: bool, what: String| {
            if !ok {
                fails.push(what);
            }
        };
        check(
            dec_fps >= least,
            format!("decoded {dec_fps:.1}/s < {least:.1}"),
        );
        check(
            distinct_fps >= least,
            format!("new frames {distinct_fps:.1}/s < {least:.1}"),
        );
        check(low_layer == 0, format!("{low_layer} frames below 1080p"));
        check(
            p95 <= interval * 1.5,
            format!("decode gap p95 {p95:.1} ms > {:.1}", interval * 1.5),
        );
        check(
            backwards == 0,
            format!("{backwards} frame numbers went back"),
        );
        check(
            longest_run <= 2,
            format!("a frame repeated {longest_run} times in a row"),
        );
        check(
            repeats * 50 <= numbers.len(),
            format!("{repeats} of {} decoded frames were repeats", numbers.len()),
        );
        check(
            draw_fps >= least,
            format!("the video layer drew {draw_fps:.1}/s < {least:.1}"),
        );
        check(
            s95 <= interval * 1.2,
            format!("send gap p95 {s95:.1} ms > {:.1}", interval * 1.2),
        );
        for (p, n) in panels.iter().zip(&redrawn) {
            check(*n == 0, format!("{p:?} drew {n} times for frames"));
        }
        let summary = format!(
            "decoded {dec_fps:.1}/s, p95 {p95:.1} ms, max {max:.1} ms, {long_gaps} over {LONG_GAP_MS} ms, skipped {skipped}"
        );
        match share_verdict(&fails, &gap_rule, number == 2) {
            ShareVerdict::Met => {
                if number == 2 {
                    eprintln!("the retake met the budget: {summary}");
                }
                break Vec::new();
            }
            ShareVerdict::Retake => {
                eprintln!(
                    "window 1 missed only on the long decode gaps ({summary}): the 10 s are measured once more"
                );
                first_window = Some(summary);
                number += 1;
            }
            ShareVerdict::Failed => {
                fails.extend(gap_rule.count);
                fails.extend(gap_rule.freeze);
                if let Some(first) = &first_window {
                    fails.push(format!(
                        "the retake missed too; window 1: {first}; window 2: {summary}"
                    ));
                }
                break fails;
            }
        }
    };
    alice.into_inner().quit();
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// [`a_share_reaches_the_viewer_at`] at 60 fps.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_60_fps_share_reaches_the_viewer_at_60_fps(cx: &mut TestAppContext) {
    a_share_reaches_the_viewer_at(cx, "t-share-60fps", 60);
}

/// The control: the same at 30 fps.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_30_fps_share_reaches_the_viewer_at_30_fps(cx: &mut TestAppContext) {
    a_share_reaches_the_viewer_at(cx, "t-share-30fps", 30);
}

/// Share quality badge Task 1b (wire 10): alice shares a 1080p screen at 60 fps (in a `call-peer`, as
/// [`a_share_reaches_the_viewer_at`]) and her client tells the call its published quality, 1080p60, as her desktop's
/// session does from her own preview (`FrameFeed::own_published`); bob watches in his window's real media session, and
/// his screen tile's badge reads the setting 1080p60, carried by the call group's class-6 message. Bob is in the call
/// before alice shares.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_viewer_s_badge_reads_the_sharer_s_setting(cx: &mut TestAppContext) {
    the_viewer_s_badge_reads(cx, "t-share-badge", false);
}

/// Fix round 1, I2: the same with bob joining once alice's share runs and her quality was said: her client says it
/// again for the new epoch (and once more after), and what bob reads while his join is under way is kept for it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_viewer_joining_mid_share_reads_the_sharer_s_setting(cx: &mut TestAppContext) {
    the_viewer_s_badge_reads(cx, "t-share-badge-late", true);
}

/// [`the_viewer_s_badge_reads_the_sharer_s_setting`]: bob joins before alice shares, or (`late`) after.
fn the_viewer_s_badge_reads(cx: &mut TestAppContext, tag: &'static str, late: bool) {
    use dilla_client::state::voice::ShareSetting;
    let w = world(tag);
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut alice = w.rt.block_on(async {
        tokio::task::spawn_blocking(call_world::MediaPeer::build)
            .await
            .unwrap();
        w.alice
            .voice()
            .join(w.voice)
            .await
            .unwrap()
            .expect("alice joins");
        let link = w
            .alice
            .voice()
            .media()
            .borrow()
            .clone()
            .expect("a media link");
        let url = w._host.rtc_url(&link.url);
        let token = link.token.to_string();
        let first = link.epochs.borrow().clone().expect("the join epoch");
        tokio::task::spawn_blocking(move || {
            let mut m = call_world::MediaPeer::listen(&url, &token);
            m.epoch(&first);
            m.next("connected", CALL_WAIT);
            m
        })
        .await
        .unwrap()
    });
    let alice_epoch = |w: &World| {
        w.alice
            .voice()
            .media()
            .borrow()
            .clone()
            .and_then(|l| l.epochs.borrow().clone())
    };
    let mut keyed = alice_epoch(&w).map(|e| e.epoch);
    let shares = |alice: &mut call_world::MediaPeer| {
        w.rt.block_on(
            w.alice
                .voice()
                .set_share(dilla_client::state::voice::LocalShare {
                    camera: false,
                    screen: true,
                    screen_audio: false,
                }),
        )
        .unwrap()
        .expect("the instance gives alice a sharing slot");
        alice.send("share counting 60");
        let shared = alice.next("share", CALL_WAIT);
        assert!(shared["error"].is_null(), "alice's share: {shared}");
        w.alice.voice().set_share_quality(Some(ShareSetting {
            height: 1080,
            fps: 60,
        }));
    };
    if late {
        shares(&mut alice);
        // Her quality was said (and confirmed) in the call before bob's join.
        std::thread::sleep(Duration::from_secs(4));
    }
    let b = window_for(cx, &w.bob);
    let wb = b.window_id();
    cx.update(|cx| voice::join(w.voice, wb, cx));
    cx.run_until_parked();
    let bob_epoch =
        w.rt.block_on(until(&w.bob, "bob is in the call", |s| {
            s.voice.call.phase == CallPhase::In
        }))
        .voice
        .call
        .epoch
        .expect("bob's epoch");
    w.bob.voice().set_muted(true);
    w.rt.block_on(until(&w.alice, "alice reaches bob's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= bob_epoch)
    }));
    if let Some(e) = alice_epoch(&w) {
        keyed = Some(e.epoch);
        alice.epoch(&e);
    }
    if !late {
        shares(&mut alice);
    }
    let key = dilla_media::StreamKey {
        device: w.alice.state().borrow().account.device_id.unwrap().hex(),
        kind: ShareKind::Screen,
    };
    let deadline = Instant::now() + CALL_WAIT;
    let mut moved = Instant::now();
    let badge = loop {
        if let Some(e) = alice_epoch(&w).filter(|e| Some(e.epoch) != keyed) {
            keyed = Some(e.epoch);
            alice.epoch(&e);
        }
        resync(cx, wb, &w.bob);
        cx.run_until_parked();
        cx.executor().advance_clock(moved.elapsed());
        moved = Instant::now();
        let badge = cx.read(|cx| voice::share_badge(wb, &key, cx));
        if let Some(b) = badge.filter(|b| b.setting.is_some()) {
            break b;
        }
        assert!(
            Instant::now() < deadline,
            "bob's badge never read a setting: {badge:?}; bob's settings {:?}",
            w.bob.state().borrow().voice.share_settings
        );
        std::thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(
        badge.setting,
        Some(voice::frames::ShareQuality {
            height: 1080,
            fps: 60
        })
    );
    alice.quit();
}

/// Share quality badge Task 3 (wire 10, call state kind 2): alice shares a screen (in a `call-peer`, as
/// [`a_share_reaches_the_viewer_at`]); bob watches it on his shell's stage, drawn by his window's video layer. Once his
/// layer painted it for 2 s, his client tells the call (class 6), and alice reads "1 watching" on her share: bob.
/// Bob's window is minimised: 2 s later he tells the call he watches nothing, and alice's count drops to 0.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_sharer_sees_who_watches_until_the_viewer_minimises(cx: &mut TestAppContext) {
    use dilla_desktop::screens::shell::{Clock, ShellView};
    use gpui::AppContext as _;
    let w = world("t-share-watching");
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut alice = w.rt.block_on(async {
        tokio::task::spawn_blocking(call_world::MediaPeer::build)
            .await
            .unwrap();
        w.alice
            .voice()
            .join(w.voice)
            .await
            .unwrap()
            .expect("alice joins");
        let link = w
            .alice
            .voice()
            .media()
            .borrow()
            .clone()
            .expect("a media link");
        let url = w._host.rtc_url(&link.url);
        let token = link.token.to_string();
        let first = link.epochs.borrow().clone().expect("the join epoch");
        tokio::task::spawn_blocking(move || {
            let mut m = call_world::MediaPeer::listen(&url, &token);
            m.epoch(&first);
            m.next("connected", CALL_WAIT);
            m
        })
        .await
        .unwrap()
    });
    let alice_epoch = |w: &World| {
        w.alice
            .voice()
            .media()
            .borrow()
            .clone()
            .and_then(|l| l.epochs.borrow().clone())
    };
    let mut keyed = alice_epoch(&w).map(|e| e.epoch);

    // Bob's shell shows the voice channel's stage, under his window's video layer, and joins its call.
    let bob_state = w.bob.state().borrow().clone();
    let community = bob_state
        .channel(w.voice)
        .expect("the voice channel")
        .community_id;
    let (bob, voice_id) = (w.bob.clone(), w.voice);
    let root = cx.add_window(move |window, cx| {
        let shell = cx.new(|cx| {
            ShellView::new(
                bob_state,
                Some(bob),
                Some(voice_id),
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let layer = cx.new(|cx| voice::layer::VideoLayer::new(window, cx));
        ViewerRoot { shell, layer }
    });
    let wb = root.window_id();
    let shell = root.update(cx, |r, _, _| r.shell.clone()).unwrap();
    shell.update(cx, |s, cx| {
        s.navigate(
            dilla_desktop::router::Route::Channel {
                community,
                channel: Some(voice_id),
            },
            cx,
        )
    });
    cx.run_until_parked();
    cx.update(|cx| voice::join(w.voice, wb, cx));
    cx.run_until_parked();
    let bob_epoch =
        w.rt.block_on(until(&w.bob, "bob is in the call", |s| {
            s.voice.call.phase == CallPhase::In
        }))
        .voice
        .call
        .epoch
        .expect("bob's epoch");
    w.bob.voice().set_muted(true);
    w.rt.block_on(until(&w.alice, "alice reaches bob's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= bob_epoch)
    }));
    if let Some(e) = alice_epoch(&w) {
        keyed = Some(e.epoch);
        alice.epoch(&e);
    }
    w.rt.block_on(
        w.alice
            .voice()
            .set_share(dilla_client::state::voice::LocalShare {
                camera: false,
                screen: true,
                screen_audio: false,
            }),
    )
    .unwrap()
    .expect("the instance gives alice a sharing slot");
    alice.send("share counting 30");
    let shared = alice.next("share", CALL_WAIT);
    assert!(shared["error"].is_null(), "alice's share: {shared}");

    let alice_device = w.alice.state().borrow().account.device_id.unwrap();
    let bob_user = w.bob.state().borrow().account.user_id.unwrap();
    let watching = |w: &World| {
        let s = w.alice.state().borrow().clone();
        voice::watching::watchers(&s, alice_device)
    };
    // Fix round 1: alice's own window (her shell on the call's stage, drawn from her state; her media is the
    // `call-peer`'s), where her own share tile counts who watches.
    let alice_state = w.alice.state().borrow().clone();
    let alice_root = cx.add_window(move |window, cx| {
        let shell = cx.new(|cx| {
            ShellView::new(
                alice_state,
                None,
                Some(voice_id),
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let layer = cx.new(|cx| voice::layer::VideoLayer::new(window, cx));
        ViewerRoot { shell, layer }
    });
    let wa = alice_root.window_id();
    let alice_shell = alice_root.update(cx, |r, _, _| r.shell.clone()).unwrap();
    alice_shell.update(cx, |s, cx| {
        s.navigate(
            dilla_desktop::router::Route::Channel {
                community,
                channel: Some(voice_id),
            },
            cx,
        )
    });
    let shown = move |cx: &mut TestAppContext| {
        cx.update(|cx: &mut App| voice::ui_of(wa, cx).map_or(0, |u| u.watchers_shown(alice_device)))
    };
    // The app's loop: the shells follow bob's and alice's states, the UI runs on real time.
    let mut moved = Instant::now();
    let mut run_until =
        |cx: &mut TestAppContext,
         what: &str,
         done: &dyn Fn(&World, &mut TestAppContext) -> bool| {
            let deadline = Instant::now() + CALL_WAIT;
            while !done(&w, cx) {
                if let Some(e) = alice_epoch(&w).filter(|e| Some(e.epoch) != keyed) {
                    keyed = Some(e.epoch);
                    alice.epoch(&e);
                }
                let nb = w.bob.state().borrow().clone();
                shell.update(cx, |s, cx| s.set_state(nb, cx));
                let na = w.alice.state().borrow().clone();
                alice_shell.update(cx, |s, cx| s.set_state(na, cx));
                cx.run_until_parked();
                cx.executor().advance_clock(moved.elapsed());
                moved = Instant::now();
                assert!(
                    Instant::now() < deadline,
                    "{what}: never; alice reads {:?}",
                    watching(&w).len()
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
    run_until(cx, "alice reads 1 watching", &|w, _| {
        watching(w) == vec![bob_user]
    });
    run_until(cx, "alice's own tile shows 1 watching", &|_, cx| {
        shown(cx) == 1
    });
    // Bob minimises his window: his layer's pictures are no longer on a screen.
    cx.simulate_window_visibility_change(root.into(), gpui::WindowVisibility::Hidden);
    run_until(cx, "alice reads 0 watching", &|w, _| watching(w).is_empty());
    run_until(cx, "alice's own tile shows none", &|_, cx| shown(cx) == 0);
    alice.quit();
}
