//! The dbusmenu export, the registrar watch, `RegisterWindow` and the session's `LayoutUpdated` over a real bus. It
//! claims a well-known name, so it runs only on a private session bus: `dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p dilla-desktop --test global_menu_bus`.
//! Without `DILLA_PRIVATE_BUS=1` it skips itself, and never touches the user's own bus.
#![cfg(target_os = "linux")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_desktop::native::global_menu::dbusmenu::{Activation, DbusMenu, LayoutItem, Snapshot};
use dilla_desktop::native::global_menu::layout::{Ids, build};
use dilla_desktop::native::global_menu::register::x11_registrar;
use dilla_desktop::native::global_menu::{self, REGISTRAR, watch_registrar};
use dilla_desktop::native::{NativeShell, TrayItem, TraySection, TraySlot};
use gpui::{Context, IntoElement, Menu, MenuItem, Render, TestAppContext, Window, div};
use tokio::sync::mpsc::unbounded_channel;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::{MatchRule, message};

gpui::actions!(global_menu_bus_test, [One, Two]);

const TIMEOUT: Duration = Duration::from_secs(2);

fn tree() -> dilla_desktop::native::global_menu::layout::Node {
    let menus = vec![Menu::new("Dilla").items([
        MenuItem::action("Your instances", One),
        MenuItem::action("Quit", Two),
    ])];
    build(menus, &mut Ids::default()).0
}

