# Voice overlay: who is speaking, over your game

Status: approved by Jonas 2026-12-15 ("Yes, go ahead"). Short design (a modest project).

## Intent

While Jonas plays a game, he wants to see who in his Dilla call is talking without leaving the game. That is how
Discord's in-game overlay works ("Only active voice just as discord"). The overlay is watch-only: it shows the people
speaking right now and nothing to click.

## Goals

- A small panel over other apps, games included, that lists only the people speaking right now in the call you are in.
- It never takes focus, the keyboard or the mouse. Clicks go through to the game, and push to talk keeps working.
- It works on Linux (KDE, Hyprland, Sway and other wlroots compositors), Windows and macOS.

## Non-goals

- Interacting from the overlay: no mute, deafen, volume, chat, notifications or messages.
- Detecting games. The overlay does not know what is running underneath.
- GNOME on Wayland, which has no layer-shell protocol. The setting shows as unavailable there, with the reason.

## Anti-goals (a failure even if it works)

- Injecting into game processes (DLL or Vulkan-layer hooks). Anti-cheat systems flag it. It is ruled out.
- An overlay that steals focus or keystrokes mid-game, or drops push-to-talk presses.
- Anything drawn when nobody is speaking: an empty box or a border sitting over the game.

## Approaches considered

1. **A native overlay window from the app (chosen).** Each platform's own window type, kept on top and passing all input
   through:
   - Linux Wayland: a wlr-layer-shell surface on the overlay layer, keyboard interactivity `None`, with an empty input
     region. GPUI already has `WindowKind::LayerShell` and `set_input_region` (core/vendor/gpui-pre,
     gpui-pre-linux/src/linux/wayland/layer_shell.rs).
   - Windows: a topmost, layered, click-through window that is never activated (`WS_EX_TOPMOST | WS_EX_LAYERED |
     WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`). It draws over borderless-windowed games, not over
     exclusive fullscreen.
   - macOS: a non-activating panel at a floating or screen-saver level that ignores mouse events and joins all spaces,
     fullscreen ones included.
   - Linux X11: an always-on-top window with an empty input shape, if GPUI's X11 backend allows it; otherwise
     unavailable, as on GNOME.
2. **A separate overlay process.** It gives the same windows with more moving parts (IPC of the speaking state) and
   buys nothing.
3. **Injection into the game's renderer.** This is how Discord's old overlay drew over exclusive fullscreen. Ruled out
   (anti-goal).

## Design

- **Content.** One row per person speaking now: avatar with the speaking ring and display name, shown as in the voice list (no level bar: Jonas 2026-12-15), using the voice panel's
  speaking colours and the design tokens. Rows come and go with the speaking state the call already computes
  (`screens/voice/session.rs` `speaking_set`, which already includes this device's own speaking). A row fades out about
  0.5 s after its person stops. When nobody speaks, nothing is drawn at all: the window has no background, border or
  shadow.
- **You are included** when you speak, so you can see that your microphone works, as Discord does. *(Claude's call.)*
- **When it shows.** Only while you are in a call, and only while Dilla's own window is not focused, since the voice
  panel already shows the same thing there. *(Claude's call.)*
- **Settings › Voice:** "Show who's speaking over other apps", off by default, plus a corner (top-left by default;
  top-right, bottom-left or bottom-right). It is unavailable, with the reason, where the platform cannot do it.
  *(Claude's calls.)*
- **Placement.** On the display holding the focused window where the platform says which that is; otherwise the primary
  display. It sits a fixed margin from the chosen corner.
- **Privacy.** The overlay shows names and avatars on screen. A full-desktop share or stream, Dilla's own or any other
  app's, can capture it. The setting's help line says so. Nothing is logged about who spoke.
- **Accessibility.** The overlay is decoration over another app and is not in the accessibility tree. The voice panel
  remains the accessible view of who is speaking.

## Left to the builder

- Exact sizes, margins and fade timing, in design tokens (no px literals).
- Whether the X11 backend can give an input-transparent always-on-top window. If it can't, X11 counts as unavailable.
- How the overlay window is driven from the voice session (one entity observing call state), and the automation hooks
  and parity goldens for the overlay's own rendering (rows, fade, empty).
- User docs (Voice page) and screenshots, per the usual closing task.
