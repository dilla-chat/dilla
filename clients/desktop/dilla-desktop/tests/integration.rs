//! Task 28's cross-area tests: flows of the web e2e suites that cross areas, against a real dillad (dilla-testhost).
//!
//! The app is the real `AppView` in a GPUI test window, on a client of the person's (the workspace window a sign-in
//! hands over to) or started by the window itself from its data root (a restart). The other people are headless clients.
//! The window is driven through what its controls call (the palette's keys, the pins dialog's jump, the shell's route);
//! what it shows is read from its client's state and its areas. `#[ignore]`d like every real-dillad suite: the
//! desktop-gpui CI job runs them on Linux with `cargo test -p dilla-desktop --test integration -- --ignored`.

mod support;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::state::threads::OpenThread;
use dilla_client::state::{
    AppState, ChannelId, CommunityId, MessageId, TimelineItem, TimelineItemState,
};
use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::router::Route;
use dilla_desktop::screens::shell::ShellView;
use gpui::{Entity, TestAppContext, VisualTestContext};

use dilla_client::testing::scratch::ScratchDir;
use support::world::{self, Host, Person};

const WAIT: Duration = Duration::from_secs(60);

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// A real instance, Ada and Björn signed up and set up, and a community owned by `owner` (0 Ada, 1 Björn) with #general
/// that the other one joined. The sessions are cleared, so each client establishes its own from its device key.
struct World {
    rt: tokio::runtime::Runtime,
    host: Host,
    ada: Person,
    bjorn: Person,
    community: [u8; 16],
}

fn world(tag: &str, owner: usize) -> World {
    let rt = runtime();
    let host = world::start_host(tag, "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let (ada, bjorn) = rt.block_on(async {
        let ada = world::sign_up(&host, &invite, "ada", "Ada", tag).await;
        let bjorn = world::sign_up(&host, &invite, "bjorn", "Björn", tag).await;
        (ada, bjorn)
    });
    let community = if owner == 0 {
        world::community(&host, &ada, "Cross", &[&bjorn])
    } else {
        world::community(&host, &bjorn, "Cross", &[&ada])
    };
    world::clear_session(&ada);
    world::clear_session(&bjorn);
    World {
        rt,
        host,
        ada,
        bjorn,
        community,
    }
}

impl World {
    fn start(&self, p: &Person) -> Client {
        self.rt.block_on(world::start(p))
    }

    fn wait(&self, client: &Client, what: &str, pred: impl Fn(&AppState) -> bool) -> Arc<AppState> {
        self.rt.block_on(world::wait_for(client, WAIT, what, pred))
    }

    fn general(&self, client: &Client) -> ChannelId {
        let c = CommunityId(self.community);
        self.wait(client, "the channel list", |s| {
            s.channel_named(c, "general").is_some()
        })
        .channel_named(c, "general")
        .unwrap()
        .id
    }

    fn open(&self, client: &Client, channel: ChannelId) {
        self.rt
            .block_on(client.open_channel(channel))
            .unwrap()
            .expect("the channel opens");
    }

    /// Sends `body` in `channel` and waits until `client` stored it; answers its id.
    fn send(&self, client: &Client, channel: ChannelId, body: &str) -> MessageId {
        self.rt
            .block_on(client.send_text(channel, body.to_owned()))
            .unwrap()
            .expect("queued");
        self.stored(client, channel, body)
    }

    /// The id of the stored item `body` of `channel` once `client` holds it.
    fn stored(&self, client: &Client, channel: ChannelId, body: &str) -> MessageId {
        let s = self.wait(client, &format!("{body:?} stored"), |s| {
            item(s, channel, body)
                .is_some_and(|i| i.seq.is_some() && i.state == TimelineItemState::Ok)
        });
        item(&s, channel, body).unwrap().msg_id.unwrap()
    }
}

fn item<'a>(s: &'a AppState, channel: ChannelId, body: &str) -> Option<&'a TimelineItem> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body)
}

/// The data root the app lists `p`'s instance in (`<root>/instances/<n>` is its data dir).
fn root_of(p: &Person) -> std::path::PathBuf {
    p.cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf()
}

/// The workspace window on `client` (the sign-in's hand-over), at the test window's size.
fn window_on<'a>(
    cx: &'a mut TestAppContext,
    p: &Person,
    client: &Rc<Client>,
) -> (Entity<AppView>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = Launch::live(Some(root_of(p)), p.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(client.clone());
    cx.add_window_view(move |window, cx| AppView::new(launch, window, cx))
}

/// Draws and runs the window's work once.
fn pump(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_millis(20));
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(20));
}

/// Pumps the window until `pred` holds (at most [`WAIT`]).
fn until(
    vcx: &mut VisualTestContext,
    what: &str,
    mut pred: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        pump(vcx);
        if pred(vcx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
    }
}

fn shell_of(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> Entity<ShellView> {
    app.read_with(vcx, |a, _| a.shell())
        .expect("the window shows the shell")
}

/// The shell goes to `channel` of the world's community, as a click on its row does.
fn go_to(
    app: &Entity<AppView>,
    vcx: &mut VisualTestContext,
    community: [u8; 16],
    channel: ChannelId,
) {
    let shell = shell_of(app, vcx);
    shell.update(vcx, |s, cx| {
        s.navigate(
            Route::Channel {
                community: CommunityId(community),
                channel: Some(channel),
            },
            cx,
        );
    });
    pump(vcx);
}

/// Whether the window's thread pane is open on `root` (the aside drawn by the threads area of this window).
fn pane_open_on(
    app: &Entity<AppView>,
    vcx: &mut VisualTestContext,
    channel: ChannelId,
    root: MessageId,
) -> bool {
    let shell = shell_of(app, vcx);
    let ctx = shell.read_with(vcx, |s, _| s.slot_cx());
    let drawn = vcx.update(|window, cx| {
        dilla_desktop::screens::threads::is_open(&ctx, window.window_handle().window_id(), cx)
    });
    drawn && ctx.state.threads.open == Some(OpenThread { channel, root })
}

/// What the open thread's pane lists: its root's body, then its replies' bodies.
fn pane_bodies(client: &Client, root: MessageId) -> (Option<String>, Vec<String>) {
    let s = client.state().borrow().clone();
    s.threads
        .threads
        .get(&root)
        .map_or((None, Vec::new()), |d| {
            (
                d.root.as_ref().map(|r| r.body.clone()),
                d.replies.iter().map(|r| r.body.clone()).collect(),
            )
        })
}

/// threads.spec.ts tests 4 and 5's common part: Ada's window on #general; Ada posts the plan, Björn answers it in its
/// thread with the needle, posts a decoy and answers that in its own thread. Both chips show. Answers the window, the
/// channel, the plan's id, the needle and the needle reply's id.
struct ThreadScene {
    ada: Rc<Client>,
    bjorn: Client,
    general: ChannelId,
    plan: MessageId,
    plan_body: String,
    needle: String,
    reply: MessageId,
}

fn thread_scene<'a>(
    w: &World,
    cx: &'a mut TestAppContext,
    tag: &str,
) -> (ThreadScene, Entity<AppView>, &'a mut VisualTestContext) {
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    w.open(&ada, general);
    w.open(&bjorn, general);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);

    let plan_body = format!("plan {tag}");
    let plan = w.send(&ada, general, &plan_body);
    w.stored(&bjorn, general, &plan_body);
    let needle = format!("quokka{tag}");
    let reply_body = format!("{needle} in a thread");
    let reply =
        w.rt.block_on(
            bjorn
                .threads()
                .send_in_thread(general, plan, reply_body.clone()),
        )
        .unwrap()
        .expect("the reply is queued");
    let decoy = w.send(&bjorn, general, &format!("decoy {tag}"));
    w.rt.block_on(
        bjorn
            .threads()
            .send_in_thread(general, decoy, format!("decoyreply {tag}")),
    )
    .unwrap()
    .expect("the decoy's reply is queued");
    // Both chips show on Ada's side: one reply under the plan and one under the decoy.
    until(vcx, "both thread chips", |_| {
        let s = ada.state().borrow().clone();
        [plan, decoy].iter().all(|root| {
            s.threads
                .summary(general, *root)
                .is_some_and(|x| x.count == 1)
        })
    });
    // The reply is not a row of the channel.
    assert!(item(&ada.state().borrow(), general, &reply_body).is_none());
    assert!(
        !pane_open_on(&app, vcx, general, plan),
        "no pane before the hit"
    );
    (
        ThreadScene {
            ada,
            bjorn,
            general,
            plan,
            plan_body,
            needle,
            reply,
        },
        app,
        vcx,
    )
}

/// The pane is open on the plan's thread, lists the plan and the needle's reply, and nothing of the decoy.
fn assert_plan_thread_open(
    scene: &ThreadScene,
    app: &Entity<AppView>,
    vcx: &mut VisualTestContext,
) {
    until(vcx, "the plan's thread in the pane", |vcx| {
        pane_open_on(app, vcx, scene.general, scene.plan)
            && pane_bodies(&scene.ada, scene.plan)
                .1
                .iter()
                .any(|b| b.contains(&scene.needle))
    });
    let (root, replies) = pane_bodies(&scene.ada, scene.plan);
    assert_eq!(
        root.as_deref(),
        Some(scene.plan_body.as_str()),
        "the pane shows the root"
    );
    assert!(
        replies.iter().all(|b| !b.contains("decoy")) && root.is_some_and(|r| !r.contains("decoy")),
        "nothing of the decoy: {replies:?}"
    );
}

/// e2e/web/threads.spec.ts, "a thread opens from a search hit": the reply is not a row of the channel, so its hit cannot
/// focus it there; choosing it in the palette (Ctrl+K, the needle typed, Enter) opens its thread in the aside, with the
/// root and the reply and nothing of the decoy thread.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn thread_opens_from_search_hit(cx: &mut TestAppContext) {
    let w = world("t28-search-thread", 1);
    let (scene, app, vcx) = thread_scene(&w, cx, "s1");
    vcx.simulate_keystrokes("ctrl-k");
    until(vcx, "the palette", |vcx| {
        vcx.update(|window, cx| {
            dilla_desktop::screens::search::inspect(window, cx).is_some_and(|p| p.open)
        })
    });
    vcx.simulate_input(&scene.needle);
    let needle = scene.needle.clone();
    let mut at = None;
    until(vcx, "the needle's hit", |vcx| {
        let rows = vcx.update(|window, cx| {
            dilla_desktop::screens::search::inspect(window, cx)
                .map(|p| p.rows)
                .unwrap_or_default()
        });
        at = rows.iter().position(|(label, sub)| {
            label.contains(&needle) || sub.as_ref().is_some_and(|s| s.contains(&needle))
        });
        at.is_some()
    });
    for _ in 0..at.unwrap() {
        vcx.simulate_keystrokes("down");
    }
    // The row Enter chooses (the palette's active result) and the hit behind it.
    let chosen = vcx
        .update(|window, cx| dilla_desktop::screens::search::inspect(window, cx))
        .and_then(|p| p.active)
        .expect("an active result");
    let hit = scene
        .ada
        .state()
        .borrow()
        .search
        .hits
        .iter()
        .find(|h| format!("msg:{}", h.id()) == chosen)
        .cloned()
        .unwrap_or_else(|| panic!("the active row {chosen} is a message hit"));
    vcx.simulate_keystrokes("enter");
    assert_plan_thread_open(&scene, &app, vcx);
    // The hit chosen is the needle reply itself: it names the plan's thread, and the reply the opened pane holds (by
    // its id) is the message at the hit's place (channel and seq).
    assert_eq!(
        hit.thread_root,
        Some(scene.plan),
        "the hit is a reply in the plan's thread"
    );
    let opened = scene
        .ada
        .state()
        .borrow()
        .threads
        .threads
        .get(&scene.plan)
        .and_then(|d| {
            d.replies
                .iter()
                .find(|r| r.msg_id == Some(scene.reply))
                .cloned()
        })
        .expect("the pane holds the needle reply");
    assert!(opened.body.contains(&scene.needle));
    assert_eq!(
        (hit.channel, Some(hit.seq)),
        (scene.general, opened.seq),
        "the chosen hit is that reply"
    );
    drop(app);
    scene.bjorn.stop();
}

