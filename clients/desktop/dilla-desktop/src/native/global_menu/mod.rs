//! Dilla's menu in KDE's Global Menu (and any other `com.canonical.AppMenu.Registrar`): the layout model, the
//! `com.canonical.dbusmenu` interface, and the session part: the bus connection, the registrar watch, the activation
//! pump and the rule for the title bar's menu button. Nothing here logs a label, a window or a path.
//!
//! zbus runs the interface on its own thread and never touches `App`. The registrar watcher is a thread of its own.
//! Both hand plain messages to two `cx.spawn` pumps on the UI thread (as `tray::install` does).

pub mod dbusmenu;
pub mod layout;
pub mod register;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::{Action, AnyWindowHandle, App, Global, Subscription, Task, Window, WindowId};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use dbusmenu::{Activation, DbusMenu, Snapshot};
use layout::{Ids, Node};

/// The registrar Qt and KDE look for (D5): its owner is "a global menu is running".
pub const REGISTRAR: &str = "com.canonical.AppMenu.Registrar";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// D5: whether the title bar draws the menu button. macOS has the system's menu bar and Windows has no global one. On
/// Linux the button gives way only when a registrar is present, the export is up and this window is registered: every
/// failure leaves the button.
pub fn menu_button_shown(
    platform: Platform,
    registrar_present: bool,
    exported: bool,
    registered: bool,
) -> bool {
    match platform {
        Platform::Mac => false,
        Platform::Windows => true,
        Platform::Linux => !(registrar_present && exported && registered),
    }
}

/// One window's place on the bus.
struct Registration {
    handle: AnyWindowHandle,
    slot: u32,
    path: String,
    /// The desktop knows this window's menu ([`register::Outcome::Registered`]).
    registered: bool,
    /// An X11 window's id, to register it again when a registrar appears.
    xid: Option<u32>,
}

/// The session's facts (a GPUI global, UI thread).
pub struct GlobalMenu {
    /// `None`: no bus, or the export failed.
    conn: Option<zbus::blocking::Connection>,
    snapshot: Arc<Mutex<Snapshot>>,
    actions: HashMap<i32, Box<dyn Action>>,
    /// One for the session, so a row keeps its id across rebuilds.
    ids: Ids,
    registrar: bool,
    windows: HashMap<WindowId, Registration>,
    next_slot: u32,
    events: Option<UnboundedSender<Activation>>,
    /// Dilla's own X connection for the windows' properties, opened on the first X11 window.
    x11: register::X11,
    _pumps: Vec<Task<()>>,
    _closed: Option<Subscription>,
}

impl Default for GlobalMenu {
    fn default() -> Self {
        Self {
            conn: None,
            snapshot: Arc::new(Mutex::new(Snapshot {
                revision: 0,
                root: empty_root(),
            })),
            actions: HashMap::new(),
            ids: Ids::default(),
            registrar: false,
            windows: HashMap::new(),
            next_slot: 0,
            events: None,
            x11: register::X11::default(),
            _pumps: Vec::new(),
            _closed: None,
        }
    }
}

impl Global for GlobalMenu {}

fn empty_root() -> Node {
    Node {
        id: 0,
        kind: layout::Kind::Submenu,
        label: String::new(),
        enabled: true,
        toggle: None,
        children: Vec::new(),
    }
}

/// Sends `name_has_owner(REGISTRAR)` once, then every change of that name's owner, as "a registrar is present". Blocks
/// until the connection closes or `tx` is dropped.
pub fn watch_registrar(
    conn: &zbus::blocking::Connection,
    tx: UnboundedSender<bool>,
) -> zbus::Result<()> {
    let proxy = zbus::blocking::fdo::DBusProxy::new(conn)?;
    // Subscribe first: a change between the query and the subscription would be lost.
    let changes = proxy.receive_name_owner_changed_with_args(&[(0, REGISTRAR)])?;
    let present = proxy.name_has_owner(REGISTRAR.try_into()?)?;
    if tx.send(present).is_err() {
        return Ok(());
    }
    for change in changes {
        let present = change.args()?.new_owner().is_some();
        if tx.send(present).is_err() {
            break;
        }
    }
    Ok(())
}

