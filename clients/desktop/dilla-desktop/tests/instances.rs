//! Task 27's behaviour and keyboard tests for the instances area (standard procedure S5, S6): the manager window's
//! list, connecting by address and by pasted invite, removing, and the one-window-per-instance registry.
//!
//! Parity (S3/S4) is not here: the manager is a window of the Electron shell (`manager.html`), not a route of the web
//! client, so the route-driven fixtures of `dilla-parity` cannot draw or shoot it (see the task report).

mod support;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dilla_client::instances::{Instances, MAX_INSTANCES};
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::{InstanceConfig, InstanceId, Keychain};
use dilla_client::store::{open_store, store_keychain_account};
use dilla_client::testing::scratch::ScratchDir;
use dilla_desktop::screens::instances::model::label_of;
use dilla_desktop::screens::instances::view::Host;
use dilla_desktop::screens::instances::{ManagerEvent, ManagerView, copy, model::Manager};
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn root() -> ScratchDir {
    ScratchDir::under(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        &format!("desktop-instances-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
    )
}

type Opened = Rc<RefCell<Vec<(InstanceConfig, Option<String>)>>>;
type Released = Rc<RefCell<Vec<InstanceId>>>;

struct Fixture {
    window: WindowHandle<ManagerView>,
    opened: Opened,
    released: Released,
    /// How many times the removal asked whether the released instance had stopped.
    polls: Rc<Cell<u32>>,
    /// The instance reports "stopped" after this many questions (`u32::MAX`: never).
    stop_after: Rc<Cell<u32>>,
    root: PathBuf,
}

fn open_manager(cx: &mut TestAppContext, root: &Path, kc: Arc<MemoryKeychain>) -> Fixture {
    cx.update(dilla_desktop::install);
    let opened: Opened = Rc::default();
    let released: Released = Rc::default();
    let polls = Rc::new(Cell::new(0u32));
    let stop_after = Rc::new(Cell::new(0u32));
    let (r, k, rel) = (root.to_path_buf(), kc.clone(), released.clone());
    let (p, sa) = (polls.clone(), stop_after.clone());
    let window = cx.add_window(move |window, cx| {
        let model = Manager::load(&r, k, false);
        let host = Host {
            release: Rc::new(move |id, _| rel.borrow_mut().push(id)),
            held_here: Rc::new(|_, _| false),
            stopped: Rc::new(move |_, _| {
                p.set(p.get() + 1);
                p.get() > sa.get()
            }),
        };
        ManagerView::new(model, host, window, cx)
    });
    let view = window.root(cx).expect("the view");
    let sink = opened.clone();
    cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &ManagerEvent, _| {
            let ManagerEvent::Open { instance, invite } = event;
            sink.borrow_mut().push((instance.clone(), invite.clone()));
        })
        .detach();
    });
    Fixture {
        window,
        opened,
        released,
        polls,
        stop_after,
        root: root.to_path_buf(),
    }
}

impl Fixture {
    fn type_address(&self, cx: &mut TestAppContext, text: &str) {
        self.window
            .update(cx, |view, window, cx| view.set_address(text, window, cx))
            .unwrap();
    }

    fn type_invite(&self, cx: &mut TestAppContext, text: &str) {
        self.window
            .update(cx, |view, window, cx| view.set_invite(text, window, cx))
            .unwrap();
    }

    fn connect(&self, cx: &mut TestAppContext) {
        self.window
            .update(cx, |view, window, cx| view.connect_url(window, cx))
            .unwrap();
    }

    fn join(&self, cx: &mut TestAppContext) {
        self.window
            .update(cx, |view, window, cx| view.connect_invite(window, cx))
            .unwrap();
    }

    fn entries(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.window
            .read_with(cx, |view, _| view.entries())
            .unwrap()
            .into_iter()
            .map(|e| e.label)
            .collect()
    }

    fn error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.window
            .read_with(cx, |view, _| view.error().map(str::to_owned))
            .unwrap()
    }

    fn confirming(&self, cx: &mut TestAppContext) -> bool {
        self.window
            .read_with(cx, |view, _| view.confirming())
            .unwrap()
    }
}