/// Ada's window on #general of her server, which has a second channel, #random; one message in each holds `word`.
fn two_channels_with<'a>(
    w: &World,
    cx: &'a mut TestAppContext,
    word: &str,
) -> (
    Rc<Client>,
    Client,
    ChannelId,
    Entity<AppView>,
    &'a mut VisualTestContext,
) {
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    let random =
        w.rt.block_on(ada.onboarding().create_channel(
            CommunityId(w.community),
            dilla_client::features::signup::NewChannelKind::Text,
            "random",
            None,
            &[],
        ))
        .expect("Ada makes #random");
    w.wait(&bjorn, "#random in Björn's list", |s| {
        s.channel(random).is_some()
    });
    for (channel, name) in [(general, "general"), (random, "random")] {
        w.open(&ada, channel);
        w.open(&bjorn, channel);
        let body = format!("{word} in {name}");
        w.send(&bjorn, channel, &body);
        w.stored(&ada, channel, &body);
    }
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);
    (ada, bjorn, random, app, vcx)
}

/// What the palette lists and says: the rows' labels and the status line.
fn palette_says(vcx: &mut VisualTestContext) -> (Vec<String>, String) {
    vcx.update(|window, cx| {
        dilla_desktop::screens::search::inspect(window, cx).map_or_else(Default::default, |p| {
            (
                p.rows.into_iter().map(|(label, _)| label).collect(),
                p.status,
            )
        })
    })
}

/// Text a command gives the palette (`/search word`) is searched for as typed text is: its hits come with no key press.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_search_command_finds_its_word(cx: &mut TestAppContext) {
    let w = world("t3-search-command", 0);
    let (_ada, bjorn, _, app, vcx) = two_channels_with(&w, cx, "quokka");
    vcx.update(|window, cx| {
        let id = window.window_handle().window_id();
        dilla_desktop::screens::search::request_open_with(id, "quokka".into(), cx);
    });
    until(vcx, "the hits", |vcx| palette_says(vcx).0.len() == 2);
    let (mut rows, status) = palette_says(vcx);
    rows.sort();
    assert_eq!(rows, ["quokka in general", "quokka in random"]);
    assert_eq!(status, "");
    drop(app);
    bjorn.stop();
}

/// Ctrl+F (Cmd+F on macOS) on a real client searches the open channel alone.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_channel_chord_finds_only_the_open_channels_messages(cx: &mut TestAppContext) {
    let w = world("t3-search-chord", 0);
    let (_ada, bjorn, _, app, vcx) = two_channels_with(&w, cx, "quokka");
    vcx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    until(vcx, "the palette", |vcx| {
        vcx.update(|window, cx| {
            dilla_desktop::screens::search::inspect(window, cx).is_some_and(|p| p.open)
        })
    });
    vcx.simulate_input("quokka");
    until(vcx, "the hit", |vcx| !palette_says(vcx).0.is_empty());
    assert_eq!(palette_says(vcx).0, ["quokka in general"]);
    drop(app);
    bjorn.stop();
}

/// A token follows the channel list while it stands in the palette, with no key press: a channel that takes the name is
/// searched, and once it loses the name the palette says there is none.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_typed_token_follows_the_channel_list(cx: &mut TestAppContext) {
    let w = world("t3-search-rename", 0);
    let (ada, bjorn, random, app, vcx) = two_channels_with(&w, cx, "quokka");
    vcx.simulate_keystrokes("ctrl-k");
    pump(vcx);
    vcx.simulate_input("in:#harbour quokka");
    let none = (Vec::new(), "No channel named #harbour".to_owned());
    until(vcx, "the no-channel row", |vcx| palette_says(vcx) == none);
    let rename = |name: &str| {
        let parent = dilla_client::features::server_admin::Parent::Keep;
        let admin = ada.server_admin();
        let renamed = admin.update_channel(random, Some(name), None, parent, None);
        w.rt.block_on(renamed.wait()).expect("renamed");
    };
    rename("harbour");
    until(vcx, "the renamed channel's hit", |vcx| {
        palette_says(vcx).0 == ["quokka in random"]
    });
    rename("random");
    until(vcx, "the no-channel row again", |vcx| {
        palette_says(vcx) == none
    });
    drop(app);
    bjorn.stop();
}

/// Ruling R16: opening a mention in the inbox marks its channel read, as opening the channel does, and nothing else. Ada
/// sits on the inbox (nothing shown, so nothing reads itself), Björn mentions her in #random (not the server's first
/// channel) and writes in #general; the click leaves #random with no unread mention and the rail's `@` count at none, and
/// #general, which the click never opened, still unread.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_clicked_mention_leaves_its_channel_read(cx: &mut TestAppContext) {
    let w = world("t13-mention-read", 1);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    let community = CommunityId(w.community);
    let random =
        w.rt.block_on(bjorn.onboarding().create_channel(
            community,
            dilla_client::features::signup::NewChannelKind::Text,
            "random",
            None,
            &[],
        ))
        .expect("Björn makes #random");
    w.wait(&ada, "#random in Ada's list", |s| {
        s.channel(random).is_some()
    });
    for c in [general, random] {
        w.open(&ada, c);
        w.open(&bjorn, c);
    }
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    let shell = shell_of(&app, vcx);
    shell.update(vcx, |s, cx| s.navigate(Route::Activity, cx));
    pump(vcx);
    let me = ada
        .state()
        .borrow()
        .account
        .user_id
        .expect("signed in")
        .hex();
    w.send(&bjorn, general, "anyone for lunch?");
    w.send(&bjorn, random, &format!("<@{me}> are you there?"));
    until(vcx, "the unread mention and message", |_| {
        let s = ada.state().borrow().clone();
        dilla_client::state::mention_total(&s) == 1
            && s.unread.get(&general).is_some_and(|b| b.unread > 0)
    });
    // The inbox reads afresh when it is opened: open it again now that the mention is there.
    shell.update(vcx, |s, cx| s.navigate(Route::Activity, cx));
    until(vcx, "the inbox row", |_| {
        ada.state().borrow().mentions.rows.len() == 1
    });
    let row = ada.state().borrow().mentions.rows[0].clone();
    assert!(row.unread && row.channel == random);
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx);
        shell.update(cx, |s, cx| s.open_mention(&row, ui, cx));
    });
    until(vcx, "#random read", |_| {
        let s = ada.state().borrow().clone();
        dilla_client::state::mention_total(&s) == 0
            && s.unread.get(&random).is_none_or(|b| b.mentions == 0)
    });
    for _ in 0..20 {
        pump(vcx);
    }
    assert!(
        ada.state()
            .borrow()
            .unread
            .get(&general)
            .is_some_and(|b| b.unread > 0),
        "the click opened #random only: the server's first channel stays unread"
    );
    drop(app);
    bjorn.stop();
}

/// alpha.32 Task 4: a `<#id>` in a message is a `#name` pill, and a real click on its drawn press area opens that channel
/// through the shell, as its row in the list does. Björn links #random in #general; Ada, in #general, clicks the pill.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_clicked_channel_pill_opens_the_channel(cx: &mut TestAppContext) {
    let w = world("t4-channel-pill", 1);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    let community = CommunityId(w.community);
    let random =
        w.rt.block_on(bjorn.onboarding().create_channel(
            community,
            dilla_client::features::signup::NewChannelKind::Text,
            "random",
            None,
            &[],
        ))
        .expect("Björn makes #random");
    w.wait(&ada, "#random in Ada's list", |s| {
        s.channel(random).is_some()
    });
    w.open(&ada, general);
    w.open(&bjorn, general);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);
    let body = format!("over in <#{}>", random.hex());
    w.send(&bjorn, general, &body);
    until(vcx, "the message in Ada's #general", |_| {
        item(&ada.state().borrow(), general, &body).is_some()
    });
    let key = item(&ada.state().borrow(), general, &body)
        .expect("the message")
        .key
        .clone();
    let pill: &'static str = Box::leak(format!("message-link-{key}-0-0").into_boxed_str());
    let mut at = None;
    until(vcx, "the pill's press area", |vcx| {
        at = vcx.debug_bounds(pill);
        at.is_some()
    });
    let shell = shell_of(&app, vcx);
    let showing = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, _| match s.route() {
            Route::Channel { channel, .. } => *channel,
            _ => None,
        })
    };
    assert_eq!(showing(vcx), Some(general));
    vcx.simulate_click(at.expect("drawn").center(), gpui::Modifiers::none());
    until(vcx, "#random open", |vcx| showing(vcx) == Some(random));
    drop(app);
    bjorn.stop();
}