/// Called once by [`super::install`]: connects, watches the registrar, pumps activations.
pub fn install(cx: &mut App) {
    let mut menu = GlobalMenu::default();
    match zbus::blocking::Connection::session() {
        Ok(conn) => {
            let (events, mut activations) = unbounded_channel::<Activation>();
            let (registrar_tx, registrar) = unbounded_channel::<bool>();
            let watcher = conn.clone();
            let spawned = std::thread::Builder::new()
                .name("dilla-appmenu-watch".to_owned())
                .spawn(move || {
                    // A watch that ends (the bus dropped, a bad signal) leaves no registrar to trust: say it is gone,
                    // so the title bar gets its button back.
                    let ended = registrar_tx.clone();
                    let _ = watch_registrar(&watcher, registrar_tx);
                    let _ = ended.send(false);
                });
            if spawned.is_ok() {
                menu.conn = Some(conn);
                menu.events = Some(events);
                menu._pumps.push(cx.spawn(async move |cx| {
                    while let Some(activation) = activations.recv().await {
                        cx.update(|cx| activate(activation, cx));
                    }
                }));
                menu._pumps.push(follow_registrar(registrar, cx));
            } else {
                log::warn!("dilla-desktop: no global menu (the watch could not start)");
            }
        }
        Err(_) => log::warn!("dilla-desktop: no global menu (the session bus is unavailable)"),
    }
    menu._closed = Some(cx.on_window_closed(close_window));
    cx.set_global(menu);
    update(cx);
}

/// Applies each registrar message on the UI thread. The channel closing means the watcher is gone: no registrar.
fn follow_registrar(
    mut registrar: tokio::sync::mpsc::UnboundedReceiver<bool>,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        while let Some(present) = registrar.recv().await {
            cx.update(|cx| set_registrar(present, cx));
        }
        cx.update(|cx| set_registrar(false, cx));
    })
}

/// The menu changed (called by `menus::refresh`): rebuild. When the tree differs the revision goes up and every path
/// is told.
pub fn update(cx: &mut App) {
    if !cx.has_global::<GlobalMenu>() {
        return;
    }
    let menus = super::menus::menus(cx);
    let menu = cx.global_mut::<GlobalMenu>();
    let (root, actions) = layout::build(menus, &mut menu.ids);
    menu.actions = actions;
    let revision = {
        let mut snapshot = menu.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if snapshot.root == root {
            return;
        }
        snapshot.revision += 1;
        snapshot.root = root;
        snapshot.revision
    };
    if let Some(conn) = &menu.conn {
        for window in menu.windows.values().filter(|w| !w.path.is_empty()) {
            let _ = conn.emit_signal(
                None::<&str>,
                window.path.as_str(),
                "com.canonical.dbusmenu",
                "LayoutUpdated",
                &(revision, 0i32),
            );
        }
    }
}

/// The session is up and `window` is not attached yet: a render asks, then defers [`attach`].
pub fn wants_attach(window: &Window, cx: &App) -> bool {
    cx.try_global::<GlobalMenu>().is_some_and(|menu| {
        menu.conn.is_some()
            && !menu
                .windows
                .contains_key(&window.window_handle().window_id())
    })
}

/// A session for tests, with no bus work. `exported` stands for a live export (a peer-to-peer connection);
/// `registered` is the window the desktop knows.
#[cfg(test)]
pub(crate) fn fake(
    registrar: bool,
    exported: bool,
    registered: Option<AnyWindowHandle>,
) -> GlobalMenu {
    let mut menu = GlobalMenu {
        registrar,
        conn: exported.then(|| p2p().0),
        ..GlobalMenu::default()
    };
    if let Some(handle) = registered {
        menu.windows.insert(
            handle.window_id(),
            Registration {
                handle,
                slot: 1,
                path: "/MenuBar/1".to_owned(),
                registered: true,
                xid: None,
            },
        );
    }
    menu
}