/// From `manager.ts`: an address is connected and listed, and the window asks to open it; a pasted invite does the same
/// with its code, and asks first when it names an instance not listed yet.
#[gpui::test]
fn manager_lists_and_connects_by_url_and_invite(cx: &mut TestAppContext) {
    let root = root();
    let app = open_manager(cx, &root, Arc::new(MemoryKeychain::new()));
    assert!(app.entries(cx).is_empty(), "a new install lists nothing");

    app.type_address(cx, "https://chat.example.org");
    app.connect(cx);
    assert_eq!(app.entries(cx), ["chat.example.org"]);
    assert_eq!(app.error(cx), None);
    {
        let opened = app.opened.borrow();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0.server.as_str(), "https://chat.example.org/");
        assert_eq!(opened[0].1, None);
    }

    // A page link of an invite names its server and carries its code.
    app.type_address(cx, "https://chat.example.org/i/abc_DEF-123");
    app.connect(cx);
    assert_eq!(
        app.entries(cx),
        ["chat.example.org"],
        "the same instance is not added twice"
    );
    assert_eq!(
        app.opened.borrow()[1].1.as_deref(),
        Some("abc_DEF-123"),
        "the code of an /i/ link rides along"
    );

    // A pasted invite for the listed instance opens at once; one for a new instance asks first.
    app.type_invite(cx, "dilla://invite/chat.example.org/CODE-1");
    app.join(cx);
    assert!(!app.confirming(cx));
    assert_eq!(app.opened.borrow()[2].1.as_deref(), Some("CODE-1"));

    app.type_invite(cx, "dilla://invite/new.example.org/CODE-2");
    app.join(cx);
    assert!(
        app.confirming(cx),
        "an unlisted instance is confirmed before it is added"
    );
    assert_eq!(app.entries(cx), ["chat.example.org"]);
    assert_eq!(app.opened.borrow().len(), 3);
    // Cancel leaves everything as it was.
    app.window
        .update(cx, |view, window, cx| view.cancel_confirmation(window, cx))
        .unwrap();
    assert!(!app.confirming(cx));
    assert_eq!(app.entries(cx), ["chat.example.org"]);
    app.join(cx);
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    assert_eq!(app.entries(cx), ["chat.example.org", "new.example.org"]);
    let opened = app.opened.borrow();
    assert_eq!(opened[3].0.server.as_str(), "https://new.example.org/");
    assert_eq!(opened[3].1.as_deref(), Some("CODE-2"));
    drop(opened);

    // Refusals never echo the input and change nothing.
    for bad in [
        "http://insecure.example",
        "https://user:pw@h.example/",
        "nonsense",
        "",
    ] {
        app.type_address(cx, bad);
        app.connect(cx);
        assert_eq!(
            app.error(cx).as_deref(),
            Some(copy::ERROR_CONNECT),
            "{bad:?}"
        );
    }
    // The Invite link field's refusal names that field, not the address field.
    for bad in [
        "https://chat.example.org/welcome",
        "http://chat.example.org/i/CODE",
        "chat.example.org/i/CODE",
        "dilla://invite/chat.example.org/",
    ] {
        app.type_invite(cx, bad);
        app.join(cx);
        assert_eq!(
            app.error(cx).as_deref(),
            Some(copy::ERROR_INVITE),
            "{bad:?}"
        );
    }
    assert_eq!(app.entries(cx).len(), 2);

    // The https link the server mints (`<base URL>/i/<code>`) joins, as the dilla:// form does.
    app.type_invite(cx, "https://chat.example.org/i/CODE-3");
    app.join(cx);
    assert!(!app.confirming(cx), "a listed instance opens at once");
    assert_eq!(app.error(cx), None);
    assert_eq!(
        app.opened.borrow()[4].0.server.as_str(),
        "https://chat.example.org/"
    );
    assert_eq!(app.opened.borrow()[4].1.as_deref(), Some("CODE-3"));
    app.type_invite(cx, "https://third.example.org/team/i/CODE-4");
    app.join(cx);
    assert!(
        app.confirming(cx),
        "an unlisted instance is confirmed first"
    );
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    assert_eq!(
        app.opened.borrow()[5].0.server.as_str(),
        "https://third.example.org/team/"
    );
    assert_eq!(app.opened.borrow()[5].1.as_deref(), Some("CODE-4"));
    assert_eq!(app.entries(cx).len(), 3);
}

/// The 33rd instance is refused in the window, with its own words, and the list stays at 32.
#[gpui::test]
fn thirty_third_instance_refused_in_ui(cx: &mut TestAppContext) {
    let root = root();
    let app = open_manager(cx, &root, Arc::new(MemoryKeychain::new()));
    for n in 0..MAX_INSTANCES {
        app.type_address(cx, &format!("https://h{n}.example"));
        app.connect(cx);
        assert_eq!(app.error(cx), None, "instance {n}");
    }
    assert_eq!(app.entries(cx).len(), 32);
    app.type_address(cx, "https://one-too-many.example");
    app.connect(cx);
    assert_eq!(
        app.error(cx).as_deref(),
        Some(copy::ERROR_TOO_MANY.replace("{max}", "32").as_str())
    );
    assert_eq!(app.entries(cx).len(), 32);
    assert_eq!(
        app.opened.borrow().len(),
        32,
        "no window was asked for the refused one"
    );
    // An instance that is listed still opens at the cap.
    app.type_address(cx, "https://h7.example/");
    app.connect(cx);
    assert_eq!(app.error(cx), None);
    assert_eq!(app.opened.borrow().len(), 33);
}

/// From `forwarding.spec.ts` "isolates storage for two complete URLs on the same host": two complete URLs of one host
/// are two instances, with a data dir and a key each.
#[gpui::test]
fn two_instances_same_host_isolated(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let app = open_manager(cx, &root, kc.clone());
    app.type_address(cx, "https://h.test/team-a");
    app.connect(cx);
    app.type_address(cx, "https://h.test/team-b");
    app.connect(cx);
    assert_eq!(app.entries(cx), ["h.test/team-a/", "h.test/team-b/"]);
    let opened = app.opened.borrow();
    let (a, b) = (&opened[0].0, &opened[1].0);
    assert_ne!(a.id, b.id);
    assert_ne!(a.data_dir, b.data_dir);

    // Each opens its own store under its own key; what one holds the other cannot read.
    let mut store_a = open_store(a, kc.as_ref()).unwrap();
    let store_b = open_store(b, kc.as_ref()).unwrap();
    store_a.setting_put("secret", "only in a").unwrap();
    let has = |core: &dilla_core::client::ClientCore| {
        core.settings()
            .unwrap()
            .windows(9)
            .any(|w| w == b"only in a")
    };
    assert!(has(&store_a));
    assert!(!has(&store_b));
    assert_ne!(
        kc.get(&store_keychain_account(a).unwrap())
            .unwrap()
            .unwrap()
            .as_slice(),
        kc.get(&store_keychain_account(b).unwrap())
            .unwrap()
            .unwrap()
            .as_slice(),
    );
}