/// gpui13 Task 5: opening a DM through the shell's route reads it, and keeps reading what arrives while it is open; a
/// route that shows no conversation (the DM list, or a DM after a server channel) focuses none, so a message in the
/// channel left counts as unread. Ada's shell is driven by `navigate`; Björn writes from a headless client.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn opening_a_dm_reads_it_and_a_list_focuses_none(cx: &mut TestAppContext) {
    use dilla_client::state::UserId;
    let w = world("t5-dm-read", 1);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    w.open(&ada, general);
    w.open(&bjorn, general);
    ada.dms().start();
    bjorn.dms().start();
    let dm =
        w.rt.block_on(bjorn.dms().open_dm(UserId(w.ada.user_id)))
            .unwrap()
            .expect("the DM opens");
    w.rt.block_on(bjorn.dms().open(dm))
        .unwrap()
        .expect("Björn registers the DM's group");
    w.wait(&ada, "Ada joins the DM", |s| {
        s.dms
            .get(dm)
            .is_some_and(|d| d.group == dilla_client::state::ChannelGroupState::Active)
    });
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    let shell = shell_of(&app, vcx);
    let dm_send = |body: &str| {
        w.rt.block_on(bjorn.dms().send_text(dm, body.to_owned()))
            .unwrap()
            .expect("queued");
    };
    let unread = |c: ChannelId| ada.state().borrow().unread_of(c);
    let holds = |c: ChannelId, body: &str| {
        ada.state()
            .borrow()
            .timelines
            .get(&c)
            .is_some_and(|t| t.items.iter().any(|i| i.body == body))
    };

    // Ada reads #general, then goes to a DM that holds one unread message.
    go_to(&app, vcx, w.community, general);
    dm_send("one");
    until(vcx, "the DM's unread", |_| unread(dm) == 1);
    shell.update(vcx, |s, cx| s.navigate(Route::Dm(dm), cx));
    until(vcx, "the DM read", |_| {
        unread(dm) == 0
            && dilla_client::features::dms::home_counts(&ada.state().borrow()).unread == 0
    });
    // The DM is open: its next message is read as it lands (read in the same state that holds it).
    dm_send("two");
    until(vcx, "the DM's second message read", |_| {
        holds(dm, "two") && unread(dm) == 0
    });
    // #general is not open: two messages count two (a focus left on it would have read them).
    w.send(&bjorn, general, "left behind 1");
    w.send(&bjorn, general, "left behind 2");
    until(vcx, "#general unread", |_| unread(general) == 2);
    // The DM list shows no conversation: two messages in the DM left count two.
    shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
    pump(vcx);
    dm_send("three");
    dm_send("four");
    until(vcx, "the DM's unread on the list", |_| unread(dm) == 2);
    // A server channel, then the list: the channel left counts what comes in.
    go_to(&app, vcx, w.community, general);
    until(vcx, "#general read", |_| unread(general) == 0);
    shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
    pump(vcx);
    w.send(&bjorn, general, "after the list 1");
    w.send(&bjorn, general, "after the list 2");
    until(vcx, "#general unread after the list", |_| {
        unread(general) == 2
    });
    drop(app);
    bjorn.stop();
}

/// "PM's dont light up the PM tab": a DM from a second account lights the rail's DMs tile with a count (`rail-badge-home`),
/// also while Home is the open screen; opening the DM reads it and the badge goes. It reads the drawn badge through the
/// automation probes, so it builds only with the `automation` feature (the desktop-gpui CI step runs this file with it).
#[cfg(feature = "automation")]
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn an_unread_dm_lights_the_dms_tile_and_reading_it_clears_it(cx: &mut TestAppContext) {
    use dilla_client::state::UserId;
    let w = world("t19-dm-tile", 1);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    w.open(&ada, general);
    w.open(&bjorn, general);
    ada.dms().start();
    bjorn.dms().start();
    let dm =
        w.rt.block_on(bjorn.dms().open_dm(UserId(w.ada.user_id)))
            .unwrap()
            .expect("the DM opens");
    w.rt.block_on(bjorn.dms().open(dm))
        .unwrap()
        .expect("Björn registers the DM's group");
    w.wait(&ada, "Ada joins the DM", |s| {
        s.dms
            .get(dm)
            .is_some_and(|d| d.group == dilla_client::state::ChannelGroupState::Active)
    });
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    let shell = shell_of(&app, vcx);
    // Every line of text reports its box (the parity tests' probes), so the badge's text can be read.
    gpui::set_paint_probe(gpui::PaintProbe {
        text: Some(dilla_desktop::automation::gpui_text_probe),
        opaque_quad: Some(dilla_desktop::automation::gpui_quad_probe),
    });
    dilla_desktop_ui::text::set_hooks(dilla_desktop_ui::text::Hooks {
        report: Some(dilla_desktop::automation::text_probe),
        ..Default::default()
    });
    // Home is the open screen when the message lands: the tile still lights.
    shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
    pump(vcx);
    assert!(vcx.debug_bounds("rail-badge-home").is_none());
    w.rt.block_on(bjorn.dms().send_text(dm, "psst".to_owned()))
        .unwrap()
        .expect("queued");
    until(vcx, "the DM's unread", |_| {
        ada.state().borrow().unread_of(dm) == 1
    });
    until(vcx, "the DMs tile's badge", |vcx| {
        vcx.debug_bounds("rail-badge-home").is_some()
    });
    // The badge draws the count, and the tile's name (what a screen reader says) is `home.tileLabel` with both numbers.
    let badge = vcx.debug_bounds("rail-badge-home").unwrap();
    let window_id = vcx.update(|window, _| window.window_handle().window_id());
    for _ in 0..20 {
        vcx.executor().advance_clock(Duration::from_millis(50));
        pump(vcx);
    }
    // The badge's wrapper is the tile's corner anchor (no height of its own): its text sits at the tile's bottom right.
    let drawn: Vec<String> = dilla_desktop::automation::text_lines(window_id)
        .into_iter()
        .filter(|l| {
            let c = l.bounds.center();
            // Rows with no string are the text mask's boxes.
            !l.text.is_empty()
                && c.x >= badge.left()
                && c.x <= badge.right() + gpui::px(8.)
                && (c.y - badge.top()).abs() < gpui::px(14.)
        })
        .map(|l| l.text)
        .collect();
    assert_eq!(drawn, ["1"], "the badge draws one unread message");
    let (unread, mentions) = {
        let state = ada.state();
        let state = state.borrow();
        let b = state.unread.get(&dm).copied().unwrap_or_default();
        (b.unread, b.mentions)
    };
    assert_eq!(
        (unread, mentions),
        (1, 0),
        "what the core counts for the DM"
    );
    let name = format!("direct messages, unread {unread}, mentions {mentions}");
    vcx.update(|window, _| window.activate_a11y_for_test());
    pump(vcx);
    let names: Vec<String> = vcx
        .update(|window, _| window.a11y_tree_update())
        .expect("a frame with accessibility on")
        .nodes
        .iter()
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    assert!(
        names.contains(&name),
        "the DMs tile is named {name:?}: {names:?}"
    );
    shell.update(vcx, |s, cx| s.navigate(Route::Dm(dm), cx));
    until(vcx, "the DM read and the badge gone", |vcx| {
        ada.state().borrow().unread_of(dm) == 0 && vcx.debug_bounds("rail-badge-home").is_none()
    });
    drop(app);
    bjorn.stop();
}

/// e2e/web/threads.spec.ts, "a thread opens from the pin of a reply": Björn (the server's owner, who may pin) pins the
/// reply; the pins dialog lists it, and its Jump closes the dialog and opens the reply's thread in the aside.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn thread_opens_from_pin_of_reply(cx: &mut TestAppContext) {
    let w = world("t28-pin-thread", 1);
    let (scene, app, vcx) = thread_scene(&w, cx, "p1");
    w.rt.block_on(scene.bjorn.messages().pin(scene.general, scene.reply, true))
        .unwrap()
        .expect("the pin is queued");
    let general = scene.general;
    let client = scene.ada.clone();
    vcx.update(|window, cx| {
        dilla_desktop::screens::messages::open_pins(general, Some(&client), window, cx);
    });
    let needle = scene.needle.clone();
    let lists_reply = |s: &AppState| {
        s.messages.pins.get(&general).is_some_and(|p| {
            p.iter()
                .any(|pin| pin.msg_id == scene.reply && pin.excerpt.contains(&needle))
        })
    };
    until(vcx, "the pins dialog lists the reply", |vcx| {
        // What the dialog draws, and what its Jump reads: the state the window last drew with. The client's own state
        // runs ahead of it (it is published from the client's runtime, and the window takes it on its next turn), so a
        // pin seen there may not be the dialog's yet; jumping then finds no pin and no row, and says "not loaded".
        let (open, listed) = vcx.update(|window, cx| {
            dilla_desktop::screens::messages::ui::handle(window, cx).map_or((false, false), |ui| {
                let ui = ui.read(cx);
                (
                    ui.pins == Some(general),
                    ui.ctx.as_ref().is_some_and(|ctx| lists_reply(&ctx.state)),
                )
            })
        });
        // The dialog reloads its list as it opens; a pin made since is read again.
        if open && !lists_reply(&scene.ada.state().borrow()) {
            let reload = scene.ada.messages().load_pins(general);
            drop(reload);
        }
        open && listed
    });
    let reply = scene.reply;
    vcx.update(|window, cx| {
        dilla_desktop::screens::messages::dialogs::jump_from_pins(general, reply, window, cx)
    });
    pump(vcx);
    let closed = vcx.update(|window, cx| {
        dilla_desktop::screens::messages::ui::handle(window, cx)
            .is_none_or(|ui| ui.read(cx).pins.is_none())
    });
    assert!(closed, "the jump closes the dialog");
    assert_plan_thread_open(&scene, &app, vcx);
    drop(app);
    scene.bjorn.stop();
}

/// The item of `msg` in `channel`, as `client` holds it.
fn by_id(client: &Client, channel: ChannelId, msg: MessageId) -> Option<TimelineItem> {
    client
        .state()
        .borrow()
        .timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.msg_id == Some(msg))
        .cloned()
}

/// Waits (pumping the window) until `client`'s item of `msg` satisfies `pred`; answers it.
fn until_item(
    vcx: &mut VisualTestContext,
    client: &Client,
    channel: ChannelId,
    msg: MessageId,
    what: &str,
    pred: impl Fn(&TimelineItem) -> bool,
) -> TimelineItem {
    let mut found = None;
    until(vcx, what, |_| {
        found = by_id(client, channel, msg).filter(|i| pred(i));
        found.is_some()
    });
    found.unwrap()
}

/// Runs the toolbar's (or the context menu's) action `id` on `item`, as its button does in this window.
fn run_action(app: &Entity<AppView>, vcx: &mut VisualTestContext, item: &TimelineItem, id: &str) {
    let ctx = shell_of(app, vcx).read_with(vcx, |s, _| s.slot_cx());
    let action = dilla_desktop::slots::message_actions(item, &ctx)
        .into_iter()
        .find(|a| a.id.as_ref() == id)
        .unwrap_or_else(|| panic!("no {id} action on {:?}", item.body));
    vcx.update(|window, cx| (action.run)(&ctx, window, cx));
    pump(vcx);
}

/// The composer's field, and whether it has the keyboard.
fn composer_focused(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> bool {
    let shell = shell_of(app, vcx);
    vcx.update(|window, cx| shell.read(cx).composer_focus(cx).is_focused(window))
}

/// A click into the composer's field: it takes the keyboard.
fn click_composer(app: &Entity<AppView>, vcx: &mut VisualTestContext) {
    let shell = shell_of(app, vcx);
    vcx.update(|window, cx| {
        let handle = shell.read(cx).composer_focus(cx);
        window.focus(&handle, cx);
    });
    pump(vcx);
}

fn message_ui<R>(
    vcx: &mut VisualTestContext,
    f: impl FnOnce(&dilla_desktop::screens::messages::ui::MessageUi) -> R,
) -> R {
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx).expect("the log drew");
        f(ui.read(cx))
    })
}