/// Two ends of an in-process peer-to-peer D-Bus connection: an object server without any bus.
#[cfg(test)]
pub(crate) fn p2p() -> (zbus::blocking::Connection, zbus::blocking::Connection) {
    let (a, b) = zbus::connection::socket::Channel::pair();
    let guid = zbus::Guid::generate();
    let end = |socket| {
        zbus::blocking::connection::Builder::authenticated_socket(socket, guid.clone())
            .unwrap()
            .p2p()
            .build()
            .unwrap()
    };
    (end(a), end(b))
}

/// Serves `window`'s path (`/MenuBar/<slot>`) and registers it with the desktop, once per window.
pub fn attach(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let id = handle.window_id();
    let Some(menu) = cx.try_global::<GlobalMenu>() else {
        return;
    };
    if menu.windows.contains_key(&id) {
        return;
    }
    let (Some(conn), Some(events)) = (menu.conn.clone(), menu.events.clone()) else {
        return;
    };
    let snapshot = menu.snapshot.clone();
    let slot = menu.next_slot + 1;
    let path = format!("/MenuBar/{slot}");
    let served = conn.object_server().at(
        path.as_str(),
        DbusMenu {
            snapshot,
            slot,
            events,
        },
    );
    if !matches!(served, Ok(true)) {
        log::warn!("dilla-desktop: a window was not exported to the global menu");
        // Remember the failure, so a render does not try (and log) again: the button stays. The slot is spent, so no
        // later window shares it.
        let menu = cx.global_mut::<GlobalMenu>();
        menu.next_slot = slot;
        menu.windows.insert(
            id,
            Registration {
                handle,
                slot,
                path: String::new(),
                registered: false,
                xid: None,
            },
        );
        return;
    }
    let menu = cx.global_mut::<GlobalMenu>();
    menu.next_slot = slot;
    // The service is the connection's unique name (D4); a connection without one (never on a bus) registers nothing.
    let outcome = match conn.unique_name() {
        Some(service) => register::window(
            window,
            service.as_str(),
            &path,
            menu.registrar.then_some(&conn),
            &mut menu.x11,
        ),
        None => register::Outcome::Failed,
    };
    if outcome == register::Outcome::Failed {
        log::warn!("dilla-desktop: a window was not registered with the global menu");
    }
    let registered = matches!(outcome, register::Outcome::Registered);
    menu.windows.insert(
        id,
        Registration {
            handle,
            slot,
            path,
            registered,
            xid: register::x11_window(window),
        },
    );
    if registered {
        // The title bar asks `shown` again.
        window.refresh();
    }
}

/// Whether `window` draws its menu button now.
pub fn shown(window: &Window, cx: &App) -> bool {
    let Some(menu) = cx.try_global::<GlobalMenu>() else {
        return menu_button_shown(Platform::current(), false, false, false);
    };
    let registered = menu
        .windows
        .get(&window.window_handle().window_id())
        .is_some_and(|w| w.registered);
    menu_button_shown(
        Platform::current(),
        menu.registrar,
        menu.conn.is_some(),
        registered,
    )
}

/// An activation from the bus: runs the row's action in its window. One that names an unknown window or row, or that
/// was checked against an older layout, does nothing.
fn activate(a: Activation, cx: &mut App) {
    let Some(menu) = cx.try_global::<GlobalMenu>() else {
        return;
    };
    let current = menu
        .snapshot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .revision;
    if a.revision != current {
        return;
    }
    let Some(handle) = menu
        .windows
        .values()
        .find(|w| w.slot == a.slot && !w.path.is_empty())
        .map(|w| w.handle)
    else {
        return;
    };
    let Some(action) = menu.actions.get(&a.id).map(|action| action.boxed_clone()) else {
        return;
    };
    // The row's window is the target of a window action (Minimize, Zoom, Close, Full Screen), not the active one: on
    // Wayland none is active while the shell's popup holds the keyboard. The action takes it as it runs; a click that
    // finds no handler leaves it, so it is cleared once the dispatch has run.
    cx.set_global(super::menus::MenuTarget(Some(handle)));
    // `dispatch_action` defers itself, so this is safe even inside the window's own dispatch.
    let _ = handle.update(cx, |_, window, cx| window.dispatch_action(action, cx));
    cx.defer(|cx| cx.set_global(super::menus::MenuTarget(None)));
}

