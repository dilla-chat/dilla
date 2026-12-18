# Seasonal snow: recon notes (2026-12-18)

Spec: /tmp/claude-1000/s/733882895697/scratchpad/snow/unz/docs/superpowers/specs/2026-12-18-seasonal-snow-design.md

gpui source: vendored, not git. `Cargo.toml:68-80` patches `gpui-pre`, `gpui-pre-linux`, `gpui-pre-wgpu`,
`gpui-pre-apple`, `gpui-pre-windows` (all 0.3.12) to `core/vendor/*`. macOS window code is the registry crate
`~/.cargo/registry/src/index.crates.io-*/gpui-pre-macos-0.3.12` (not vendored).

## 1. Window position during a move

Chain: `clients/desktop/dilla-desktop/src/app.rs:1924` `cx.observe_window_bounds` -> registered in
`core/vendor/gpui-pre/src/app/context.rs:403` -> fired by `Window::bounds_changed`
(`core/vendor/gpui-pre/src/window.rs:3014-3024`, also calls `refresh()`), which the platform's `on_moved`
(`window.rs:2141-2149`) and `on_resize` (`window.rs:2132`) callbacks call.

### X11 (`core/vendor/gpui-pre-linux/src/linux/x11/`)
- `client.rs:1036-1051`: every `ConfigureNotify` -> `X11Window::set_bounds`.
- `window.rs:1293-1331`: same size -> `state.bounds = bounds` (origin taken) and `callbacks.moved` fires
  (`window.rs:1328`). A size change keeps the old origin ("contains wrong values").
- `bounds()` returns that state (`window.rs:1388`).
- WM-driven move and `start_window_move` are the same thing on X11: `start_window_move` (`window.rs:1832`) sends
  `_NET_WM_MOVERESIZE` (`window.rs:1010-1045`), so the WM runs the move either way and the client learns positions
  from the WM's synthetic ConfigureNotify (ICCCM 4.1.5: a reparenting WM must send one per move). gpui does not
  check `send_event`, so it takes them. KWin/Mutter/xfwm send them live. The client gets no pointer motion during
  the WM's grab (the WM ungrabs/grabs the pointer, `window.rs:1013`), which does not matter here.
- Caveat to confirm in a session: a real (non-synthetic) ConfigureNotify for a reparented window carries
  parent-relative coords; it is only sent on a size change, which gpui already ignores for origin.
- Verdict: live, observers fire per motion step. Shake works.

### Wayland (`core/vendor/gpui-pre-linux/src/linux/wayland/`)
- `window.rs:623`: `bounds: options.bounds` at creation; the only later writer is `set_size_and_scale`
  (`window.rs:1517-1530`), size only. `bounds()` (`window.rs:1722`) therefore returns the origin the app passed at
  open (dilla: the saved bounds), forever.
- `on_moved` (`window.rs:1997`) stores the callback; nothing in wayland/ ever calls it (grep `callbacks.moved`:
  only the setter). So no bounds observer fires on a move; resize observers do.
- `start_window_move` (`window.rs:2098-2104`) is `xdg_toplevel.move(seat, serial)`: the compositor takes the pointer
  grab; KWin and Mutter send `wl_pointer.leave` at grab start, so the client gets no motion during the move.
- Globals bound (`client.rs:270-316`): xdg_wm_base (<=6), activation, cursor-shape, primary-selection, viewporter,
  fractional-scale, xdg-decoration, layer-shell, `org_kde_kwin_blur_manager` (the only plasma protocol,
  `client.rs:80,311`), background-effects, text-input, gestures, xdg-dialog, system-bell. None gives a position.