/// e2e/web/conversation.spec.ts, "edit, reply, react, pin and delete between the browser and the peer", as one flow in the
/// window (Ada) with Björn's client as the peer. Ada owns the server here, so she may pin (the web's grant of the pin right
/// to @everyone is the roles area's, held by its own tests). The narrow-width toolbar and the accessibility scans are the
/// browser's.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn edit_reply_react_pin_delete_one_flow(cx: &mut TestAppContext) {
    use dilla_desktop::screens::messages::dialogs;
    let w = world("t28-one-flow", 0);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bjorn);
    w.open(&ada, general);
    w.open(&bjorn, general);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);
    let ada_user = dilla_client::state::UserId(w.ada.user_id);

    // Ada types in the composer and sends with Enter.
    let original = "original words";
    click_composer(&app, vcx);
    vcx.simulate_input(original);
    vcx.simulate_keystrokes("enter");
    let mine = w.stored(&bjorn, general, original);
    assert_eq!(
        by_id(&bjorn, general, mine).unwrap().sender_user,
        Some(ada_user)
    );

    // Edit in place from the empty composer: ArrowUp opens the editor on her last message, Enter saves.
    until_item(vcx, &ada, general, mine, "her message stored", |i| {
        i.seq.is_some()
    });
    vcx.simulate_keystrokes("up");
    pump(vcx);
    assert!(
        message_ui(vcx, |ui| !ui.editing.is_empty()),
        "ArrowUp opens the editor"
    );
    vcx.simulate_keystrokes("ctrl-a");
    let edited = "edited words";
    vcx.simulate_input(edited);
    vcx.simulate_keystrokes("enter");
    until_item(vcx, &ada, general, mine, "the edit in the window", |i| {
        i.edited && i.body == edited
    });
    w.wait(&bjorn, "the edit at the peer", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.msg_id == Some(mine) && i.edited && i.body == edited)
        })
    });

    // The peer's message and its own edit.
    let theirs = w.send(&bjorn, general, "from the peer");
    until_item(vcx, &ada, general, theirs, "the peer's message", |i| {
        i.seq.is_some()
    });
    w.rt.block_on(
        bjorn
            .messages()
            .edit(general, theirs, "the peer edited".into()),
    )
    .unwrap()
    .expect("the peer's edit");
    let target = until_item(vcx, &ada, general, theirs, "the peer's edit", |i| {
        i.edited && i.body == "the peer edited"
    });

    // A reply: the toolbar's Reply aims the composer at the peer's message; the answer carries its reference. The
    // keyboard is first moved off the composer (to the shell's root, as a click on the toolbar leaves it), so the
    // focus assertion below holds only if Reply itself puts the keyboard back in the composer.
    let shell = shell_of(&app, vcx);
    vcx.update(|window, cx| {
        let root = gpui::Focusable::focus_handle(shell.read(cx), cx);
        window.focus(&root, cx);
    });
    pump(vcx);
    assert!(
        !composer_focused(&app, vcx),
        "the keyboard is off the composer before Reply"
    );
    run_action(&app, vcx, &target, "reply");
    let replying = ada.state().borrow().threads.replying.clone();
    assert_eq!(replying.map(|r| r.msg_id), Some(theirs), "the reply bar");
    assert!(
        composer_focused(&app, vcx),
        "Reply puts the keyboard in the composer"
    );
    vcx.simulate_input("my answer");
    vcx.simulate_keystrokes("enter");
    let answer = w.stored(&bjorn, general, "my answer");
    let at_peer = by_id(&bjorn, general, answer).unwrap();
    assert_eq!(at_peer.reply.as_ref().map(|r| r.msg_id), Some(theirs));
    let shown = until_item(vcx, &ada, general, answer, "the answer stored", |i| {
        i.seq.is_some()
    });
    let line = shown.reply.expect("the reply line");
    assert!(line.excerpt.contains("the peer edited"), "{line:?}");
    assert!(
        ada.state().borrow().threads.replying.is_none(),
        "the reply bar went with the send"
    );

    // Reactions are per user: the peer's 👍, then Ada's click on the chip makes it two, hers.
    w.rt.block_on(bjorn.reactions().react(general, theirs, "👍", true))
        .unwrap()
        .expect("the peer reacts");
    let item = until_item(vcx, &ada, general, theirs, "the peer's reaction", |i| {
        i.reactions
            .iter()
            .any(|r| r.emoji == "👍" && r.count == 1 && !r.mine)
    });
    let ctx = shell_of(&app, vcx).read_with(vcx, |s, _| s.slot_cx());
    dilla_desktop::screens::reactions::picker::toggle(&ctx, &item.key, "👍");
    until_item(vcx, &ada, general, theirs, "Ada's reaction", |i| {
        i.reactions
            .iter()
            .any(|r| r.emoji == "👍" && r.count == 2 && r.mine)
    });
    w.wait(&bjorn, "Ada's reaction at the peer", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items.iter().any(|i| {
                i.msg_id == Some(theirs)
                    && i.reactions.iter().any(|r| r.emoji == "👍" && r.count == 2)
            })
        })
    });

    // A pin, listed with who pinned it; the dialog's Jump closes it and flashes the row.
    let item = by_id(&ada, general, theirs).unwrap();
    run_action(&app, vcx, &item, "pin");
    let pinned = until_item(vcx, &ada, general, theirs, "the row pinned", |i| i.pinned);
    w.wait(&bjorn, "the pin at the peer", |s| {
        s.timelines
            .get(&general)
            .is_some_and(|t| t.items.iter().any(|i| i.msg_id == Some(theirs) && i.pinned))
    });
    let client = ada.clone();
    vcx.update(|window, cx| {
        dilla_desktop::screens::messages::open_pins(general, Some(&client), window, cx)
    });
    until(vcx, "the pin listed by Ada", |_| {
        ada.state()
            .borrow()
            .messages
            .pins
            .get(&general)
            .is_some_and(|p| {
                p.iter().any(|pin| {
                    pin.msg_id == theirs
                        && pin.pinned_by == ada_user
                        && pin.excerpt.contains("the peer edited")
                })
            })
    });
    vcx.update(|window, cx| dialogs::jump_from_pins(general, theirs, window, cx));
    pump(vcx);
    assert!(
        message_ui(vcx, |ui| ui.pins.is_none()),
        "the jump closes the dialog"
    );
    assert!(
        message_ui(vcx, |ui| ui.flashing(&pinned.key)),
        "the jump flashes the row"
    );

    // Unpin from the dialog: the row loses the pin, the peer sees it, the dialog stays.
    vcx.update(|window, cx| {
        dilla_desktop::screens::messages::open_pins(general, Some(&client), window, cx)
    });
    pump(vcx);
    vcx.update(|window, cx| dialogs::unpin_from_pins(general, theirs, window, cx));
    until_item(vcx, &ada, general, theirs, "the row unpinned", |i| {
        !i.pinned
    });
    until(vcx, "the dialog's list without the pin", |_| {
        let state = ada.state();
        let state = state.borrow();
        let pins = state.messages.pins.get(&general);
        pins.is_some_and(|p| p.iter().all(|pin| pin.msg_id != theirs))
    });
    w.wait(&bjorn, "the unpin at the peer", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.msg_id == Some(theirs) && !i.pinned)
        })
    });
    assert!(
        message_ui(vcx, |ui| ui.pins == Some(general)),
        "the dialog stays open"
    );

    // The pins dialog is closed (its close button's call), as a person must before reaching a message's toolbar.
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx).expect("the log drew");
        ui.update(cx, |ui, cx| ui.close_pins(cx));
    });
    pump(vcx);
    assert!(message_ui(vcx, |ui| ui.pins.is_none()), "the pins closed");

    // Delete for everyone, only through the dialog.
    let own = by_id(&ada, general, mine).unwrap();
    run_action(&app, vcx, &own, "delete");
    assert!(
        message_ui(vcx, |ui| ui.deleting.is_some()),
        "the delete asks first"
    );
    assert_eq!(
        by_id(&ada, general, mine).unwrap().state,
        TimelineItemState::Ok
    );
    // A real click on the drawn dialog's Delete, at its painted bounds (the button's wiring, not only the function).
    pump(vcx);
    let delete = vcx
        .debug_bounds("message-delete-confirm")
        .expect("the delete dialog's Delete is drawn");
    vcx.simulate_click(delete.center(), gpui::Modifiers::none());
    until_item(vcx, &ada, general, mine, "her message deleted", |i| {
        i.state == TimelineItemState::Deleted && !i.body.contains("edited")
    });
    // The row changes when the delete's echo is applied; the dialog closes a moment later, when the request returns.
    until(vcx, "the dialog closed", |vcx| {
        message_ui(vcx, |ui| ui.deleting.is_none())
    });
    w.wait(&bjorn, "the delete at the peer", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.msg_id == Some(mine) && i.state == TimelineItemState::Deleted)
        })
    });

    // The peer deletes its own message: Ada shows it deleted, without its text.
    w.rt.block_on(bjorn.messages().delete(general, theirs))
        .unwrap()
        .expect("the peer deletes");
    until_item(vcx, &ada, general, theirs, "the peer's delete", |i| {
        i.state == TimelineItemState::Deleted && !i.body.contains("the peer edited")
    });
    drop(app);
    bjorn.stop();
}

/// Desktop polish 1, task 1 (failures say so): the delete dialog's Delete is sent once however often it is pressed, the
/// dialog stays open with its confirm busy until the instance answers, and a refusal is the command error toast of this
/// window (then the dialog closes), not silence. Ada's own message is deleted from her other device after the dialog
/// asked, so the instance refuses the second delete.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn delete_confirm_sends_once_and_toasts_a_refusal(cx: &mut TestAppContext) {
    use dilla_desktop::screens::messages::{actions::failure_code, dialogs};
    let mut w = world("polish1-delete", 0);
    let ada = Rc::new(w.start(&w.ada));
    let general = w.general(&ada);
    w.open(&ada, general);
    let root = scratch_root("polish1-delete-b");
    let (cfg, kc) = ada_signs_in(&mut w, &root);
    let b = start_device(&w, &cfg, &kc);
    w.wait(&b, "B ready", |s| s.account.user_id.is_some());
    w.general(&b);
    w.open(&b, general);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);

    let mine = w.send(&ada, general, "to be deleted twice");
    let item = until_item(vcx, &ada, general, mine, "stored", |i| i.seq.is_some());
    w.wait(&b, "B holds it", |s| {
        s.timelines.get(&general).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.msg_id == Some(mine) && i.seq.is_some())
        })
    });
    run_action(&app, vcx, &item, "delete");
    assert!(message_ui(vcx, |ui| ui.deleting.is_some()), "asks first");
    // Her other device deletes it while the dialog is open.
    w.rt.block_on(b.messages().delete(general, mine))
        .unwrap()
        .expect("B deletes");
    until_item(vcx, &ada, general, mine, "deleted on A", |i| {
        i.state == TimelineItemState::Deleted
    });
    let want =
        w.rt.block_on(ada.messages().delete(general, mine))
            .map_err(|_| ());
    let code = failure_code(&want).expect("the instance refuses a second delete");

    // Two presses of Delete before the answer: one request, the dialog stays with its confirm busy. Each request the
    // instance refuses is one toast, so the toasts counted afterwards are the requests sent.
    let toasts_before = vcx.update(|_, cx| dilla_desktop_ui::components::toast::shown_count(cx));
    vcx.update(|window, cx| {
        dialogs::confirm_delete(window, cx);
        dialogs::confirm_delete(window, cx);
    });
    assert!(
        message_ui(vcx, |ui| ui.deleting.is_some() && ui.deleting_busy),
        "the dialog stays, its confirm busy, until the answer"
    );
    until(vcx, "the dialog closed", |vcx| {
        message_ui(vcx, |ui| ui.deleting.is_none())
    });
    assert!(!message_ui(vcx, |ui| ui.deleting_busy));
    // A request sent after both presses and answered: a second delete sent by the second press would have been answered
    // (and toasted) by now, in order on the same connection.
    let _ = w.rt.block_on(ada.messages().delete(general, mine));
    pump(vcx);
    let toasts_after = vcx.update(|_, cx| dilla_desktop_ui::components::toast::shown_count(cx));
    assert_eq!(
        toasts_after - toasts_before,
        1,
        "two presses of Delete send one request, so the refusal is toasted once"
    );
    let id = vcx.update(|window, _| window.window_handle().window_id());
    let toast = vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx));
    assert_eq!(
        toast.as_deref(),
        Some(dilla_desktop::strings::tf("shell.banner.commandError", &[("code", &code)]).as_str()),
        "the refusal is the toast of this window"
    );
    drop(app);
    b.stop();
}