/// A removal deletes the instance's window, its data and its key, and a stale window never writes it back.
#[gpui::test]
fn removed_instance_not_resurrected(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let first = open_manager(cx, &root, kc.clone());
    for server in ["https://one.example", "https://two.example"] {
        first.type_address(cx, server);
        first.connect(cx);
    }
    // A key exists for instance 0, as it does once its client has started.
    let cfg0 = first.opened.borrow()[0].0.clone();
    drop(open_store(&cfg0, kc.as_ref()).unwrap());
    assert_eq!(kc.accounts().len(), 1);

    // A second manager window loads the list, then the first one removes instance 0.
    let second = open_manager(cx, &first.root, kc.clone());
    assert_eq!(second.entries(cx), ["one.example", "two.example"]);

    first
        .window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    assert!(first.confirming(cx));
    first
        .window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(first.entries(cx), ["two.example"]);
    assert_eq!(
        first.released.borrow().as_slice(),
        [InstanceId(0)],
        "its window and client are released first"
    );
    assert!(
        kc.accounts().is_empty(),
        "the key is deleted from the keychain"
    );
    assert!(!cfg0.data_dir.exists(), "the data is deleted");

    // The stale window connects a third address: the removed instance does not come back.
    second.type_address(cx, "https://three.example");
    second.connect(cx);
    assert_eq!(second.entries(cx), ["three.example", "two.example"]);
    let on_disk = Instances::load(&root).unwrap();
    let servers: Vec<_> = on_disk.list().iter().map(|c| label_of(&c.server)).collect();
    assert_eq!(servers, ["three.example", "two.example"]);
}

/// Delete asks first; Cancel keeps everything, and a refusal of the keychain keeps the instance and says so.
#[gpui::test]
fn remove_needs_a_confirmation(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let app = open_manager(cx, &root, kc);
    app.type_address(cx, "https://one.example");
    app.connect(cx);
    app.window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    assert!(app.confirming(cx));
    app.window
        .update(cx, |view, window, cx| view.cancel_confirmation(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(app.entries(cx), ["one.example"]);
    assert!(app.released.borrow().is_empty());
}

/// An open window holds its instance: removing it releases it first (the window and the client), and a second hold,
/// as another process's window would take, is refused while the first is open.
#[gpui::test]
fn an_open_instance_is_held_until_released(cx: &mut TestAppContext) {
    let root = root();
    let app = open_manager(cx, &root, Arc::new(MemoryKeychain::new()));
    app.type_address(cx, "https://one.example");
    app.connect(cx);
    let id = app.opened.borrow()[0].0.id;
    let instances = Instances::load(&root).unwrap();
    let guard = instances.hold(id).unwrap();
    assert!(matches!(
        instances.hold(id),
        Err(dilla_client::instances::InstanceError::InUse)
    ));
    // The manager's removal while another window holds it is refused with the in-use text.
    app.window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(app.entries(cx), ["one.example"], "a held instance stays");
    assert_eq!(app.error(cx).as_deref(), Some(copy::ERROR_IN_USE));
    drop(guard);
}

/// Keyboard: Tab runs the address field, Connect, the invite field, Join, and then the list, which is one tab stop that
/// Up, Down, Home and End rove, then the title bar's menu button.
#[gpui::test]
fn keyboard_instances_focus_order(cx: &mut TestAppContext) {
    let root = root();
    let app = open_manager(cx, &root, Arc::new(MemoryKeychain::new()));
    for server in [
        "https://a.example",
        "https://b.example",
        "https://c.example",
    ] {
        app.type_address(cx, server);
        app.connect(cx);
    }
    let [address, invite] = app.window.read_with(cx, |v, cx| v.field_focus(cx)).unwrap();
    let mut vcx = VisualTestContext::from_window(app.window.into(), cx);
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, _| address.is_focused(window)),
        "the address field starts focused"
    );
    let mut order = Vec::new();
    for _ in 0..9 {
        vcx.simulate_keystrokes("tab");
        let (a, i) =
            vcx.update(|window, _| (address.is_focused(window), invite.is_focused(window)));
        order.push(match (a, i) {
            (true, _) => "address",
            (_, true) => "invite",
            _ => "other",
        });
    }
    // Connect (a button), the invite field, Join (a button), the list's one stop, then back around.
    assert_eq!(order[..3], ["other", "invite", "other"], "{order:?}");
    assert_eq!(order[3], "other", "the list is one stop: {order:?}");
    // Then the title bar (manager.html's header comes before main): on Linux and Windows "☰ dilla" and the window's
    // three buttons; macOS has no stop (its name is plain text, the menu bar is the system's); then back around.
    let back = if cfg!(target_os = "macos") { 4 } else { 8 };
    assert!(
        order[4..back].iter().all(|o| *o == "other"),
        "the title bar: {order:?}"
    );
    assert_eq!(order[back], "address", "then back around: {order:?}");
}