- xdg_toplevel has no position event (none of xdg-shell v6 does).
- KDE options (from `wayland-protocols-plasma-0.3.12`):
  - `plasma-shell.xml`: `org_kde_plasma_surface.set_position` is a request only; no position event.
  - `plasma-window-management.xml:281` `org_kde_plasma_window.geometry` "in absolute coordinates", sent whenever
    the geometry changes. gpui does not bind it.
  - **Probe on this machine (KDE Plasma 6, Wayland, wayland-1):** an unprivileged client binds
    `org_kde_plasma_window_management` v21 and gets `geometry` + `app_id` for every window (17 windows listed).
    Probe: /tmp/claude-1000/s/733882895697/scratchpad/snow-probe (`./target/debug/snow-probe <secs>`). Not
    checked: whether geometry streams live during an interactive drag (needs a human to drag a window while it runs
    for ~15 s; KWin's frameGeometryChanged drives it, so likely yes).
  - Using it would mean: a second Wayland connection in dilla (precedent: `native/idle.rs`, deps at
    `dilla-desktop/Cargo.toml:102-106`), finding our own window among all windows (pid + app_id + title), and
    receiving every other window's app_id/title/geometry. That is a privacy-relevant read of the desktop, and it is
    KWin-only (GNOME has nothing). Jonas decision, not a default.
- GNOME/Mutter: no protocol at all. Running with `WAYLAND_DISPLAY` unset forces XWayland (gpui picks the backend
  from the environment), where X11 rules apply; not something to ship for snow.
- Side finding: `keep_bounds` (app.rs:1919-1958) on Wayland saves the stale launch origin. Harmless (Wayland ignores
  a requested position) but the saved x/y are meaningless there.

### dilla's title bar
- Client-side decorations on Linux and Windows: `dilla-desktop/src/lib.rs:296-299`
  (`WindowDecorations::Client` when not macOS), `windows.rs:599`.
- Drag: `screens/titlebar.rs:697-708` (`window_control_area(Drag)` + `on_mouse_down` -> `drag_press` ->
  `window.start_window_move()`), compact chrome `titlebar.rs:722-733`; `OS_CAPTION` (`titlebar.rs:288`) = Windows,
  where HTCAPTION moves the window and the press propagates.

### Windows / macOS
- Windows: `gpui-pre-windows/src/events.rs:98` `WM_MOVE` -> `handle_move_msg` (`events.rs:172-203`) sets origin and
  fires `moved`. `WM_MOVE` arrives during the modal move loop, and gpui keeps a `SetTimer` running in that loop
  (`events.rs:101-102,277-299`) so frames continue. Live.
- macOS: `gpui-pre-macos-0.3.12/src/window.rs:450` `windowDidMove:` -> `window_did_move` (`window.rs:3153-3161`)
  fires `moved`. `start_window_move` = `performWindowDragWithEvent:` (`window.rs:2259-2270`). AppKit posts
  windowDidMove during the drag on current macOS; confirm the rate on dilla-mbp (may be coalesced).

### Conclusion
- Shake as specified: X11 (any WM), Windows, macOS (rate to confirm).
- Wayland KDE: not through gpui. Possible only via org_kde_plasma_window_management on a side connection
  (works unprivileged here; live rate unverified; privacy decision).
- Wayland GNOME: impossible. Build brush + command only, as the spec says.
- Implementation hint: watch the delta of `window.bounds().origin` in a `observe_window_bounds` callback with a
  timestamp; ignore events where size changed. On Wayland no event arrives, so the shake simply never triggers;
  gate the feature text/tests on the session type (`WAYLAND_DISPLAY` set = gpui's Wayland backend) rather than
  guessing.

## 2. One layer above everything

How dilla draws over things:
- Window root: `AppView::render` (`app.rs:1967-2050`): `div` with `self.body.cached(..)`, then the call's
  `video_layer` (its own view), then `self.top.cached(absolute size_full)`. `top` = quit overlay, a11y announcer,
  `ToastHost`, focus probe (`app.rs:2189-2203`). None of these is deferred.
- Dialogs/popovers/menus use gpui `deferred(...)` (23 sites) with priorities: settings frame 8
  (`dilla-desktop-ui/src/components/settings/frame.rs:840`), dialog 10 (`components/dialog.rs:701`), search
  palette 10 (`screens/search/mod.rs:55,785`), `POPOVER_PRIORITY` 20 (`components/mod.rs:68`), action menu 5 by
  default (`action_menu.rs:191,609`), voice layers 6-7 (`screens/voice/menu.rs:60-64`), tooltip box 2
  (`components/tooltip.rs:108`). gpui `.tooltip()` is used 25 times as well.
- gpui paint order (`core/vendor/gpui-pre/src/window.rs:4058-4075`): root tree, then all deferred draws sorted by
  priority across nesting rounds (`paint_deferred_draws` / `deferred_draw_traversal_order`, `window.rs:4269-4316`,
  one global stable sort), then gpui's prompt OR drag preview OR tooltip.
- Proposal: a `SnowLayer` view (own entity, like `VideoLayer` in `screens/voice/layer.rs`) added as the last child of
  `AppView`'s root, rendering `deferred(canvas(prepaint, paint).absolute().inset_0()).with_priority(SNOW_PRIORITY)`
  with `SNOW_PRIORITY = usize::MAX` (or a named const well above 20). It paints after every dialog, popover and
  menu. Only gpui's own tooltip / drag preview / prompt paint above it (acceptable; or move dilla's 25 `.tooltip()`
  users later). Only in main windows (the root `AppView`), so the overlay and secondary windows have none.
- Per-frame cost: the layer asks for frames with `window.request_animation_frame()` from its own render/paint;
  that notifies `current_view()` (`window.rs:2953-2956`) = the snow view; `body` and `top` stay cached exactly as
  with the video layer ("only the video redraws", `voice/layer.rs:1-9`). Draw all flakes with `paint_quad`
  (circles = rounded quads) or one `paint_path` per pile, in one paint closure; keep flake/pile buffers in the view
  (no per-frame allocation).
- Hit testing: `canvas` (`core/vendor/gpui-pre/src/elements/canvas.rs`) never inserts a hitbox and has no
  listeners. A `div` inserts one only when `should_insert_hitbox` is true (`elements/div.rs:2465-2485`: listeners,
  hover style, cursor, id-tracked focus, scroll, `occlude`, window control). So `deferred(canvas(..).absolute()
  .inset_0())` with nothing else blocks no hover, click or scroll; hit test only sees hitboxes
  (`window.rs:1169-1185`). Do not give the wrapper an `.id()` plus hover/cursor styles.
- Focus: no `track_focus`, no key context -> not a focus stop; `focus_next` walks only focus handles.
- A11y: a node needs an id and a role (`core/vendor/gpui-pre/src/element.rs:110-115,430`); canvas's `a11y_role` is
  the default `None`. dilla's tree is AccessKit's (`clients/desktop/parity/src/a11y.rs:1-11`, lint at `:279`), so
  the canvas adds nothing. Add a test in the a11y suite that the node count is equal with snow on/off.
- Reduced motion: `cx.reduce_motion()` (`core/vendor/gpui-pre/src/app.rs:1405`), set by
  `dilla-desktop/src/motion.rs:139-152` from the Appearance choice (System/On/Off); helpers in
  `dilla-desktop-ui/src/motion.rs` (pure `*_at` fns, "asks for a frame only while drawn and unfinished",
  `motion.rs:10-13`). Frame pattern: `window.request_animation_frame()` (e.g. `screens/timeline.rs:2705`,
  `screens/voice/mod.rs:3733`). Hidden windows get no frames (gpui stops them, `dilla-desktop-ui/src/motion.rs:12-13`).

## 3. Ledge bounds without measuring every frame

Existing patterns:
- `dilla-desktop/src/automation.rs:185-199` `bounds_probe`: `canvas(|bounds, window, _| map.insert(..))
  .absolute().top_0().left_0().size_full()`, records painted bounds in prepaint.
- `screens/channel_list.rs:491`, `screens/titlebar.rs:436` (`reminders::note_bell`): same trick for one element.
- `screens/messages/selection.rs:514-560` `Geometry`: rows/covers/menus recorded by canvases each draw, cleared in
  `begin_frame()` called from the owning view's render (`messages/ui.rs:745`, `timeline.rs:2651`); rows carry
  `window.content_mask().bounds` as clip (`selection.rs:1157-1170`); `covers` (`:517-520,737-746`) and `menus`
  (`:523-526,750-760`) record boxes drawn over text "at paint, so only what is shown counts".
- `screens/voice/layer.rs`: the best template. `VideoSlot::prepaint` (`:779-822`) pushes `{owner:
  window.current_view(), bounds, mask: window.content_mask()}` into a per-window store; `begin(window, owner)`
  (`:188-195`) drops an owner's slots when that view draws again; `child`/`clear` (`:260-288`) drop all when the
  shell is not the screen; the layer reads them in its own prepaint/paint.

The cached-view trap: `AppView` draws `body`/`top` cached, and other views are cached too. A reused view's elements
do not prepaint again (gpui `reuse_prepaint`), so "not painted this frame -> dropped" would drop every ledge on each
snow frame. Use owner-scoped lifetime, as the video layer does:
- `ledge(id, kind)` = a zero-cost `canvas(prepaint: register, paint: no-op).absolute().inset_0()` child of the
  composer / avatar / embed / voice panel / dialog. Prepaint writes `Ledge { owner: window.current_view(), key:
  ElementId, bounds, clip: window.content_mask().bounds, layer }` into `Rc<RefCell<Ledges>>` (per window, via
  `crate::per_window` like LayerState).
- Each owner view calls `ledges::begin(window, owner)` at the top of its render (owners are few: shell panels,
  timeline/log, voice panel, dialogs).
- Change detection: compare against the previous entry for `key`; same bounds -> keep pile; moved -> throw the
  pile as loose snow and start empty. Writes only happen when the owner redraws, so a quiet window does no work.
- Removed: owner redraws without it (begin dropped it, nothing re-added) -> pile thrown; owner gone (screen change,
  view released) -> clear on `child(false)` and on `cx.observe_release`/`WeakEntity::upgrade` failure at the snow
  layer's paint. Off screen: top edge outside `clip` (scrolled out) or outside the viewport -> not a ledge.
- Read the store in the snow layer's **paint**, not prepaint: deferred draws of later nesting rounds (a popover in
  a dialog) prepaint after round 1 (`window.rs:4189-4266`), but all prepaints finish before any paint.