// ---- a busy dialog whose request cannot be sent ----

/// The copy of a request that could not be sent (`shell.banner.unreachable`).
const UNREACHABLE: &str = "Couldn\u{2019}t reach the server. Try again.";

/// Pumps the window until `pred` holds, failing when it takes longer than the 15 s deadline and its margin.
fn until_within_30s(
    vcx: &mut VisualTestContext,
    what: &str,
    mut pred: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let started = Instant::now();
    until(vcx, what, |vcx| {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{what} took more than 30 s"
        );
        pred(vcx)
    });
}

/// Ada, who owns the server, a window on her client, Bea's (Bj\u{f6}rn's) client in the same #general, and a message of
/// Bea's that Ada's log holds stored.
struct Moderation {
    w: World,
    ada: Rc<Client>,
    bea: Client,
    general: ChannelId,
    theirs: MessageId,
}

fn moderation_world(tag: &str) -> Moderation {
    let w = world(tag, 0);
    // A removal's proof carries this device's reading of the instance's time, and the instance refuses one outside its
    // window: the test host's clock stands still unless it follows the wall clock, as a real one runs. On a busy runner
    // the press came more than the window after the host started.
    w.host.follow_wall_clock();
    let ada = Rc::new(w.start(&w.ada));
    let bea = w.start(&w.bjorn);
    let general = w.general(&ada);
    w.general(&bea);
    w.open(&ada, general);
    w.open(&bea, general);
    let theirs = w.send(&bea, general, "Bea's message");
    Moderation {
        w,
        ada,
        bea,
        general,
        theirs,
    }
}

impl Moderation {
    /// Ada's gateway comes back and she sends a message that Bea reads: everything queued on the dropped link has been
    /// written by then if it was ever going to be. Answers what each of them holds of Bea's message.
    fn after_the_link_is_back(&self) -> (TimelineItem, TimelineItem) {
        self.ada.reconnect();
        self.w.send(&self.ada, self.general, "Ada is back");
        self.w.stored(&self.bea, self.general, "Ada is back");
        (
            by_id(&self.ada, self.general, self.theirs).expect("Ada still holds it"),
            by_id(&self.bea, self.general, self.theirs).expect("Bea still holds it"),
        )
    }
}

/// Bea edits their message while Ada's removal dialog is open. Ada's press removes nothing: the dialog shows the new text and
/// asks again, and only the next press removes it.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_removal_never_takes_words_the_moderator_did_not_see(cx: &mut TestAppContext) {
    use dilla_client::state::TimelineItemState;
    use dilla_desktop::screens::messages::{actions::MODERATE_REMOVE, ui::ModPhase};
    const EDITED: &str = "Bea's other words";
    let m = moderation_world("edit-meanwhile");
    let (app, vcx) = window_on(cx, &m.w.ada, &m.ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, m.w.community, m.general);
    let item = until_item(vcx, &m.ada, m.general, m.theirs, "Ada holds it", |i| {
        i.seq.is_some()
    });
    run_action(&app, vcx, &item, MODERATE_REMOVE);
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx).expect("the log drew");
        let reason = ui.read(cx).moderating.as_ref().unwrap().reason.clone();
        reason.update(cx, |s, cx| s.set_value("spam", window, cx));
    });
    m.w.rt
        .block_on(m.bea.messages().edit(m.general, m.theirs, EDITED.into()))
        .expect("Bea's app answers")
        .expect("Bea edits it");
    until_item(vcx, &m.ada, m.general, m.theirs, "Ada has the edit", |i| {
        i.body == EDITED
    });
    let excerpt = |vcx: &mut VisualTestContext| {
        message_ui(vcx, |ui| {
            let m = ui.moderating.as_ref().expect("the dialog");
            m.excerpt.as_ref().map(|e| e.to_string())
        })
    };
    let press = |vcx: &mut VisualTestContext| {
        pump(vcx);
        let remove = vcx
            .debug_bounds("message-moderate-confirm")
            .expect("the dialog's Remove is drawn");
        vcx.simulate_click(remove.center(), gpui::Modifiers::none());
    };
    assert_eq!(excerpt(vcx).as_deref(), Some("Bea's message"));
    press(vcx);
    until(vcx, "the dialog asks over the new text", |vcx| {
        excerpt(vcx).as_deref() == Some(EDITED)
            && message_ui(vcx, |ui| {
                (ui.moderating.as_ref()).is_some_and(|m| m.phase == ModPhase::Confirm)
            })
    });
    let still = by_id(&m.bea, m.general, m.theirs).expect("Bea holds it");
    assert_eq!(still.state, TimelineItemState::Ok, "nothing was removed");
    press(vcx);
    until_item(vcx, &m.bea, m.general, m.theirs, "it is removed", |i| {
        i.state == TimelineItemState::Deleted
    });
    drop(app);
    m.bea.stop();
}

/// Ada asks to remove Bea's message for everyone while her gateway is down and confirms. The request is never written,
/// so after 15 s the dialog is not busy any more, Escape closes it, and the window's toast says the server could not
/// be reached. After the link is back the message is still there on both sides: the removal never landed.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_busy_dialog_unlocks_when_its_request_cannot_be_sent(cx: &mut TestAppContext) {
    use dilla_desktop::screens::messages::{actions::MODERATE_REMOVE, ui::ModPhase};
    let m = moderation_world("polish2-busy");
    let (app, vcx) = window_on(cx, &m.w.ada, &m.ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, m.w.community, m.general);
    let item = until_item(vcx, &m.ada, m.general, m.theirs, "Ada holds it", |i| {
        i.seq.is_some()
    });
    run_action(&app, vcx, &item, MODERATE_REMOVE);
    assert!(message_ui(vcx, |ui| ui.moderating.is_some()), "asks first");
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx).expect("the log drew");
        let reason = ui.read(cx).moderating.as_ref().unwrap().reason.clone();
        reason.update(cx, |s, cx| s.set_value("spam", window, cx));
    });

    m.ada.disconnect();
    pump(vcx);
    let confirm = vcx
        .debug_bounds("message-moderate-confirm")
        .expect("the dialog's Remove is drawn");
    vcx.simulate_click(confirm.center(), gpui::Modifiers::none());
    assert!(
        message_ui(vcx, |ui| ui
            .moderating
            .as_ref()
            .is_some_and(|m| m.phase == ModPhase::Sending)),
        "the dialog is busy while its request waits"
    );
    until_within_30s(vcx, "the dialog unlocked", |vcx| {
        message_ui(vcx, |ui| {
            ui.moderating
                .as_ref()
                .is_some_and(|m| m.phase == ModPhase::Confirm)
        })
    });
    let id = vcx.update(|window, _| window.window_handle().window_id());
    let toast = vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx));
    assert_eq!(toast.as_deref(), Some(UNREACHABLE), "the toast says why");
    vcx.simulate_keystrokes("escape");
    pump(vcx);
    assert!(
        message_ui(vcx, |ui| ui.moderating.is_none()),
        "Escape closes the dialog"
    );

    let (hers, theirs) = m.after_the_link_is_back();
    assert_eq!(
        hers.state,
        TimelineItemState::Ok,
        "the removal never landed"
    );
    assert_eq!(theirs.state, TimelineItemState::Ok, "nor for Bea");
    drop(app);
    m.bea.stop();
}

/// Asks `kind`'s question about `user`, as the person menu does.
fn ask(
    client: &Rc<Client>,
    kind: dilla_desktop::screens::members::ModKind,
    community: CommunityId,
    user: dilla_client::state::UserId,
    vcx: &mut VisualTestContext,
) {
    let ctx = dilla_desktop::slots::SlotCx {
        state: client.state().borrow().clone(),
        client: Some(client.clone()),
        community: Some(community),
        ..Default::default()
    };
    vcx.update(|window, cx| {
        let w = window.window_handle().window_id();
        dilla_desktop::screens::members::ask(w, &ctx, kind, community, user, cx);
    });
}

/// A push-to-talk key stored by a build whose Ctrl+Shift+P was free (alpha.51) is still push to talk's after the member
/// list got that shortcut: through the preferences on disk and the shell's own sync. The press leaves the list alone.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_stored_push_to_talk_key_keeps_its_chord(cx: &mut TestAppContext) {
    use dilla_desktop::screens::{members, voice};
    let w = world("t-ptt-chord", 0);
    let prefs = w.ada.cfg.data_dir.join("prefs.json");
    std::fs::write(
        &prefs,
        r#"{"voice.mode":"ptt","voice.pttChord":"ctrl-shift-p"}"#,
    )
    .unwrap();
    let ada = Rc::new(w.start(&w.ada));
    let general = w.general(&ada);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    let shell = shell_of(&app, vcx);
    shell.update(vcx, |s, cx| s.select(general, cx));
    let id = vcx.update(|window, _| window.window_handle().window_id());
    until(vcx, "the stored key listens", |vcx| {
        vcx.update(|_, cx| voice::global_ptt_chord(cx)).as_deref() == Some("ctrl-shift-p")
    });
    let open = vcx.update(|_, cx| members::is_open(id, cx));
    vcx.simulate_keystrokes("ctrl-shift-p");
    pump(vcx);
    assert_eq!(vcx.update(|_, cx| members::is_open(id, cx)), open);
    drop(app);
}