fn recv<T>(rx: &mut tokio::sync::mpsc::UnboundedReceiver<T>) -> Option<T> {
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        if let Ok(v) = rx.try_recv() {
            return Some(v);
        }
        if std::time::Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A registrar that records each `RegisterWindow`.
struct FakeRegistrar {
    calls: std::sync::mpsc::Sender<(u32, String)>,
}

#[zbus::interface(name = "com.canonical.AppMenu.Registrar")]
impl FakeRegistrar {
    fn register_window(&self, window_id: u32, menu_object_path: ObjectPath<'_>) {
        let _ = self.calls.send((window_id, menu_object_path.to_string()));
    }
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

// One test, in order: its parts claim the same well-known name and watch the same path.
#[gpui::test]
fn the_menu_and_the_registrar_over_a_private_bus(cx: &mut TestAppContext) {
    if std::env::var("DILLA_PRIVATE_BUS").as_deref() != Ok("1") {
        eprintln!("skipped: DILLA_PRIVATE_BUS=1 not set (needs a private session bus)");
        return;
    }

    // A, the app's side.
    let app = Connection::session().unwrap();
    let snapshot = Arc::new(Mutex::new(Snapshot {
        revision: 1,
        root: tree(),
    }));
    let (events, mut activations) = unbounded_channel::<Activation>();
    assert!(
        app.object_server()
            .at(
                "/MenuBar/1",
                DbusMenu {
                    snapshot: snapshot.clone(),
                    slot: 1,
                    events
                }
            )
            .unwrap()
    );

    // B, a client of A's menu.
    let client = Connection::session().unwrap();
    let name = app.unique_name().unwrap().to_string();
    let proxy = Proxy::new(&client, name, "/MenuBar/1", "com.canonical.dbusmenu").unwrap();
    let mut updates = proxy.receive_signal("LayoutUpdated").unwrap();

    let reply = proxy
        .call_method("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
        .unwrap();
    assert_eq!(
        reply.body().signature().to_string(),
        "(u(ia{sv}av))",
        "two out-args: u and (ia{{sv}}av)"
    );
    let (revision, root): (u32, LayoutItem) = reply.body().deserialize().unwrap();
    assert_eq!(revision, 1);
    let labels: Vec<String> = root.children[0..1]
        .iter()
        .flat_map(|menu| {
            let menu: Value = menu.try_clone().unwrap().into();
            let (_, _, children): (
                i32,
                std::collections::HashMap<String, OwnedValue>,
                Vec<OwnedValue>,
            ) = menu.try_into().unwrap();
            children
        })
        .map(|row| {
            let row: Value = row.try_clone().unwrap().into();
            let (_, props, _): (
                i32,
                std::collections::HashMap<String, OwnedValue>,
                Vec<OwnedValue>,
            ) = row.try_into().unwrap();
            props["label"].downcast_ref::<&str>().unwrap().to_owned()
        })
        .collect();
    assert_eq!(labels, ["Your instances", "Quit"]);

    // A click arrives on A's channel.
    let id = {
        let snapshot = snapshot.lock().unwrap();
        snapshot.root.children[0].children[1].id
    };
    proxy
        .call_method("Event", &(id, "clicked", Value::I32(0), 0u32))
        .unwrap();
    assert_eq!(
        recv(&mut activations),
        Some(Activation {
            slot: 1,
            id,
            revision: 1
        })
    );

    // The registrar watch on A.
    let (tx, mut present) = unbounded_channel::<bool>();
    let watcher = app.clone();
    std::thread::spawn(move || {
        let _ = watch_registrar(&watcher, tx);
    });
    assert_eq!(recv(&mut present), Some(false));
    let registrar = Connection::session().unwrap();
    registrar.request_name(REGISTRAR).unwrap();
    assert_eq!(recv(&mut present), Some(true));
    registrar.release_name(REGISTRAR).unwrap();
    assert_eq!(recv(&mut present), Some(false));

    // A revision bump reaches the client.
    snapshot.lock().unwrap().revision = 2;
    app.emit_signal(
        None::<&str>,
        "/MenuBar/1",
        "com.canonical.dbusmenu",
        "LayoutUpdated",
        &(2u32, 0i32),
    )
    .unwrap();
    let (seen_tx, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(signal) = updates.next() {
            let body: (u32, i32) = signal.body().deserialize().unwrap();
            let _ = seen_tx.send(body);
        }
    });
    assert_eq!(seen.recv_timeout(TIMEOUT).unwrap(), (2, 0));

    // RegisterWindow reaches a registrar (C).
    let (calls_tx, calls) = std::sync::mpsc::channel();
    let registrar = Connection::session().unwrap();
    assert!(
        registrar
            .object_server()
            .at(
                "/com/canonical/AppMenu/Registrar",
                FakeRegistrar { calls: calls_tx }
            )
            .unwrap()
    );
    registrar.request_name(REGISTRAR).unwrap();
    x11_registrar(&app, 0x1234, "/MenuBar/1").unwrap();
    assert_eq!(
        calls.recv_timeout(TIMEOUT).unwrap(),
        (0x1234, "/MenuBar/1".to_owned())
    );
    registrar.release_name(REGISTRAR).unwrap();

    // The session's own update path: a menu change sends LayoutUpdated on an attached window's path.
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .interface("com.canonical.dbusmenu")
        .unwrap()
        .member("LayoutUpdated")
        .unwrap()
        .path("/MenuBar/1")
        .unwrap()
        .build();
    let signals = MessageIterator::for_match_rule(rule, &client, None).unwrap();
    cx.update(|cx| {
        dilla_desktop::native::tray::install_sections(cx);
        global_menu::install(cx);
    });
    let window = cx.add_window(|_, _| Blank);
    window
        .update(cx, |_, window, cx| global_menu::attach(window, cx))
        .unwrap();
    let (layout_tx, layout) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(Ok(signal)) = signals.into_iter().next() {
            let body: (u32, i32) = signal.body().deserialize().unwrap();
            let _ = layout_tx.send(body);
        }
    });
    cx.update(|cx| {
        NativeShell::add_tray_section(
            TraySection::new(TraySlot::Update, |_| {
                vec![TrayItem::action("A new row", |_| {})]
            }),
            cx,
        );
        global_menu::update(cx);
    });
    assert_eq!(layout.recv_timeout(TIMEOUT).unwrap(), (2, 0));
}