/// The registrar appeared or went: remember it and let every window's title bar ask [`shown`] again. One that appears
/// is told about every registered X11 window (`RegisterWindow`, off the UI thread).
pub(crate) fn set_registrar(present: bool, cx: &mut App) {
    let handles: Vec<AnyWindowHandle> = {
        let menu = cx.global_mut::<GlobalMenu>();
        menu.registrar = present;
        if present && let Some(conn) = &menu.conn {
            for window in menu.windows.values().filter(|w| w.registered) {
                if let Some(xid) = window.xid {
                    register::x11_registrar_later(conn, xid, &window.path);
                }
            }
        }
        menu.windows.values().map(|w| w.handle).collect()
    };
    for handle in handles {
        let _ = handle.update(cx, |_, window, _| window.refresh());
    }
}

/// A window closed: its path and entry go.
fn close_window(cx: &mut App, id: WindowId) {
    let Some(menu) = cx.try_global::<GlobalMenu>() else {
        return;
    };
    let conn = menu.conn.clone();
    let Some(window) = cx.global_mut::<GlobalMenu>().windows.remove(&id) else {
        return;
    };
    // A window whose export failed has no path to remove.
    if let Some(conn) = conn.filter(|_| !window.path.is_empty()) {
        let _ = conn
            .object_server()
            .remove::<DbusMenu, _>(window.path.as_str());
    }
}

#[cfg(test)]
mod tests {
    use gpui::InteractiveElement;
    use gpui::{Context, FocusHandle, Focusable, IntoElement, Render, TestAppContext, div};

    use super::*;

    gpui::actions!(global_menu_session_test, [Probe]);

    #[test]
    fn the_menu_button_rule() {
        for registrar in [false, true] {
            for exported in [false, true] {
                for registered in [false, true] {
                    let shown =
                        |platform| menu_button_shown(platform, registrar, exported, registered);
                    assert!(!shown(Platform::Mac));
                    assert!(shown(Platform::Windows));
                    assert_eq!(
                        shown(Platform::Linux),
                        !(registrar && exported && registered)
                    );
                }
            }
        }
        assert!(!menu_button_shown(Platform::Linux, true, true, true));
    }

    struct Root {
        hit: bool,
        focus: FocusHandle,
    }