/// The same for a `ConfirmDialog`: Ada kicks Bea while her gateway is down. The dialog unlocks after 15 s with the
/// copy inline, Escape closes it, and Bea is still a member once the link is back.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_confirm_dialog_unlocks_the_same_way(cx: &mut TestAppContext) {
    use dilla_desktop::screens::members;
    let m = moderation_world("polish2-kick");
    let (app, vcx) = window_on(cx, &m.w.ada, &m.ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, m.w.community, m.general);
    let (community, bea) = (
        CommunityId(m.w.community),
        dilla_client::state::UserId(m.w.bjorn.user_id),
    );
    let id = vcx.update(|window, _| window.window_handle().window_id());
    until(vcx, "Ada holds the member list", |_| {
        m.ada
            .state()
            .borrow()
            .members
            .get(&community)
            .is_some_and(|l| l.iter().any(|x| x.user_id == bea))
    });
    // An active window: a dialog takes the focus only in one that has it.
    vcx.update(|window, _| window.activate_window());
    ask(&m.ada, members::ModKind::Kick, community, bea, vcx);
    pump(vcx);
    assert!(
        vcx.update(|_, cx| members::moderation_dialog(id, cx))
            .is_some(),
        "the kick asks first"
    );

    m.ada.disconnect();
    vcx.update(|_, cx| members::confirm(id, cx));
    assert_eq!(
        vcx.update(|_, cx| members::moderation_dialog(id, cx)),
        Some((true, None)),
        "the dialog is busy while its request waits"
    );
    until_within_30s(vcx, "the dialog unlocked", |vcx| {
        vcx.update(|_, cx| members::moderation_dialog(id, cx))
            .is_some_and(|(busy, _)| !busy)
    });
    assert_eq!(
        vcx.update(|_, cx| members::moderation_dialog(id, cx)),
        Some((false, Some(UNREACHABLE.to_owned()))),
        "the dialog shows why, inline"
    );
    // Escape with the focus in the dialog closes it (the members pane let the key through to the dialog).
    pump(vcx);
    vcx.simulate_keystrokes("escape");
    pump(vcx);
    assert!(
        vcx.update(|_, cx| members::moderation_dialog(id, cx))
            .is_none(),
        "Escape closes the unlocked dialog"
    );

    m.after_the_link_is_back();
    assert!(
        m.ada
            .state()
            .borrow()
            .members
            .get(&community)
            .is_some_and(|l| l.iter().any(|x| x.user_id == bea)),
        "the kick never landed"
    );
    drop(app);
    m.bea.stop();
}

const TOO_MANY: &str = "Too many of your removals still wait for the server’s answer, so this one was not sent. \
    Dilla checks them each time it connects. Try again after that.";

/// Ada's device holds 32 removals and 32 warnings that the server never answered. Another removal is refused, in the
/// dialog and in `/delete`, with the words that say what helps, and Bea's message stays; `/warn` and the warning dialog
/// both go through. `/unban`, which keeps nothing on the device, answers as ever.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_full_outbox_stops_removals_and_never_warnings(cx: &mut TestAppContext) {
    use dilla_client::features::bot::Builtin;
    use dilla_client::state::UserId;
    use dilla_client::state::bot::{Conversation, ResultProvider, ResultStatus};
    use dilla_desktop::screens::commands::{self, builtins};
    use dilla_desktop::screens::members;
    use dilla_desktop::screens::messages::{actions::MODERATE_REMOVE, ui::ModPhase};
    use dilla_desktop_ui::components::toast;

    let m = moderation_world("full-outbox");
    let (community, bea) = (CommunityId(m.w.community), UserId(m.w.bjorn.user_id));
    let (app, vcx) = window_on(cx, &m.w.ada, &m.ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, m.w.community, m.general);
    let item = until_item(vcx, &m.ada, m.general, m.theirs, "Ada holds it", |i| {
        i.seq.is_some()
    });
    until(vcx, "Ada holds the member list", |_| {
        let state = m.ada.state().borrow().clone();
        let list = state.members.get(&community);
        list.is_some_and(|l| l.iter().any(|x| x.user_id == bea))
    });
    m.w.rt
        .block_on(m.ada.moderation().leave_unanswered(m.general, bea))
        .expect("the outboxes are full");
    let id = vcx.update(|window, _| {
        window.activate_window();
        window.window_handle().window_id()
    });

    // The removal dialog.
    run_action(&app, vcx, &item, MODERATE_REMOVE);
    vcx.update(|window, cx| {
        let ui = dilla_desktop::screens::messages::ui::handle(window, cx).expect("the log drew");
        let reason = ui.read(cx).moderating.as_ref().unwrap().reason.clone();
        reason.update(cx, |s, cx| s.set_value("spam", window, cx));
    });
    pump(vcx);
    let remove = vcx
        .debug_bounds("message-moderate-confirm")
        .expect("the dialog's Remove is drawn");
    vcx.simulate_click(remove.center(), gpui::Modifiers::none());
    until(vcx, "the dialog's toast", |vcx| {
        vcx.update(|_, cx| toast::current_in(id, cx)).is_some()
    });
    let said = vcx.update(|_, cx| toast::current_in(id, cx));
    assert_eq!(said.as_deref(), Some(TOO_MANY));
    assert!(message_ui(vcx, |ui| {
        let asks = ui.moderating.as_ref();
        asks.is_some_and(|m| m.phase == ModPhase::Confirm)
    }));
    vcx.simulate_keystrokes("escape");
    pump(vcx);
    assert!(message_ui(vcx, |ui| ui.moderating.is_none()), "it closed");

    // The commands, as their confirmation runs them.
    let at = Conversation {
        channel: m.general,
        thread: None,
    };
    let run = |builtin: Builtin, draft: &str, vcx: &mut VisualTestContext| {
        let ctx = dilla_desktop::slots::SlotCx {
            state: m.ada.state().borrow().clone(),
            client: Some(m.ada.clone()),
            community: Some(community),
            channel: Some(m.general),
            ..Default::default()
        };
        let row = m.ada.bot().add_result(
            at,
            ResultStatus::Pending,
            draft.to_owned(),
            ResultProvider::Builtin,
        );
        let attempt = commands::attempt_of(&ctx, at, draft);
        vcx.update(|_, cx| {
            builtins::run(builtin, row, attempt, at, &ctx, id, cx);
        });
        let mut settled = None;
        until(vcx, draft, |_| {
            let state = m.ada.state().borrow().clone();
            let last = state.bot.results(&at).last().cloned();
            settled = last
                .filter(|r| r.status != ResultStatus::Pending)
                .map(|r| (r.status, r.text.clone()));
            settled.is_some()
        });
        settled.unwrap()
    };
    let name = "Bea".to_owned();
    let removal = Builtin::RemoveOther {
        msg: m.theirs,
        seq: item.seq.unwrap(),
        reason: "spam".to_owned(),
    };
    let draft = format!("/delete message:{} reason:spam", m.theirs.hex());
    assert_eq!(
        run(removal, &draft, vcx),
        (ResultStatus::Failed, TOO_MANY.to_owned())
    );
    let warn = Builtin::Warn {
        community,
        user: bea,
        name: name.clone(),
        reason: "spam".to_owned(),
    };
    let draft = format!("/warn user:{} reason:spam", bea.hex());
    // This server has no Bot, so nothing says that the case was sent.
    let recorded = (
        ResultStatus::Success,
        "Warning recorded for Bea.".to_owned(),
    );
    assert_eq!(run(warn, &draft, vcx), recorded);
    let unban = |name: &str| Builtin::Unban {
        community,
        user: bea,
        name: name.to_owned(),
    };
    let draft = format!("/unban user:{}", bea.hex());
    let not_banned = "That member is no longer banned.".to_owned();
    assert_eq!(
        run(unban(&name), &draft, vcx),
        (ResultStatus::Failed, not_banned)
    );

    // The warning dialog closes once it was sent. The warnings are filled up again first (the removals still are full).
    let moderation = m.ada.moderation();
    let filled = m.w.rt.block_on(moderation.leave_unanswered(m.general, bea));
    let full = filled.unwrap_err();
    assert_eq!(full.code, "E_CORE_LIMIT");
    ask(&m.ada, members::ModKind::Warn, community, bea, vcx);
    pump(vcx);
    vcx.simulate_keystrokes("shift-tab");
    vcx.simulate_input("spam");
    pump(vcx);
    vcx.update(|_, cx| members::confirm(id, cx));
    until(vcx, "the warning dialog closed", |vcx| {
        let dialog = vcx.update(|_, cx| members::moderation_dialog(id, cx));
        assert!(
            dialog.as_ref().is_none_or(|(_, e)| e.is_none()),
            "{dialog:?}"
        );
        dialog.is_none()
    });

    for client in [&*m.ada, &m.bea] {
        let theirs = by_id(client, m.general, m.theirs).expect("the message is held");
        assert_eq!(theirs.state, TimelineItemState::Ok, "nothing was removed");
    }
    drop(app);
    m.bea.stop();
}

// ---- two devices of one account, and restarts ----

/// A new device of Ada's on the data root `root`: the sign-in's login, authenticator code and recovery key (the app's
/// sign-in screen runs the same `SignIn`). Answers its instance and its keychain.
fn ada_signs_in(
    w: &mut World,
    root: &std::path::Path,
) -> (
    dilla_client::seams::InstanceConfig,
    Arc<dilla_client::keychain::MemoryKeychain>,
) {
    ada_signs_in_with(
        w,
        root,
        Arc::new(dilla_client::keychain::MemoryKeychain::new()),
    )
}

fn start_device(
    w: &World,
    cfg: &dilla_client::seams::InstanceConfig,
    kc: &Arc<dilla_client::keychain::MemoryKeychain>,
) -> Client {
    let (cfg, kc) = (cfg.clone(), kc.clone());
    w.rt.block_on(async move {
        tokio::task::spawn_blocking(move || Client::start(cfg, kc).expect("the device starts"))
            .await
            .unwrap()
    })
}

fn scratch_root(tag: &str) -> ScratchDir {
    ScratchDir::in_target(&format!("t28-{tag}"))
}