/// Keyboard: the list is roving; Enter opens; Delete removes after a confirmation.
#[gpui::test]
fn keyboard_list_roves_opens_and_deletes(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let app = open_manager(cx, &root, kc);
    for server in [
        "https://a.example",
        "https://b.example",
        "https://c.example",
    ] {
        app.type_address(cx, server);
        app.connect(cx);
    }
    let before = app.opened.borrow().len();
    let mut vcx = VisualTestContext::from_window(app.window.into(), cx);
    // Focus the first row: tab to the list's stop.
    for _ in 0..4 {
        vcx.simulate_keystrokes("tab");
    }
    vcx.simulate_keystrokes("down down");
    vcx.simulate_keystrokes("enter");
    assert_eq!(app.opened.borrow().len(), before + 1);
    assert_eq!(
        app.opened.borrow()[before].0.server.as_str(),
        "https://c.example/",
        "Down twice, Enter opens the third"
    );
    vcx.simulate_keystrokes("home enter");
    assert_eq!(
        app.opened.borrow()[before + 1].0.server.as_str(),
        "https://a.example/"
    );
    vcx.simulate_keystrokes("end down enter");
    assert_eq!(
        app.opened.borrow()[before + 2].0.server.as_str(),
        "https://c.example/",
        "the list stops at its ends"
    );

    // Delete asks; Escape keeps it.
    vcx.simulate_keystrokes("up delete");
    assert!(app.confirming(&mut vcx));
    vcx.simulate_keystrokes("escape");
    assert!(!app.confirming(&mut vcx));
    assert_eq!(app.entries(&mut vcx).len(), 3);
}