- Covered: give each ledge a `layer` (0 for in-tree; the deferred priority for one inside a dialog/popover, passed
  by the component that knows it, e.g. dialog 10, popover 20) and have dialogs/popovers/menus/full-screen tile also
  register an "occluder" rect (they are ledges anyway). A ledge's top strip intersecting an occluder of a higher
  layer is suppressed and its pile thrown. Same idea as selection's `covers`/`menus`.
- Free space above (spec "maximum is that space"): cap height by `ledge.top - clip.top` at least; true "free space"
  against neighbouring content needs the component to pass it (no cheap generic answer).

## 4. Spec versus code

- `9e3afec`: exists, commit "Profile pictures and server icons ... alpha.41 (#268)" of 2026-12-16; ancestor of
  main, but main is now `30279a622` (alpha.43, #272). Spec base is two days stale (alpha.42/43 batch and the settings
  redesign branch since).
- Command palette: Ctrl+K search palette (`screens/search/mod.rs`, `screens/search/providers.rs`). Not registrable:
  "Actions" is a fixed array of 3 (`providers.rs:321-370`: settings, mute, dm) mapped to a `Navigate` enum. Adding
  "Shake off the snow" = new array entry gated on "it snows" + a `Navigate` variant; small.
- Appearance: `screens/user_settings/appearance.rs` has 2 rows (density `:147`, motion `:166`; Theme removed per
  redesign decision 4, `docs/superpowers/specs/2026-12-17-settings-redesign-design.md:25`). Room for a third row;
  `components/toggle.rs` exists. Conflict: the spec says "stored with the other local appearance settings (not
  synced)", but density and reduced motion are synced profile keys (`dilla-client/src/features/sync.rs:35,304,
  942-944`, `state/profile.rs:55,98`). There are no local appearance settings; store it device-local in
  `dilla_client::prefs::Prefs::app` (as `SavedBounds`, app.rs:1934-1940), with the "notice shown" flag.
- Toast: text only, one slot per window, 2 kinds (`dilla-desktop-ui/src/components/toast.rs:95-145`, `ToastHost`
  `:147`). No action button. "Turn off" needs a new toast variant (and focus/a11y for its button) or a different
  surface.
- Own share full in the stage: detectable. `ui.fullscreen: Option<TileFullscreen>` (`screens/voice/mod.rs:438`,
  drawn at `:4401-4434`, priority FULL_SCREEN_VIEW) with its `StreamKey`; own device via `own_device`
  (`mod.rs:4723`). There is also `focused: Option<TileKey>` (`mod.rs:342`) if "full in the stage" means the focused
  tile; spec wording should say which.
- Bug-report window recording: does not exist (no recording code; diagnostics only copies text,
  `screens/diagnostics/section.rs`). Drop the condition or mark it future.
- Battery saver: gpui has it, dilla does not use it. `cx.power_mode()` (`core/vendor/gpui-pre/src/app.rs:1863`)
  -> `PowerMode::LowPower`; Linux via power-profiles-daemon "power-saver" (`gpui-pre-linux/src/linux/power.rs`),
  Windows and macOS platform impls exist. No public change observer (`app.rs:1194-1202` only updates the field):
  read it per frame/resume.
- Unfocused time: trackable. `cx.observe_window_activation` at `app.rs:292-299` already, plus
  `window.is_window_active()`; store an `inactive_since: Option<Instant>` and a 30 s timer.
- Minimised/hidden: gpui stops frames for hidden windows; the layer simply gets none.