/// A PNG of `w`x`h` drawn from a gradient.
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// e2e/web/core-worker.spec.ts, "two devices of one account fold edits, reactions, replies, pins and deletes, and files
/// go through the worker": Ada's first device A and a second device B signed in by password, code and recovery key,
/// with Björn as the peer. B edits A's message (one user); both react 👍 and count one chip of 2 with the peer's; B
/// replies to the peer and A shows the reference; A pins the peer's message and B shows the pin; A sends a PNG that B
/// opens whole and as a small thumbnail; A deletes it and both and the peer show it deleted. (The blob purge is the
/// instance's, held by its own suite.)
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn own_devices_fold_everything() {
    use dilla_client::features::attachments::{NewFile, is_thumbnail_bytes};
    use dilla_client::state::UserId;
    let mut w = world("t28-fold", 0);
    let a = w.start(&w.ada);
    let peer = w.start(&w.bjorn);
    let ch = w.general(&a);
    w.open(&a, ch);
    w.general(&peer);
    w.open(&peer, ch);
    let root = scratch_root("fold-b");
    let (cfg, kc) = ada_signs_in(&mut w, &root);
    let b = start_device(&w, &cfg, &kc);
    let s = w.wait(&b, "B ready", |s| s.account.user_id.is_some());
    let ada = UserId(w.ada.user_id);
    assert_eq!(s.account.user_id, Some(ada), "the same account");
    assert_ne!(
        s.account.device_id.map(|d| d.0),
        Some(w.ada.device_id),
        "another device"
    );
    w.general(&b);
    w.open(&b, ch);
    let at = |c: &Client, msg: MessageId| -> Option<TimelineItem> { by_id(c, ch, msg) };
    let wait_item =
        |c: &Client, msg: MessageId, what: &str, pred: &dyn Fn(&TimelineItem) -> bool| {
            w.wait(c, what, |s| {
                s.timelines
                    .get(&ch)
                    .and_then(|t| t.items.iter().find(|i| i.msg_id == Some(msg)))
                    .is_some_and(pred)
            })
        };

    // A sends; B edits it (the same user); both show the edit and the peer gets it from Ada.
    let first = w.send(&a, ch, "first words");
    wait_item(&b, first, "B holds it", &|i| i.body == "first words");
    w.rt.block_on(b.messages().edit(ch, first, "better words".into()))
        .unwrap()
        .expect("B edits");
    for c in [&a, &b] {
        wait_item(c, first, "the edit on both", &|i| {
            i.body == "better words" && i.edited
        });
    }
    let seen = wait_item(&peer, first, "the edit at the peer", &|i| {
        i.body == "better words" && i.edited
    });
    assert_eq!(
        seen.timelines[&ch]
            .items
            .iter()
            .find(|i| i.msg_id == Some(first))
            .unwrap()
            .sender_user,
        Some(ada)
    );

    // A and B both react 👍: one reaction per user; the peer's makes it two. A later message of the peer's is the
    // positive control: once both show it, every earlier fold is in, so the count is the final one.
    for c in [&a, &b] {
        w.rt.block_on(c.reactions().react(ch, first, "👍", true))
            .unwrap()
            .expect("reacts");
    }
    wait_item(&peer, first, "both devices' reactions at the peer", &|i| {
        i.reactions.iter().any(|r| r.emoji == "👍")
    });
    w.rt.block_on(peer.reactions().react(ch, first, "👍", true))
        .unwrap()
        .expect("the peer reacts");
    let after = w.send(&peer, ch, "after the reactions");
    for c in [&a, &b] {
        wait_item(c, after, "the control message", &|_| true);
        let reactions: Vec<_> = at(c, first)
            .unwrap()
            .reactions
            .iter()
            .map(|r| (r.emoji.clone(), r.count, r.mine))
            .collect();
        assert_eq!(
            reactions,
            [("👍".to_owned(), 2, true)],
            "per user, not per device"
        );
    }

    // B replies to the peer's message; A shows the reference.
    let hi = w.send(&peer, ch, "peer says hi");
    let held = wait_item(&b, hi, "B holds the peer's message", &|i| i.seq.is_some());
    let hi_seq = held.timelines[&ch]
        .items
        .iter()
        .find(|i| i.msg_id == Some(hi))
        .unwrap()
        .seq;
    let answer =
        w.rt.block_on(b.threads().reply(ch, hi, "answer".into()))
            .unwrap()
            .expect("B replies");
    let shown = wait_item(&a, answer, "A shows the reply", &|i| i.reply.is_some());
    let reply = shown.timelines[&ch]
        .items
        .iter()
        .find(|i| i.msg_id == Some(answer))
        .unwrap()
        .reply
        .clone()
        .unwrap();
    assert_eq!(
        (
            reply.msg_id,
            reply.state,
            reply.sender_user,
            reply.excerpt.as_str(),
            reply.seq
        ),
        (
            hi,
            dilla_client::state::messages::Quoted::Shown,
            Some(UserId(w.bjorn.user_id)),
            "peer says hi",
            hi_seq
        )
    );
    let at_peer = wait_item(&peer, answer, "the reply at the peer", &|i| {
        i.reply.is_some()
    });
    assert_eq!(
        at_peer.timelines[&ch]
            .items
            .iter()
            .find(|i| i.msg_id == Some(answer))
            .unwrap()
            .reply
            .as_ref()
            .map(|r| r.msg_id),
        Some(hi)
    );

    // A pins the peer's message: A's pins list it, by Ada; B's item shows the pin.
    w.rt.block_on(a.messages().pin(ch, hi, true))
        .unwrap()
        .expect("A pins");
    let pins = w.rt.block_on(async {
        let deadline = Instant::now() + WAIT;
        loop {
            a.messages()
                .load_pins(ch)
                .await
                .unwrap()
                .expect("pins read");
            let p = a
                .state()
                .borrow()
                .messages
                .pins
                .get(&ch)
                .cloned()
                .unwrap_or_default();
            if !p.is_empty() || Instant::now() > deadline {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    });
    assert_eq!(pins.len(), 1, "{pins:?}");
    assert_eq!(
        (
            pins[0].msg_id,
            Some(pins[0].seq),
            pins[0].sender_user,
            pins[0].excerpt.as_str(),
            pins[0].pinned_by,
            pins[0].thread_root
        ),
        (
            hi,
            hi_seq,
            Some(UserId(w.bjorn.user_id)),
            "peer says hi",
            ada,
            None
        )
    );
    wait_item(&b, hi, "B shows the pin", &|i| i.pinned);

    // A attaches a PNG; B opens it whole and as a thumbnail.
    let drawn = png(320, 240);
    let file_msg = w.rt.block_on(async {
        let tray = a.attachments().tray(ch);
        tray.add(vec![NewFile::from_bytes(
            "drawn.png",
            "image/png",
            drawn.clone(),
        )])
        .await
        .unwrap();
        let d = tray.take_all().unwrap();
        a.attachments()
            .send(ch, String::new(), d, None)
            .await
            .unwrap()
            .unwrap()
    });
    let s = wait_item(&b, file_msg, "B holds the file", &|i| {
        i.state == TimelineItemState::Ok && i.attachments.len() == 1
    });
    let item = s.timelines[&ch]
        .items
        .iter()
        .find(|i| i.msg_id == Some(file_msg))
        .unwrap()
        .clone();
    assert_eq!(
        (
            item.body.as_str(),
            item.attachments[0].name.as_str(),
            item.attachments[0].mime.as_str(),
            item.attachments[0].size
        ),
        ("", "drawn.png", "image/png", drawn.len() as u64)
    );
    let seq = item.seq.unwrap();
    let full =
        w.rt.block_on(b.attachments().open(ch, seq, 0, false))
            .unwrap()
            .unwrap();
    assert_eq!(&full.bytes[..], &drawn[..], "the whole file");
    let small =
        w.rt.block_on(b.attachments().open(ch, seq, 0, true))
            .unwrap()
            .unwrap();
    assert!(is_thumbnail_bytes(&small.bytes), "a WebP or JPEG thumbnail");
    assert!(small.bytes.len() <= 8176, "{} bytes", small.bytes.len());

    // A deletes the file message: both of Ada's devices and the peer show it deleted.
    w.rt.block_on(a.messages().delete(ch, file_msg))
        .unwrap()
        .expect("A deletes");
    for c in [&a, &b, &peer] {
        wait_item(c, file_msg, "the delete", &|i| {
            i.state == TimelineItemState::Deleted
        });
    }
    b.stop();
}

/// The app quits: everything of `client` is let go (what the process's exit does: `release_client`, then the window's
/// close fan-out), and the test waits until its store is closed, so the next launch opens it as a restart does.
fn quit(vcx: &mut VisualTestContext, client: Rc<Client>) {
    let probe = client.store_probe();
    vcx.update(|_, cx| dilla_desktop::release::release_client(&client, cx));
    drop(client);
    vcx.update(|window, cx| {
        let id = window.window_handle().window_id();
        dilla_desktop::windows::on_closed(cx, id);
        window.remove_window();
    });
    let deadline = Instant::now() + WAIT;
    while !probe.is_closed() {
        assert!(Instant::now() < deadline, "the store never closed");
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Launches the app on `root` with `kc` as a restart does: the window starts the first listed instance's client itself.
fn relaunch<'a>(
    cx: &'a mut TestAppContext,
    root: &std::path::Path,
    kc: &Arc<dilla_client::keychain::MemoryKeychain>,
) -> (Entity<AppView>, &'a mut VisualTestContext) {
    let mut launch = Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.shipping = false;
    launch.resume = true;
    cx.add_window_view(move |window, cx| AppView::new(launch, window, cx))
}

/// The client the window's shell runs, once it shows the shell.
fn shell_client(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> Rc<Client> {
    let mut found = None;
    until(vcx, "the shell with its client", |vcx| {
        found = app.read_with(vcx, |a, cx| {
            a.shell().and_then(|s| s.read(cx).client().cloned())
        });
        found.is_some()
    });
    found.unwrap()
}

/// e2e/web/reload-mid-sync.spec.ts, "messages that reach a second device mid-sync are readable after it reloads, in every
/// group it joined": Ada's first device writes in #general, #raid and #news; the app signs in as her second device and
/// opens two of them (it joins their groups); the first device writes in both, and the app restarts at once, while those
/// messages reach it. After the restart each of them is readable, in every group it joined. (The browser's held joins and
/// slow device-list reads are its worker's; here the restart lands on whatever the sync had done.)
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn restart_mid_sync_reads_every_group(cx: &mut TestAppContext) {
    let mut w = world("t28-mid-sync", 0);
    let a = w.start(&w.ada);
    let c = CommunityId(w.community);
    let general = w.general(&a);
    // Two more text channels, made by Ada as the owner.
    {
        use dilla_core::ids::DeviceId;
        use dilla_testkit::HttpDs;
        let mut ds = HttpDs::with_session(
            &w.host.public,
            DeviceId::from_bytes(w.ada.device_id),
            w.ada.token.clone(),
        )
        .unwrap();
        ds.create_text_channel(&w.community, "raid").unwrap();
        ds.create_text_channel(&w.community, "news").unwrap();
    }
    a.refresh();
    let named = |n: &'static str| {
        w.wait(&a, n, move |s| s.channel_named(c, n).is_some())
            .channel_named(c, n)
            .unwrap()
            .id
    };
    let channels = [general, named("raid"), named("news")];
    // One message per channel before the second device, as the web's run makes them.
    for (i, ch) in channels.iter().enumerate() {
        w.open(&a, *ch);
        w.send(&a, *ch, &format!("before the phone {i}"));
    }

    // The second device: the app on a fresh data root, signed in; it opens #general and #raid.
    let root = scratch_root("mid-sync-app");
    let (cfg, kc) = ada_signs_in(&mut w, &root);
    let phone = Rc::new(start_device(&w, &cfg, &kc));
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    let mut launch = Launch::live(Some(root.to_path_buf()), kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(phone.clone());
    let (app, vcx) = cx.add_window_view(move |window, cx| AppView::new(launch, window, cx));
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    // Its opens join the two channels' groups (a device that joins later reads nothing from before its join).
    for ch in &channels[..2] {
        go_to(&app, vcx, w.community, *ch);
        let ch = *ch;
        until(vcx, "the channel's group joined", |_| {
            phone
                .state()
                .borrow()
                .timelines
                .get(&ch)
                .is_some_and(|t| t.group == dilla_client::state::ChannelGroupState::Active)
        });
    }
    // The first device writes in both joined channels; the app restarts while the messages reach it.
    let mut sent = Vec::new();
    for (i, ch) in channels[..2].iter().enumerate() {
        let body = format!("mid sync {i}");
        w.rt.block_on(a.send_text(*ch, body.clone()))
            .unwrap()
            .expect("queued");
        sent.push((*ch, body));
    }
    quit(vcx, phone);
    let (app, vcx) = relaunch(cx, &root, &kc);
    let phone = shell_client(&app, vcx);
    for (ch, body) in &sent {
        go_to(&app, vcx, w.community, *ch);
        let (ch, body) = (*ch, body.clone());
        until(vcx, &format!("{body:?} readable after the restart"), |_| {
            item(&phone.state().borrow(), ch, &body)
                .is_some_and(|i| i.state == TimelineItemState::Ok)
        });
    }
    drop(app);
}

/// e2e/web/installed-upgrade-account.spec.ts, "installed upgrade preserves the actual device keystore, encrypted history,
/// draft guard and recovery enrollment", its parts for a fresh native install (the installer and the update's own guard
/// are the updater's, the next plan's): Ada's device in the app reads the history and leaves a draft; after a restart it
/// is the same device (its store key in the keychain untouched), the history is readable, the draft is still in the
/// composer, and sending it comes from the same device. After her session expired, a restart signs the same device in
/// with its own key. The recovery enrolment is [`recovery_enrols_a_new_device_the_peer_reads`].
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn restart_keeps_keystore_history_draft_guard_recovery(cx: &mut TestAppContext) {
    use dilla_client::seams::Keychain as _;
    use dilla_client::state::DeviceId;
    let w = world("t28-restart", 1);
    let peer = w.start(&w.bjorn);
    let general = w.general(&peer);
    w.open(&peer, general);
    let ada = Rc::new(w.start(&w.ada));
    w.general(&ada);
    w.open(&ada, general);
    let root = root_of(&w.ada);
    let kc = w.ada.kc.clone();
    let account = dilla_client::store::store_keychain_account(&w.ada.cfg).unwrap();
    let key_before = kc.get(&account).unwrap().expect("the store's key");
    let device_a = DeviceId(w.ada.device_id);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    go_to(&app, vcx, w.community, general);
    let historical = "encrypted before the restart";
    w.send(&peer, general, historical);
    until(vcx, "the history readable", |_| {
        item(&ada.state().borrow(), general, historical)
            .is_some_and(|i| i.state == TimelineItemState::Ok)
    });
    let draft = "work that waits for the restart";
    click_composer(&app, vcx);
    vcx.simulate_input(draft);
    // The draft is kept a moment after the last key (the composer's delayed write).
    for _ in 0..30 {
        pump(vcx);
    }
    vcx.executor().advance_clock(Duration::from_secs(1));
    pump(vcx);
    quit(vcx, ada);

    // The restart: the same device, its key untouched, the history readable, the draft still there.
    let (app, vcx) = relaunch(cx, &root, &kc);
    let ada = shell_client(&app, vcx);
    assert_eq!(
        ada.state().borrow().account.device_id,
        Some(device_a),
        "the same device"
    );
    // Compared without printing: a key never goes to a log.
    assert!(
        kc.get(&account)
            .unwrap()
            .is_some_and(|k| k[..] == key_before[..]),
        "the store's key is untouched"
    );
    go_to(&app, vcx, w.community, general);
    until(vcx, "the history after the restart", |_| {
        item(&ada.state().borrow(), general, historical)
            .is_some_and(|i| i.state == TimelineItemState::Ok)
    });
    let shell = shell_of(&app, vcx);
    until(vcx, "the draft back in the composer", |vcx| {
        vcx.update(|_, cx| shell.read(cx).composer_value(cx)) == draft
    });
    click_composer(&app, vcx);
    vcx.simulate_keystrokes("enter");
    let sent = w.stored(&peer, general, draft);
    assert_eq!(
        by_id(&peer, general, sent).unwrap().sender_device,
        Some(device_a)
    );

    // Past the session's life (the web's 169 h): the restart signs the same device in with its key.
    drop(shell);
    quit(vcx, ada);
    world::advance_clock(&w.host, 169 * 3600);
    let (app, vcx) = relaunch(cx, &root, &kc);
    let ada = shell_client(&app, vcx);
    w.wait(&ada, "online again", |s| {
        s.connection.status == dilla_client::state::ConnectionStatus::Online
    });
    assert_eq!(ada.state().borrow().account.device_id, Some(device_a));
    go_to(&app, vcx, w.community, general);
    w.open(&ada, general);
    let again = w.send(&ada, general, "same device after the session expired");
    w.stored(&peer, general, "same device after the session expired");
    assert_eq!(
        by_id(&peer, general, again).unwrap().sender_device,
        Some(device_a)
    );
    drop(app);
    peer.stop();
}

/// e2e/web/installed-upgrade-account.spec.ts (the same test), its recovery half: Ada's only device, in the app, signs
/// itself out with the recovery key (the app wipes it and shows the sign-in); password, code and key then enrol a new
/// device on the same install, which sends, and the peer reads it from that new device.
///
/// The new device takes the blank leaf the old one left, and the peer still caches the list it read for the old one:
/// the peer reads that leaf again because the epoch change forgets the group's leaves already read (the engine's
/// `apply_hook`, as controller.ts `onGroupChanged`); dilla-client's
/// `send_after_new_device::a_device_enrolled_after_a_self_revocation_is_read_and_sent_to` holds the same.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn recovery_enrols_a_new_device_the_peer_reads(cx: &mut TestAppContext) {
    use dilla_client::seams::Keychain as _;
    use dilla_client::state::DeviceId;
    let mut w = world("t28-recovery", 1);
    let peer = w.start(&w.bjorn);
    let general = w.general(&peer);
    w.open(&peer, general);
    let ada = Rc::new(w.start(&w.ada));
    w.general(&ada);
    w.open(&ada, general);
    let root = root_of(&w.ada);
    let kc = w.ada.kc.clone();
    let account = dilla_client::store::store_keychain_account(&w.ada.cfg).unwrap();
    let device_a = DeviceId(w.ada.device_id);
    let (app, vcx) = window_on(cx, &w.ada, &ada);
    until(vcx, "the shell", |vcx| {
        app.read_with(vcx, |a, _| a.shell().is_some())
    });
    let before = w.send(&ada, general, "from the first device");
    w.stored(&peer, general, "from the first device");
    assert_eq!(
        by_id(&peer, general, before).unwrap().sender_device,
        Some(device_a)
    );

    // Sign this device out with the recovery key; the app wipes it and shows the sign-in.
    let probe = ada.store_probe();
    let answer = ada
        .devices()
        .sign_out_and_remove(zeroize::Zeroizing::new(w.ada.recovery_key.clone()));
    drop(ada);
    let deadline = Instant::now() + WAIT;
    while !(probe.is_closed() && app.read_with(vcx, |a, _| a.shows_sign_in())) {
        assert!(Instant::now() < deadline, "signed out and wiped");
        pump(vcx);
    }
    drop(answer);
    assert!(
        kc.get(&account).unwrap().is_none(),
        "the old device's key is gone"
    );
    quit_window(vcx);

    // Recovery: password, code and key enrol a new device on this install, which sends.
    let (cfg, kc2) = ada_signs_in_with(&mut w, &root, kc.clone());
    let device_b = {
        let c = start_device(&w, &cfg, &kc2);
        let s = w.wait(&c, "the new device ready", |s| {
            s.account.device_id.is_some()
        });
        let id = s.account.device_id.unwrap();
        assert_ne!(id, device_a, "a new device");
        let general = w.general(&c);
        w.open(&c, general);
        let m = w.send(&c, general, "recovery-enrolled after the restart");
        w.stored(&peer, general, "recovery-enrolled after the restart");
        assert_eq!(by_id(&peer, general, m).unwrap().sender_device, Some(id));
        c.stop();
        id
    };
    assert_ne!(device_b, device_a);
    peer.stop();
}

/// Wave 2 H (the Bot lane's finding): the DM area starts with the shell, not when the DMs home (or a conversation's trust
/// banners) first draws. Ada's shell shows no conversation and never the DMs; Björn opens a DM with her and writes; her
/// client lists that DM with no visit to the DMs.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_dm_list_is_read_without_opening_the_dms(cx: &mut TestAppContext) {
    let w = world("w2h-dm-start", 0);
    let ada = Rc::new(w.start(&w.ada));
    let bjorn = w.start(&w.bjorn);
    w.general(&ada);
    w.general(&bjorn);
    cx.executor().allow_parking();
    cx.update(dilla_desktop::install);
    assert!(
        !ada.dms().started(),
        "nothing started the DM area before the shell"
    );
    // The shell as it first shows a person with no server yet (a fresh account, its server list still loading): no
    // conversation is drawn, so nothing but the shell's own start reads the DMs.
    let mut first = (*ada.state().borrow().clone()).clone();
    first.communities.clear();
    first.channels.clear();
    let state = Arc::new(first);
    let client = ada.clone();
    let (_shell, vcx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            state,
            Some(client),
            None,
            dilla_desktop::screens::shell::Clock::Local,
            window,
            cx,
        )
    });
    pump(vcx);
    assert!(ada.dms().started(), "the shell's start started the DM area");
    let ada_user = dilla_client::state::UserId(w.ada.user_id);
    w.rt.block_on(async {
        let dm = bjorn
            .dms()
            .open_dm(ada_user)
            .await
            .unwrap()
            .expect("Björn opens the DM");
        bjorn
            .dms()
            .send_text(dm, "hello from the DMs".into())
            .await
            .unwrap()
            .expect("queued");
    });
    until(vcx, "Ada's client lists the DM", |_| {
        ada.state()
            .borrow()
            .dms
            .all()
            .iter()
            .any(|d| d.members.iter().any(|m| m.0 == w.bjorn.user_id))
    });
}

/// Closes the window (nothing of a client in it).
fn quit_window(vcx: &mut VisualTestContext) {
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
}

/// [`ada_signs_in`] with the install's own keychain.
fn ada_signs_in_with(
    w: &mut World,
    root: &std::path::Path,
    kc: Arc<dilla_client::keychain::MemoryKeychain>,
) -> (
    dilla_client::seams::InstanceConfig,
    Arc<dilla_client::keychain::MemoryKeychain>,
) {
    use dilla_client::signin::{Owed, SignIn};
    let cfg = dilla_client::instances::Instances::load(root)
        .unwrap()
        .add(url::Url::parse(&w.host.public).unwrap())
        .unwrap();
    let code = w.ada.next_code(&w.host);
    let key = w.ada.recovery_key.clone();
    let (c, k) = (cfg.clone(), kc.clone());
    w.rt.block_on(async move {
        let mut flow = SignIn::new(c, k).unwrap();
        assert_eq!(
            flow.login("ada", world::PASSWORD).await.unwrap(),
            Owed::Code
        );
        flow.code(&code).await.unwrap();
        flow.add_device(&key).await.unwrap();
    });
    (cfg, kc)
}