    impl Focusable for Root {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &Probe, _, _| this.hit = true))
        }
    }

    #[gpui::test]
    fn the_watch_ending_brings_the_button_back(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded_channel::<bool>();
        let _pump = cx.update(|cx| {
            cx.set_global(GlobalMenu::default());
            follow_registrar(rx, cx)
        });
        tx.send(true).unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.global::<GlobalMenu>().registrar));
        drop(tx);
        cx.run_until_parked();
        let registrar = cx.update(|cx| cx.global::<GlobalMenu>().registrar);
        assert!(!registrar);
        assert!(menu_button_shown(Platform::Linux, registrar, true, true));
    }

    #[gpui::test]
    fn no_bus_keeps_the_button(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        let shown_now = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| shown(window, cx))
                .unwrap()
        };
        assert!(shown_now(cx));
        cx.update(|cx| cx.set_global(GlobalMenu::default()));
        assert!(shown_now(cx));
    }

    #[gpui::test]
    fn an_activation_dispatches_in_its_window(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        let handle: AnyWindowHandle = window.into();
        window
            .update(cx, |root, window, cx| window.focus(&root.focus, cx))
            .unwrap();
        cx.update(|cx| {
            let mut menu = GlobalMenu::default();
            menu.actions.insert(7, Box::new(Probe));
            menu.windows.insert(
                handle.window_id(),
                Registration {
                    handle,
                    slot: 1,
                    path: "/MenuBar/1".to_owned(),
                    registered: false,
                    xid: None,
                },
            );
            menu.snapshot.lock().unwrap().revision = 3;
            cx.set_global(menu);
        });
        let hit = |cx: &mut TestAppContext| window.read_with(cx, |root, _| root.hit).unwrap();
        let send = |cx: &mut TestAppContext, slot, id, revision| {
            cx.update(|cx| activate(Activation { slot, id, revision }, cx));
            cx.run_until_parked();
        };

        send(cx, 2, 7, 3); // an unknown slot
        send(cx, 1, 8, 3); // an unknown id
        send(cx, 1, 7, 2); // a stale revision
        assert!(!hit(cx));

        send(cx, 1, 7, 3);
        assert!(hit(cx));
    }

    /// A Window or View row names its own window: with none active (Wayland, the shell's popup holding the keyboard) it
    /// still acts there, and the target does not outlive the click.
    #[gpui::test]
    fn a_window_row_acts_on_its_window_without_an_active_one(cx: &mut TestAppContext) {
        use super::super::menus::{MenuTarget, ToggleFullScreen, on_window};
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        let handle: AnyWindowHandle = window.into();
        window
            .update(cx, |root, window, cx| window.focus(&root.focus, cx))
            .unwrap();
        cx.update(|cx| {
            cx.on_action(|_: &ToggleFullScreen, cx| on_window(cx, |w, _| w.toggle_fullscreen()));
            assert!(cx.active_window().is_none());
            let mut menu = GlobalMenu::default();
            menu.actions.insert(9, Box::new(ToggleFullScreen));
            menu.windows.insert(
                handle.window_id(),
                Registration {
                    handle,
                    slot: 1,
                    path: "/MenuBar/1".to_owned(),
                    registered: false,
                    xid: None,
                },
            );
            cx.set_global(menu);
            activate(
                Activation {
                    slot: 1,
                    id: 9,
                    revision: 0,
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert!(
            window
                .update(cx, |_, window, _| window.is_fullscreen())
                .unwrap()
        );
        assert!(cx.update(|cx| cx.global::<MenuTarget>().0.is_none()));
    }

    /// A session on `conn`, as `install` makes one.
    fn on(conn: &zbus::blocking::Connection) -> GlobalMenu {
        GlobalMenu {
            conn: Some(conn.clone()),
            events: Some(unbounded_channel().0),
            ..GlobalMenu::default()
        }
    }

    fn served(conn: &zbus::blocking::Connection, path: &str) -> bool {
        conn.object_server().interface::<_, DbusMenu>(path).is_ok()
    }

    #[gpui::test]
    fn attach_serves_one_path_per_window(cx: &mut TestAppContext) {
        let (conn, _peer) = p2p();
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        cx.update(|cx| cx.set_global(on(&conn)));
        for _ in 0..2 {
            window
                .update(cx, |_, window, cx| attach(window, cx))
                .unwrap();
        }
        let id = window.window_id();
        cx.update(|cx| {
            let menu = cx.global::<GlobalMenu>();
            assert_eq!(menu.windows.len(), 1, "one entry per window");
            assert_eq!(menu.next_slot, 1, "one slot per window");
            let entry = &menu.windows[&id];
            assert_eq!(entry.path, "/MenuBar/1");
            assert!(
                !entry.registered,
                "a p2p connection has no unique name, so registering returns Failed"
            );
        });
        assert!(served(&conn, "/MenuBar/1"));
        assert!(!served(&conn, "/MenuBar/2"));
        let shown_now = window
            .update(cx, |_, window, cx| shown(window, cx))
            .unwrap();
        assert!(shown_now);
        cx.update(|cx| set_registrar(true, cx));
        let shown_now = window
            .update(cx, |_, window, cx| shown(window, cx))
            .unwrap();
        assert!(shown_now, "a registrar alone does not hide the button");
    }

    /// A failed export is attempted once: later renders do not ask to attach again, and the button stays.
    #[gpui::test]
    fn a_failed_export_is_attempted_once(cx: &mut TestAppContext) {
        let (conn, _peer) = p2p();
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        // The path is taken already, so serving it fails.
        conn.object_server()
            .at(
                "/MenuBar/1",
                DbusMenu {
                    snapshot: Arc::new(Mutex::new(Snapshot {
                        revision: 0,
                        root: empty_root(),
                    })),
                    slot: 9,
                    events: unbounded_channel().0,
                },
            )
            .unwrap();
        cx.update(|cx| cx.set_global(on(&conn)));
        let wants = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| wants_attach(window, cx))
                .unwrap()
        };
        assert!(wants(cx));
        window
            .update(cx, |_, window, cx| attach(window, cx))
            .unwrap();
        assert!(!wants(cx), "the failure is remembered");
        assert!(
            window
                .update(cx, |_, window, cx| shown(window, cx))
                .unwrap()
        );
        cx.update(|cx| set_registrar(true, cx));
        assert!(
            window
                .update(cx, |_, window, cx| shown(window, cx))
                .unwrap(),
            "the button stays"
        );
        let id = window.window_id();
        cx.update(|cx| close_window(cx, id));
        assert!(cx.update(|cx| cx.global::<GlobalMenu>().windows.is_empty()));
        assert!(served(&conn, "/MenuBar/1"), "the other owner's path stays");

        // A second window after the failure gets its own slot, and its activations reach it.
        let second = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        second
            .update(cx, |root, window, cx| {
                window.focus(&root.focus, cx);
                attach(window, cx)
            })
            .unwrap();
        let slot = cx.update(|cx| cx.global::<GlobalMenu>().windows[&second.window_id()].slot);
        assert_eq!(slot, 2, "the failed window's slot is not reused");
        cx.update(|cx| {
            let menu = cx.global_mut::<GlobalMenu>();
            menu.actions.insert(7, Box::new(Probe));
            // The failed window's record is back, as a render after the failure leaves it.
            menu.windows.insert(
                id,
                Registration {
                    handle: window.into(),
                    slot: 1,
                    path: String::new(),
                    registered: false,
                    xid: None,
                },
            );
            let revision = menu.snapshot.lock().unwrap().revision;
            activate(
                Activation {
                    slot: 1,
                    id: 7,
                    revision,
                },
                cx,
            );
            activate(
                Activation {
                    slot: 2,
                    id: 7,
                    revision,
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert!(
            !window.read_with(cx, |root, _| root.hit).unwrap(),
            "slot 1 names no live path"
        );
        assert!(second.read_with(cx, |root, _| root.hit).unwrap());
    }

    #[gpui::test]
    fn close_window_drops_the_path_and_the_entry(cx: &mut TestAppContext) {
        let (conn, _peer) = p2p();
        let window = cx.add_window(|_, cx| Root {
            hit: false,
            focus: cx.focus_handle(),
        });
        cx.update(|cx| cx.set_global(on(&conn)));
        window
            .update(cx, |_, window, cx| attach(window, cx))
            .unwrap();
        assert!(served(&conn, "/MenuBar/1"));
        let id = window.window_id();
        for _ in 0..2 {
            cx.update(|cx| close_window(cx, id));
            assert!(cx.update(|cx| cx.global::<GlobalMenu>().windows.is_empty()));
            assert!(!served(&conn, "/MenuBar/1"));
        }
    }

    #[gpui::test]
    fn a_change_bumps_the_revision_once(cx: &mut TestAppContext) {
        let revision = |cx: &mut TestAppContext| {
            cx.update(|cx| cx.global::<GlobalMenu>().snapshot.lock().unwrap().revision)
        };
        cx.update(|cx| {
            crate::native::tray::install_sections(cx);
            cx.set_global(GlobalMenu::default());
            update(cx);
        });
        let first = revision(cx);
        cx.update(update);
        assert_eq!(revision(cx), first, "the same tree keeps the revision");

        cx.update(|cx| {
            crate::native::NativeShell::add_tray_section(
                crate::native::TraySection::new(crate::native::TraySlot::Update, |_| {
                    vec![crate::native::TrayItem::action("A new row", |_| {})]
                }),
                cx,
            );
            update(cx);
        });
        assert_eq!(revision(cx), first + 1);
        cx.update(update);
        assert_eq!(revision(cx), first + 1);
    }
}
