# Global menu on KDE, F10, and no ☰ on macOS — Plan

> For agentic workers: REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.
> Branch `fix/global-menu`, cut from `origin/main` (30279a622). The builder copies this file to
> `docs/superpowers/plans/2026-12-18-global-menu.md` in the first commit.

**Goal:**
- On macOS the title bar has no ☰. The system menu bar already has every row.
- On Linux and Windows, F10 opens the same menu as ☰.
- On KDE Plasma, Dilla's menu shows in the Global Menu (Wayland and X11), and ☰ is hidden while that service is
  running. It comes back as soon as the service goes away.

**Architecture:**
- **One menu tree.** `native::menus::menus(cx)` is the single source. `set_menus` (macOS), the Windows popup, the drawn
  `ActionMenu`, and the new dbusmenu export all read it.
- **New Linux-only module `native/global_menu/`.** It has three parts:
  - a pure layout model (`layout.rs`): `Vec<gpui::Menu>` → a dbusmenu node tree plus an action table;
  - a zbus 5 `com.canonical.dbusmenu` interface (`dbusmenu.rs`), served at `/MenuBar/<n>`, one path per registered
    window;
  - a session part (`mod.rs`). It owns the bus connection, watches the `com.canonical.AppMenu.Registrar` name, pumps
    activations to the UI thread, and keeps a `GlobalMenu` global with the visibility facts.
- **Window registration** (`register.rs`):
  - X11: the `_KDE_NET_WM_APPMENU_*` properties through x11rb, plus `RegisterWindow` on the registrar;
  - Wayland: `org_kde_kwin_appmenu`, through a small patch to vendored `gpui-pre-linux` that adds one public function.
