//! Registering a window with the desktop's global menu (D4): which bus name and path hold its menu.
//!
//! - X11: the `_KDE_NET_WM_APPMENU_*` properties (what KWin's appmenu reads), set through Dilla's own x11rb connection
//!   (as `global_keys` has its own), plus `com.canonical.AppMenu.Registrar.RegisterWindow` while a registrar is present,
//!   for the other registrars that own that name (vala-appmenu on XFCE or MATE).
//! - Wayland: `org_kde_kwin_appmenu`, through the vendored gpui-pre-linux's `set_kde_appmenu_address`.
//!
//! Nothing here logs a window, a title, a path or a service name.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::protocol::xproto::{Atom, ConnectionExt as _, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use zbus::zvariant::ObjectPath;

use super::REGISTRAR;

/// The registrar's object (the same path on every implementation).
const REGISTRAR_PATH: &str = "/com/canonical/AppMenu/Registrar";

/// KDE's X11 properties: the service (bus name) and the object path of the window's menu.
const SERVICE_NAME: &str = "_KDE_NET_WM_APPMENU_SERVICE_NAME";
const OBJECT_PATH: &str = "_KDE_NET_WM_APPMENU_OBJECT_PATH";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The desktop knows where this window's menu is.
    Registered,
    /// No way to say it here: no native handle, or a compositor without KDE's appmenu.
    Unsupported,
    /// It should have worked and did not.
    Failed,
}

/// Dilla's own X connection for the properties (as `global_keys` has its own), opened on first use and kept in the
/// `GlobalMenu`. A connection that fails a request is dropped and opened again next time.
#[derive(Default)]
pub struct X11 {
    link: Option<(RustConnection, Atoms)>,
}

/// The interned atoms: the two properties' names and their type.
struct Atoms {
    service: Atom,
    path: Atom,
    utf8: Atom,
}

impl X11 {
    fn link(&mut self) -> Option<&(RustConnection, Atoms)> {
        if self.link.is_none() {
            let (conn, _) = x11rb::connect(None).ok()?;
            let atom = |name: &str| -> Option<Atom> {
                Some(
                    conn.intern_atom(false, name.as_bytes())
                        .ok()?
                        .reply()
                        .ok()?
                        .atom,
                )
            };
            let atoms = Atoms {
                service: atom(SERVICE_NAME)?,
                path: atom(OBJECT_PATH)?,
                utf8: atom("UTF8_STRING")?,
            };
            self.link = Some((conn, atoms));
        }
        self.link.as_ref()
    }

    /// Sets both properties on `xid` and waits for the server to accept them.
    fn set(&mut self, xid: u32, service: &str, path: &str) -> bool {
        let Some((conn, atoms)) = self.link() else {
            return false;
        };
        let [(_, service), (_, path)] = x11_properties(service, path);
        // Both requests go out before either answer is read: one round trip.
        let send = |atom: Atom, value: &str| {
            conn.change_property8(PropMode::REPLACE, xid, atom, atoms.utf8, value.as_bytes())
                .ok()
        };
        let done = {
            let (first, second) = (send(atoms.service, &service), send(atoms.path, &path));
            let first = first.is_some_and(|c| c.check().is_ok());
            let second = second.is_some_and(|c| c.check().is_ok());
            first && second
        };
        if !done {
            self.link = None;
        }
        done
    }
}

/// Pure, for tests: the property pairs set on X11.
pub fn x11_properties(service: &str, path: &str) -> [(&'static str, String); 2] {
    [
        (SERVICE_NAME, service.to_owned()),
        (OBJECT_PATH, path.to_owned()),
    ]
}

/// The window's X11 id, when it is an X11 window.
pub fn x11_window(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
        _ => None,
    }
}

/// From the window's raw handle: Xcb → X11 (properties, plus RegisterWindow if `registrar`); Wayland →
/// `gpui_linux::set_kde_appmenu_address`. Never logs the window or its title.
pub fn window(
    window: &Window,
    service: &str,
    path: &str,
    registrar: Option<&zbus::blocking::Connection>,
    x11: &mut X11,
) -> Outcome {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return Outcome::Unsupported;
    };
    if let RawWindowHandle::Wayland(wayland) = handle.as_raw() {
        // False: no appmenu manager (not KWin) or no such window.
        return if gpui_linux::set_kde_appmenu_address(wayland.surface, service, path) {
            Outcome::Registered
        } else {
            Outcome::Unsupported
        };
    }
    let Some(xid) = x11_window(window) else {
        return Outcome::Unsupported;
    };
    if !x11.set(xid, service, path) {
        return Outcome::Failed;
    }
    // Extra: a registrar that fails does not undo the properties.
    if let Some(conn) = registrar {
        x11_registrar_later(conn, xid, path);
    }
    Outcome::Registered
}

/// `RegisterWindow(xid, path)` on the registrar. Blocks until it answers.
pub fn x11_registrar(conn: &zbus::blocking::Connection, xid: u32, path: &str) -> zbus::Result<()> {
    let path = ObjectPath::try_from(path)?;
    conn.call_method(
        Some(REGISTRAR),
        REGISTRAR_PATH,
        Some(REGISTRAR),
        "RegisterWindow",
        &(xid, path),
    )?;
    Ok(())
}

/// [`x11_registrar`] on a thread of its own, so the UI thread never waits on the registrar. A failure is logged with a
/// fixed sentence.
pub fn x11_registrar_later(conn: &zbus::blocking::Connection, xid: u32, path: &str) {
    let (conn, path) = (conn.clone(), path.to_owned());
    let spawned = std::thread::Builder::new()
        .name("dilla-appmenu-register".to_owned())
        .spawn(move || {
            if x11_registrar(&conn, xid, &path).is_err() {
                log::warn!("dilla-desktop: the AppMenu registrar did not take a window");
            }
        });
    if spawned.is_err() {
        log::warn!("dilla-desktop: the AppMenu registrar did not take a window");
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, div};

    use super::*;

    #[test]
    fn x11_properties_name_the_service_and_path() {
        assert_eq!(
            x11_properties(":1.42", "/MenuBar/3"),
            [
                ("_KDE_NET_WM_APPMENU_SERVICE_NAME", ":1.42".to_owned()),
                ("_KDE_NET_WM_APPMENU_OBJECT_PATH", "/MenuBar/3".to_owned()),
            ]
        );
    }

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn no_handle_is_unsupported(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Blank);
        let (outcome, xid, shown) = window
            .update(cx, |_, window, cx| {
                let outcome =
                    super::window(window, ":1.42", "/MenuBar/1", None, &mut X11::default());
                (outcome, x11_window(window), super::super::shown(window, cx))
            })
            .unwrap();
        assert_eq!(outcome, Outcome::Unsupported);
        assert_eq!(xid, None);
        assert!(shown);
    }
}