/// From `shell.spec.ts` "closing a window keeps the client alive for background work": closing an instance's window
/// closes only the window. Its client keeps running and its hold stays, the manager takes the window's place, and
/// opening the instance again shows a window on the same client. Against a real dillad.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn closing_a_window_keeps_client_alive(cx: &mut TestAppContext) {
    use dilla_desktop::{Launch, windows};
    use std::time::{Duration, Instant};

    use support::world;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("t27-close", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "t27"));
    world::clear_session(&alice);
    let root = alice
        .cfg
        .data_dir
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    let launch = Launch::live(Some(root.clone()), alice.kc.clone());
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();

    cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
        .expect("the instance window opens");
    let id = alice.cfg.id;
    let started = Instant::now();
    let client = loop {
        cx.run_until_parked();
        if let Some(c) = cx.update(|cx| windows::running_client(cx, id)) {
            break c;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the client started"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(cx.windows().len(), 1);

    // Close the instance's window.
    let window = cx.windows()[0];
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let again = cx
        .update(|cx| windows::running_client(cx, id))
        .expect("the client survives its window");
    assert!(Rc::ptr_eq(&client, &again));
    assert_eq!(
        cx.windows().len(),
        1,
        "the manager takes the closed window's place"
    );
    // The instance is still held, so no other window or process opens it.
    let instances = Instances::load(&root).unwrap();
    assert!(matches!(
        instances.hold(id),
        Err(dilla_client::instances::InstanceError::InUse)
    ));

    // Opening it again shows a window on the same client.
    cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
        .unwrap();
    cx.run_until_parked();
    let third = cx.update(|cx| windows::running_client(cx, id)).unwrap();
    assert!(Rc::ptr_eq(&client, &third), "no second client was started");
    drop((client, again, third));
    cx.update(windows::release_all);
}

/// A window that still shows an instance whose id was removed and reused for another server opens nothing, and a
/// removal confirmed on it erases nothing: both carry the server the row showed, not just the id.
#[gpui::test]
fn a_stale_row_neither_opens_nor_erases_a_reused_id(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let stale = open_manager(cx, &root, kc.clone());
    stale.type_address(cx, "https://old.example");
    stale.connect(cx);
    let old = stale.opened.borrow()[0].0.clone();
    assert_eq!(stale.entries(cx), ["old.example"]);

    // Another window removes it and a new server takes the freed id.
    let mut other = Instances::load(&root).unwrap();
    other.remove(old.id).unwrap();
    let new = other
        .add(url::Url::parse("https://new.example/").unwrap())
        .unwrap();
    assert_eq!(new.id, old.id);
    drop(open_store(&new, kc.as_ref()).unwrap());

    // Opening the stale row opens nothing and says the list changed.
    let before = stale.opened.borrow().len();
    stale
        .window
        .update(cx, |view, window, cx| view.open_at(0, window, cx))
        .unwrap();
    assert_eq!(stale.opened.borrow().len(), before, "nothing was opened");
    assert_eq!(stale.error(cx).as_deref(), Some(copy::ERROR_CHANGED));
    // The window now shows the list as it is.
    assert_eq!(stale.entries(cx), ["new.example"]);

    // A removal asked on a row that went stale is refused too, with the key and data of the new instance untouched.
    let stale2 = open_manager(cx, &root, kc.clone());
    other.remove(new.id).unwrap();
    let newer = other
        .add(url::Url::parse("https://newer.example/").unwrap())
        .unwrap();
    drop(open_store(&newer, kc.as_ref()).unwrap());
    stale2
        .window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    // (stale2's row is the one it loaded, before the swap above: newer.example took the id after it loaded)
    let keys = kc.accounts().len();
    stale2
        .window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(stale2.error(cx).as_deref(), Some(copy::ERROR_CHANGED));
    assert!(stale2.released.borrow().is_empty(), "no window was closed");
    assert_eq!(kc.accounts().len(), keys, "no key was deleted");
    assert!(newer.data_dir.exists());
}

/// The removal waits for the released client to stop before it deletes anything, and gives up (keeping the data)
/// if the client never does.
#[gpui::test]
fn removal_waits_for_the_client_to_stop(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let app = open_manager(cx, &root, kc);
    app.type_address(cx, "https://one.example");
    app.connect(cx);
    let cfg = app.opened.borrow()[0].0.clone();
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    app.stop_after.set(3);
    app.window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    settle(cx, 10);
    assert!(
        app.polls.get() >= 4,
        "it asked again until the client had stopped"
    );
    assert!(app.entries(cx).is_empty());
    assert!(!cfg.data_dir.exists());

    // A client that never stops: the data stays and the window says the instance is in use.
    app.type_address(cx, "https://two.example");
    app.connect(cx);
    let two = app.opened.borrow()[1].0.clone();
    std::fs::create_dir_all(&two.data_dir).unwrap();
    app.stop_after.set(u32::MAX);
    app.window
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    // The wait is on the clock, not a burst of turns: nothing has given up before the time is up.
    settle(cx, 100);
    assert_eq!(app.error(cx), None, "still waiting after 10 s");
    settle(cx, 210);
    assert_eq!(app.error(cx).as_deref(), Some(copy::ERROR_REMOVING));
    assert_eq!(app.entries(cx), ["two.example"]);
    assert!(two.data_dir.exists());
}

/// Lets `steps` polls of 100 ms pass on the test executor, running everything that is ready after each.
fn settle(cx: &mut TestAppContext, steps: u32) {
    cx.run_until_parked();
    for _ in 0..steps {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
}

/// A keychain that refuses to delete refuses the removal before any window is closed.
#[gpui::test]
fn a_refusing_keychain_closes_no_window(cx: &mut TestAppContext) {
    let root = root();
    cx.update(dilla_desktop::install);
    let released: Released = Rc::default();
    let kc = Arc::new(MemoryKeychain::new());
    kc.refuse_deletes(true);
    let (r, rel) = (root.to_path_buf(), released.clone());
    let window = cx.add_window(move |window, cx| {
        let model = Manager::load(&r, kc, false);
        let host = Host {
            release: Rc::new(move |id, _| rel.borrow_mut().push(id)),
            held_here: Rc::new(|_, _| true),
            stopped: Rc::new(|_, _| true),
        };
        ManagerView::new(model, host, window, cx)
    });
    window
        .update(cx, |view, window, cx| {
            view.set_address("https://one.example", window, cx);
            view.connect_url(window, cx);
            view.ask_remove(0, cx);
            view.confirm(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let (error, entries) = window
        .read_with(cx, |v, _| (v.error().map(str::to_owned), v.entries().len()))
        .unwrap();
    assert_eq!(error.as_deref(), Some(copy::ERROR_KEYCHAIN));
    assert_eq!(entries, 1);
    assert!(released.borrow().is_empty(), "the window was left open");
}

/// A keychain that is gone for good: after its refusal the person can remove the instance and leave the key. Cancel leaves
/// both, and once the keychain works again the ordinary removal takes the key too.
#[gpui::test]
fn an_instance_can_go_without_its_key(cx: &mut TestAppContext) {
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let app = open_manager(cx, &root, kc.clone());
    for server in ["https://a.example", "https://b.example"] {
        app.type_address(cx, server);
        app.connect(cx);
    }
    let folders: Vec<_> = Instances::load(&root)
        .unwrap()
        .list()
        .iter()
        .map(|cfg| {
            drop(dilla_client::store::open_store(cfg, kc.as_ref()).unwrap());
            cfg.data_dir.clone()
        })
        .collect();
    let ask = |cx: &mut TestAppContext| {
        app.window
            .update(cx, |view, window, cx| {
                view.ask_remove(0, cx);
                view.confirm(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    };
    kc.refuse_deletes(true);
    ask(cx);
    app.window
        .update(cx, |view, window, cx| {
            assert!(view.confirming());
            view.cancel_confirmation(window, cx);
        })
        .unwrap();
    assert!(folders[0].exists());
    ask(cx);
    app.window
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    settle(cx, 3);
    assert_eq!(app.entries(cx), ["b.example"]);
    assert!(!folders[0].exists());
    assert_eq!(kc.accounts().len(), 2, "its key stays");

    kc.refuse_deletes(false);
    ask(cx);
    settle(cx, 3);
    assert!(app.entries(cx).is_empty());
    assert_eq!(kc.accounts().len(), 1);
}

/// Keyboard: Delete asks, and the confirmation removes the focused instance.
#[gpui::test]
fn keyboard_delete_then_confirm_removes(cx: &mut TestAppContext) {
    let root = root();
    let app = open_manager(cx, &root, Arc::new(MemoryKeychain::new()));
    for server in ["https://a.example", "https://b.example"] {
        app.type_address(cx, server);
        app.connect(cx);
    }
    let mut vcx = VisualTestContext::from_window(app.window.into(), cx);
    for _ in 0..4 {
        vcx.simulate_keystrokes("tab");
    }
    vcx.simulate_keystrokes("down delete");
    assert!(app.confirming(&mut vcx));
    app.window
        .update(&mut vcx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(app.entries(&mut vcx), ["a.example"]);
    assert_eq!(app.released.borrow().len(), 1);
}

/// The hold of a released instance stays until its client has stopped, and is then free again.
#[gpui::test]
fn a_released_hold_lasts_until_the_client_stopped(cx: &mut TestAppContext) {
    let root = root();
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    let guard = instances.hold(cfg.id).unwrap();
    let client: Rc<dyn std::any::Any> = Rc::new(());
    cx.update(|cx| {
        dilla_desktop::windows::retire_hold(cx, cfg.id, guard, Rc::downgrade(&client));
        assert!(dilla_desktop::windows::held_here(cx, cfg.id));
        assert!(!dilla_desktop::windows::stopped(cx, cfg.id));
    });
    assert!(
        matches!(
            instances.hold(cfg.id),
            Err(dilla_client::instances::InstanceError::InUse)
        ),
        "the old client is still running"
    );
    drop(client);
    assert!(cx.update(|cx| dilla_desktop::windows::stopped(cx, cfg.id)));
    instances.hold(cfg.id).expect("free once it stopped");
}

/// The invite code of a pasted invite reaches the instance's window, and a second start of the same instance waits
/// for the first.
#[gpui::test]
fn the_window_receives_the_invite_and_one_start_runs(cx: &mut TestAppContext) {
    use dilla_desktop::{AppView, Launch, windows};
    let root = root();
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    let launch = Launch::live(Some(root.to_path_buf()), Arc::new(MemoryKeychain::new()));
    cx.update(dilla_desktop::install);
    // The window's client start runs on a real OS thread ("dilla-client-start"); the deterministic scheduler must allow it.
    cx.executor().allow_parking();
    cx.update(|cx| windows::open_instance(cx, &launch, cfg.clone(), Some("CODE-9".into()), false))
        .expect("the window opens");
    let window = cx.windows()[0]
        .downcast::<AppView>()
        .expect("an app window");
    let invite = window
        .read_with(cx, |view, _| view.pending_invite().map(str::to_owned))
        .unwrap();
    assert_eq!(invite.as_deref(), Some("CODE-9"));
    assert_eq!(
        window.read_with(cx, |view, _| view.instance()).unwrap(),
        Some(cfg.id)
    );
    // Its client is starting: a second window's start must wait instead of starting another.
    assert!(cx.update(|cx| windows::is_starting(cx, cfg.id)));
    assert!(matches!(
        cx.update(|cx| windows::mark_starting(cx, cfg.id)),
        windows::Starting::Busy
    ));
    cx.update(windows::release_all);
}

/// A window closed while its client was still starting does not leave the instance "starting": the next window runs
/// its own start.
#[gpui::test]
fn a_window_closed_mid_start_lets_the_next_one_start(cx: &mut TestAppContext) {
    use dilla_desktop::{Launch, windows};
    let root = root();
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    let launch = Launch::live(Some(root.to_path_buf()), Arc::new(MemoryKeychain::new()));
    cx.update(dilla_desktop::install);
    cx.update(|cx| windows::open_instance(cx, &launch, cfg.clone(), None, false))
        .unwrap();
    assert!(cx.update(|cx| windows::is_starting(cx, cfg.id)));

    cx.windows()[0]
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    // The start itself (a thread) still runs to its end, but nothing keeps "starting" once it has: no stuck state.
    cx.executor().allow_parking();
    let began = std::time::Instant::now();
    while cx.update(|cx| windows::is_starting(cx, cfg.id)) {
        cx.run_until_parked();
        assert!(
            began.elapsed() < std::time::Duration::from_secs(60),
            "starting ended with the start"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    cx.update(|cx| windows::open_instance(cx, &launch, cfg.clone(), None, false))
        .unwrap();
    assert!(
        cx.update(|cx| windows::is_starting(cx, cfg.id)),
        "the reopened window started its own client"
    );
    cx.update(windows::release_all);
}

/// Removing an instance whose client is still starting completes: nothing is left held afterwards.
#[gpui::test]
fn removal_during_a_start_completes_and_frees_the_hold(cx: &mut TestAppContext) {
    use dilla_desktop::{Launch, windows};
    let root = root();
    let kc = Arc::new(MemoryKeychain::new());
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    let launch = Launch::live(Some(root.to_path_buf()), kc.clone());
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();
    let (r, k) = (root.to_path_buf(), kc.clone());
    let manager = cx.add_window(move |window, cx| {
        let host = Host {
            release: Rc::new(windows::release_instance_in),
            held_here: Rc::new(|id, cx| windows::held_here(cx, id)),
            stopped: Rc::new(|id, cx| windows::stopped(cx, id)),
        };
        ManagerView::new(Manager::load(&r, k, false), host, window, cx)
    });
    cx.update(|cx| windows::open_instance(cx, &launch, cfg.clone(), None, false))
        .unwrap();
    assert!(cx.update(|cx| windows::is_starting(cx, cfg.id)));

    manager
        .update(cx, |view, _, cx| view.ask_remove(0, cx))
        .unwrap();
    manager
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    let started = std::time::Instant::now();
    loop {
        settle(cx, 1);
        if manager
            .read_with(cx, |v, _| v.entries().is_empty())
            .unwrap()
        {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "removal finished"
        );
        // As long as `settle` moved the clock: the removal gives up after 30 s of it, and the start runs on a real
        // thread, which a busy machine makes slow.
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(
        manager
            .read_with(cx, |v, _| v.error().map(str::to_owned))
            .unwrap(),
        None
    );
    assert!(
        !cx.update(|cx| windows::held_here(cx, cfg.id)),
        "no hold is left behind"
    );
    // Free for anyone else: another window or process can hold it (it is no longer listed, but the lock is).
    Instances::load(&root)
        .unwrap()
        .hold(cfg.id)
        .expect("the hold was released");
}

/// Final review C1: the manager's Remove of an open instance runs the full release path. Its client lets go everywhere
/// (the create flows' attachment, the Sign-in section, every area), stops syncing and drops, so the removal finishes:
/// the data dir and the keychain entry are gone and nothing still holds the client. Against a real dillad.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn removing_an_open_instance_releases_its_client(cx: &mut TestAppContext) {
    use dilla_desktop::{AppView, Launch, windows};
    use std::time::{Duration, Instant};

    use support::world;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("c1-remove", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let alice = rt.block_on(world::sign_up(&host, &invite, "alice", "Alice", "c1"));
    world::clear_session(&alice);
    let root = alice
        .cfg
        .data_dir
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    let launch = Launch::live(Some(root.clone()), alice.kc.clone());
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();

    cx.update(|cx| windows::open_instance(cx, &launch, alice.cfg.clone(), None, false))
        .expect("the instance window opens");
    let id = alice.cfg.id;
    // The shell shows: every area that keeps the window's client (the create flows among them) has it.
    let started = Instant::now();
    let client = loop {
        cx.run_until_parked();
        // The compact start window hands its client to a workspace window: whichever instance window is open now.
        let screen = cx
            .windows()
            .iter()
            .filter_map(|w| w.downcast::<AppView>())
            .find_map(|w| w.read_with(cx, |v, _| v.screen_name()).ok())
            .unwrap_or("closed");
        if screen == "shell"
            && let Some(c) = cx.update(|cx| windows::running_client(cx, id))
        {
            break c;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the shell showed (the window shows {screen})"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let weak = Rc::downgrade(&client);
    drop(client);
    let account = store_keychain_account(&alice.cfg).unwrap();
    assert!(alice.kc.get(&account).unwrap().is_some());

    let manager = cx
        .update(|cx| windows::open_manager(cx, &launch, false))
        .expect("the manager opens");
    let index = manager
        .read_with(cx, |v, _| v.entries().iter().position(|e| e.id == id))
        .unwrap()
        .expect("the instance is listed");
    manager
        .update(cx, |view, _, cx| view.ask_remove(index, cx))
        .unwrap();
    manager
        .update(cx, |view, window, cx| view.confirm(window, cx))
        .unwrap();
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        let (listed, error) = manager
            .read_with(cx, |v, _| {
                (
                    v.entries().iter().any(|e| e.id == id),
                    v.error().map(str::to_owned),
                )
            })
            .unwrap();
        assert_eq!(error, None, "the removal did not give up");
        if !listed {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the removal finished"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(weak.strong_count(), 0, "nothing still holds the client");
    assert!(!alice.cfg.data_dir.exists(), "its store is gone");
    assert!(
        alice.kc.get(&account).unwrap().is_none(),
        "its keychain entry is gone"
    );
    assert!(!cx.update(|cx| windows::held_here(cx, id)));
    cx.update(windows::release_all);
}

/// From `shell.spec.ts` "closing a window keeps the client alive for background work", its close-to-tray part (GPUI
/// parity Package 5, beta.5 `window-all-closed` does not quit): with the tray up, closing the last window leaves the app
/// running with no window; the tray still offers "Your instances…" and "Quit Dilla", and its "Quit Dilla" quits.
#[gpui::test]
fn closing_the_last_window_keeps_the_app_in_the_tray(cx: &mut TestAppContext) {
    use dilla_desktop::native::NativeShell;
    use dilla_desktop::native::tray::{self, Recorder, Row, TrayEvent};

    let root = root();
    let launch =
        dilla_desktop::Launch::live(Some(root.to_path_buf()), Arc::new(MemoryKeychain::new()));
    let recorder = Recorder::default();
    cx.update(|cx| {
        dilla_desktop::install(cx);
        tray::install_sections(cx);
        tray::set_backend(Box::new(recorder.clone()), cx);
        NativeShell::set_background(true, cx);
        dilla_desktop::windows::open_manager(cx, &launch, false).expect("the manager opens");
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    let window = cx.windows()[0];
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty(), "no window");
    assert!(
        !cx.update(|cx| NativeShell::is_quitting(cx)),
        "the app stays in the tray"
    );
    let shown = recorder.0.borrow().last().cloned().unwrap();
    let quit = shown
        .rows
        .iter()
        .position(|r| matches!(r, Row::Action { label, .. } if label == tray::QUIT_DILLA))
        .expect("Quit Dilla");
    assert!(matches!(&shown.rows[0], Row::Action { label, .. } if label == tray::YOUR_INSTANCES));
    cx.update(|cx| {
        tray::handle(
            TrayEvent::Choose {
                generation: shown.generation,
                path: vec![quit],
            },
            cx,
        )
    });
    assert!(cx.update(|cx| NativeShell::is_quitting(cx)));
}

/// beta.5 picker.spec.ts "Connect closes the picker: exactly one window, the instance" (main.ts:522-526): opening an
/// instance from the manager closes the manager; the instance's window is the one window left.
#[gpui::test]
fn connect_closes_the_manager(cx: &mut TestAppContext) {
    use dilla_desktop::{AppView, Launch, windows};
    let root = root();
    let mut instances = Instances::load(&root).unwrap();
    let cfg = instances
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    let launch = Launch::live(Some(root.to_path_buf()), Arc::new(MemoryKeychain::new()));
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();
    cx.update(|cx| windows::open_manager(cx, &launch, false))
        .expect("the manager opens");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    cx.update(|cx| windows::open_from_manager(cx, &launch, cfg.clone(), None, false))
        .expect("the instance opens");
    cx.run_until_parked();
    let left = cx.windows();
    assert_eq!(
        left.len(),
        1,
        "one window: the instance replaced the manager"
    );
    assert!(left[0].downcast::<AppView>().is_some());
    cx.update(windows::release_all);
}

/// The data folder is behind a link that leads nowhere: the window says where it was. Try again has the keyboard and
/// starts the app only once the folder is there; Start fresh keeps the link and starts it at once.
#[cfg(unix)]
#[gpui::test]
fn a_missing_data_folder_has_a_page(cx: &mut TestAppContext) {
    use dilla_desktop::strings::t;
    let base = root();
    let (link, gone) = (base.join("Dilla"), base.join("drive"));
    std::os::unix::fs::symlink(&gone, &link).unwrap();
    let app = open_manager(cx, &link, Arc::new(MemoryKeychain::new()));
    let starts = Rc::new(Cell::new(0));
    let page = |cx: &mut TestAppContext| {
        let (root, starts) = (link.clone(), starts.clone());
        app.window
            .update(cx, |view, window, cx| {
                let again = Rc::new(move |_: &mut gpui::App| {
                    starts.set(starts.get() + 1);
                    Ok(())
                });
                view.look_for_folder(root, again, window, cx);
                window.activate_a11y_for_test();
                cx.notify();
            })
            .unwrap();
    };
    page(cx);
    let mut vcx = VisualTestContext::from_window(app.window.into(), cx);
    vcx.run_until_parked();
    let tree = vcx.update(|window, _| window.a11y_tree_update());
    let nodes = tree.expect("a tree").nodes;
    let names: Vec<_> = nodes.iter().filter_map(|(_, n)| n.label()).collect();
    let folder = gone.display().to_string();
    for said in [
        t("startup.dataFolderMissing.title"),
        &folder,
        t("startup.dataFolderMissing.help"),
        t("startup.dataFolderMissing.retry"),
        t("startup.dataFolderMissing.freshLabel"),
    ] {
        assert!(names.contains(&said), "{said:?} of {names:?}");
    }

    let press = |vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("enter");
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    };
    press(&mut vcx);
    assert_eq!(starts.get(), 0, "the folder is not there yet");
    std::fs::create_dir(&gone).unwrap();
    press(&mut vcx);
    assert_eq!(starts.get(), 1);

    std::fs::remove_dir(&gone).unwrap();
    vcx.simulate_keystrokes("tab");
    press(&mut vcx);
    assert_eq!(starts.get(), 2);
    let kept = std::fs::read_link(base.join("Dilla (link)")).unwrap();
    assert_eq!(kept, gone);
    assert!(link.symlink_metadata().is_err(), "a new folder has room");
}

/// The data folder was not there when the app started, and is there when a window is asked for: the app starts again, from
/// "Your instances" and from an instance. If it cannot, the instances of the folder are listed and open.
#[cfg(unix)]
#[gpui::test]
fn a_folder_that_came_back_is_opened(cx: &mut TestAppContext) {
    use dilla_desktop::{Launch, windows};
    thread_local!(static STARTS: Cell<(u32, bool)> = const { Cell::new((0, false)) });
    fn start_again(_: &mut gpui::App) -> std::io::Result<()> {
        let (starts, works) = STARTS.get();
        STARTS.set((starts + 1, works));
        works
            .then_some(())
            .ok_or(std::io::ErrorKind::NotFound.into())
    }
    let base = root();
    let (link, drive, away) = (base.join("Dilla"), base.join("drive"), base.join("away"));
    let cfg = Instances::load(&drive)
        .unwrap()
        .add(url::Url::parse("https://one.example/").unwrap())
        .unwrap();
    std::fs::rename(&drive, &away).unwrap();
    std::os::unix::fs::symlink(&drive, &link).unwrap();
    let mut launch = Launch::live(Some(link), Arc::new(MemoryKeychain::new()));
    launch.start_again = start_again;
    cx.update(dilla_desktop::install);
    cx.executor().allow_parking();
    std::fs::rename(&away, &drive).unwrap();

    STARTS.set((0, true));
    let manager = cx.update(|cx| windows::open_manager(cx, &launch, false));
    assert!(matches!(manager, Err(windows::OpenError::StartsAgain)));
    cx.update(|cx| windows::open_instance(cx, &launch, cfg.clone(), None, false))
        .expect("the app starts again");
    assert_eq!((STARTS.get().0, cx.windows().len()), (2, 0));

    STARTS.set((0, false));
    let manager = cx
        .update(|cx| windows::open_manager(cx, &launch, false))
        .expect("the manager opens");
    let listed = manager.read_with(cx, |view, _| view.entries()).unwrap();
    assert_eq!(listed.len(), 1);
    let app = cx.update(|cx| {
        windows::open_instance(cx, &launch, cfg, None, false).expect("the instance opens");
        cx.windows()
            .last()
            .unwrap()
            .downcast::<dilla_desktop::AppView>()
    });
    let app = app.expect("the instance's window").root(cx).unwrap();
    let real = drive.canonicalize().unwrap();
    app.read_with(cx, |a, _| assert_eq!(a.data_root(), Some(&*real)));
    assert_eq!(STARTS.get().0, 2);

    STARTS.set((0, true));
    let manager = cx.update(|cx| windows::open_manager(cx, &launch, false));
    assert!(manager.is_ok(), "the instance that runs is not ended");
    assert_eq!(STARTS.get().0, 0);
    cx.update(windows::release_all);
}