- **The rule for ☰** is a pure function. The title bars (the shell's top bar and the instances manager) ask it on
  each render.

**Tech Stack:**
- Rust and GPUI 0.3.12 (vendored);
- zbus 5.19 (blocking API, already a direct dependency);
- x11rb 0.13 (already direct);
- wayland-protocols-plasma 0.3.12 (`appmenu`, already in the lock and built with `client` by gpui-pre-linux);
- `dbus-run-session` for the one private-bus test.

**Spec:** none. The decisions below are the spec.

## Decisions

Jonas, 2026-12-18:

- **D1. macOS has no in-app ☰.**
  - The shell's ☰ button goes.
  - The instances manager's "☰ dilla" becomes plain "dilla" text: no button role and no tab stop.
  - The top bar's left inset goes from 112 px to **80 px**. That is beta.5 manager.css's darwin inset, the same as
    `manager_bar_left(true)`: the traffic lights end at 66 px, and 14 px of space follow.
  - The macOS half of `native/popup_menu.rs` has no caller left, so it becomes Windows-only (no dead code under
    clippy).
- **D2. F10 on Linux and Windows** runs the same `press_window_menu` as ☰: the OS popup on Windows, the drawn
  `ActionMenu` on Linux. Focus returns as it does today (`set_window_menu`).
  - F10 works even while ☰ is hidden on KDE. It stays the keyboard way into the menu.
  - Nothing is bound on macOS.
  - Windows: `translate_accelerator` already hands `WM_SYSKEYDOWN` F10 to GPUI, and a bound key returns 0, so the
    system menu-bar mode does not start. This is a manual check.
- **D3. The dbusmenu export.**
  - The tree is `native::menus::menus(cx)`, the same one `set_menus` and ☰ use. The Edit menu's OS actions are
    dispatched to the window's focused element, as the popup does.
  - Disabled rows are sent with `enabled=false`, not dropped. This differs from the drawn menu.
  - Checked rows carry `toggle-type=checkmark` and `toggle-state`.
  - Submenus carry `children-display=submenu`.
  - `_` is doubled, because dbusmenu reads `_` as a mnemonic (as `tray.rs` `escape` does).
  - The Services menu is macOS-only, so it never appears here.
  - Ids are assigned depth first, root 0, on every rebuild. An `Event` maps the id against the current action table.
    A stale Dilla-menu row carries its tray `generation`, so `tray::choose` already ignores it.
  - Each `native::menus::refresh` rebuilds the layout. When the tree differs, the revision goes up and
    `LayoutUpdated(rev, 0)` is sent on every path.
- **D4. Window registration.**
  - Bus name: the connection's **unique name**. No well-known name is owned, so nothing clashes with the single-instance
    handover.
  - Object path: `/MenuBar/<n>`, one per registered window, so an activation names its window.
  - Which windows: the workspace window (the shell) and the instances manager, the two windows that draw ☰. The compact
    sign-in and start windows have no menu and are not registered.
  - **X11:** set `_KDE_NET_WM_APPMENU_SERVICE_NAME` and `_KDE_NET_WM_APPMENU_OBJECT_PATH` (UTF8_STRING) on the window
    through Dilla's own x11rb connection. This is what KWin's appmenu reads.
    - Also call `com.canonical.AppMenu.Registrar.RegisterWindow(xid, path)` while a registrar is present, and again
      whenever one appears.
    - **Why both:** the properties are KDE's native path. `RegisterWindow` serves the other registrars that own the
      same name (vala-appmenu on XFCE or MATE), so hiding ☰ whenever a registrar is present is always backed by a
      registration.
  - **Wayland:** `org_kde_kwin_appmenu_manager.create(surface)` then `set_address(unique_name, path)`.
  - **Rejected alternative:** creating the protocol object in the app from GPUI's raw handles
    (`Backend::from_foreign_display` and a second event queue). It needs no vendor change, but it puts `unsafe` FFI and a
    second reader of GPUI's Wayland socket in the app.
- **D5. When ☰ is hidden.**
  - `menu_button_shown(platform, registrar_present, exported, registered)` is:
    - `false` on macOS;
    - `true` on Windows;
    - on Linux, `!(registrar_present && exported && registered)`.
  - The registrar's presence is the owner of **`com.canonical.AppMenu.Registrar`**, which Qt also checks to decide
    whether to use a global menu. It is read once at start, then followed live through `NameOwnerChanged`.
  - Dilla does not use `org.kde.kappmenu` as the signal. kded owns it whenever its appmenu module is loaded, whether or
    not a Global Menu widget is shown. On this machine (Plasma 6.8.4) kded owns both names, and plasmashell owns
    `org.kde.kappmenuview`.
  - If the export or a registration fails, or the bus is missing, ☰ stays. No window is ever left without a menu.
  - While ☰ is hidden on Linux, the top bar's left inset is TopBar.css's 14 px (`left_inset` gets a `menu_button`
    argument). The manager's title bar shows "dilla" without the glyph.
- **D6. Fixtures and tests never start the session part.** `global_menu::install` runs from `native::install`, which
  only the shipping binary calls (`main.rs:184`). A fixture with `DILLA_AUTOMATION_WINDOW_CONTROLS` on Linux therefore
  still draws ☰.

## Global Constraints

- **Logging.**
  - Log nothing that names a window, a title, or a menu label: no `{:?}` of a `Menu`, a node, or a label.
  - The global-menu warnings are fixed sentences, for example
    `dilla-desktop: no global menu (the export failed)` or `dilla-desktop: a window was not registered with the global
    menu`. Add the error only when it is a zbus, x11rb or Wayland error kind. Never add a path argument built from
    window data.
- **Strings.**
  - Every user-visible string goes through `clients/desktop/strings/*.ts` →
    `scripts/gen-gpui-strings.mjs` → `strings.rs`. This plan adds **none**.
  - The menu labels are today's literals in `native/menus.rs`.
  - "Dilla menu" stays the existing `MENU` constant.
- **Accessibility.** Wherever ☰ is shown, it keeps `Role::Button`, the name "Dilla menu", `aria_expanded`,
  `HasPopup::Menu` and `tab_index(0)`. Where it is hidden, it is removed from the tree, not drawn invisible: no stray
  tab stop and no unnamed node.
- **Goldens.**
  - No Linux reference is shot with window controls: `parity/references/linux/**` comes from fixtures with
    `controls: false`, and `DILLA_AUTOMATION_WINDOW_CONTROLS` is set only by `parity/tests/harness.rs:360`, which is
    macOS-only.
  - So no golden is re-shot. Each task that touches the title bar confirms this with
    `grep -rn WINDOW_CONTROLS clients/desktop --include=*.rs`.
  - `macos_header_clears_the_traffic_lights` must still pass at the 80 px inset (dilla-MacBook, headless).
  - `a_bar_without_the_inset_is_under_the_traffic_lights` is unchanged.
- **Vendor changes** are marked `DILLA PATCH` and described in `core/vendor/README.md` under the crate's section. The
  vendor directory is outside the workspace, so fmt and clippy do not touch it: keep it tidy by hand.
- **Commits.**
  - Each commit is `git commit -s --only <paths>`, listing exactly the task's files.
  - Each commit message ends with the session's attribution lines.
  - Run `cargo fmt` on the task's own files only.
- **CI before push** (memory: fast local check): fmt, clippy on `dilla-desktop`, the task's tests,
  `node scripts/check-ci-workflow.test.mjs` when the workflow changes, and the docs checks.

## Review Focus

- **D-Bus wire shape.** `GetLayout` returns `(u(ia{sv}av))`, with each child a variant holding `(ia{sv}av)`. Property
  names and types:
  - `label` s;
  - `enabled` b;
  - `visible` b;
  - `type` s = `separator`;
  - `toggle-type` s = `checkmark`;
  - `toggle-state` i;
  - `children-display` s = `submenu`.
- **Threading.** zbus methods run on zbus's executor thread and never touch `App`. They read an `Arc<Mutex<Snapshot>>`
  of plain data and send `(window_slot, id)` over an unbounded channel. A `cx.spawn` pump dispatches on the UI thread,
  the way `tray::install` does.
- **Lifetimes.**
  - A closed window's path is removed from the object server.
  - Its Wayland appmenu object is released before its surface (the window `Drop`, beside `kde_blur`).
  - X11 properties die with the window.
- **The fallback rule.** Every failure path leaves `menu_button_shown == true`. Review each `?` and `.ok()` in
  `global_menu` with that question.
- **Vendor patch scope.** One new public function in gpui-pre-linux, one optional global, one per-window field.
  Nothing in gpui-pre.

---


## Manual checks for Jonas

A release build on this machine, and the X11 session from SDDM's session menu.

1. **KDE Wayland, Global Menu widget in the panel.** Open Dilla.
   - The panel shows Dilla, Edit, View and Window.
   - Dilla → "Your instances…" opens the manager.
   - "Start Dilla at login" toggles, and its check follows.
   - Edit → Copy copies a selected message's text into the composer's clipboard, and the focus stays in the field.
   - View → Toggle Full Screen works.
   - The window's top bar has no ☰, and the brand sits 14 px in.
2. **KDE Wayland, the instances manager focused.** The panel shows the same menus, and its title bar reads "dilla"
   without ☰.
3. **Remove the Global Menu widget** (Edit Mode → remove), Dilla still running. The ☰ may stay hidden: it follows
   who owns `com.canonical.AppMenu.Registrar`, and kded's appmenu module keeps owning it whatever the widget does.
   - Run `busctl --user list | grep AppMenu` and record whether the registrar is still owned.
   - Disable the module ("Application menus" in System Settings → Background Services): the registrar goes, and the ☰
     comes back in both windows within a second, with no restart. Record what happens.
   - Add the widget (or re-enable the module) again: ☰ hides again, and the panel shows Dilla's menu.
4. **KDE X11 session.** Repeat 1 and 3. `xprop _KDE_NET_WM_APPMENU_OBJECT_PATH` on the Dilla window shows
   `/MenuBar/<n>`.
5. **A change while open.** Toggle "Start Dilla at login" from the tray. The Global Menu's check follows
   (LayoutUpdated).
6. **F10** (Wayland, X11 and Windows).
   - Put the focus in the composer and press F10: the menu opens.
   - Escape closes it, and the caret is back in the composer.
   - On Windows, F10 opens the native popup, and no system menu-bar mode is left behind (the next Alt key press acts
     normally).
7. **GNOME (or Plasma without kded's appmenu).** ☰ is shown and works. F10 works.
8. **macOS (dilla-mbp).** No ☰. The brand clears the traffic lights. The menu bar works as before. F10 does nothing.
