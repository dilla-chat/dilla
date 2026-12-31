//! Area **search** (Task 23): the search palette (`packages/web/src/screens/{Search.tsx,palette.ts}`,
//! `packages/ui/src/SearchPalette`, Signal §5.8).
//!
//! A centred overlay of at most 600px at 14vh over the shell, which a scrim covers and the key trap keeps out of reach:
//! the input row (the accent glyph, the textbox, the esc key cap), the results in groups (Channels, People, Settings,
//! Messages, Actions: [`providers`]), and the footer. The textbox keeps the focus while the arrows move the active result
//! across the groups; Enter opens it; Escape closes the palette from anywhere in it and focus goes back to where it was
//! opened; Tab goes textbox, esc key cap, results.
//!
//! The message search runs over this device's own decrypted store (`dilla_client::Search`); the query is never sent
//! anywhere. A screen with no client behind it (a fixture) matches the messages its state holds with the same rule.
//!
//! **Hosting.** The shell is Task 8's. It calls [`provide`] on each render with what it shows and how a result is opened
//! ([`SearchEnv`]); `slots::overlays` calls [`palette`], which draws nothing until [`request_open`] (Ctrl+K) opens it. See
//! the task report for the lines the shell adds.

pub mod keys;
mod providers;
mod scope;
pub mod settings_index;

pub use providers::settings_access;

use std::collections::HashSet;
use std::rc::Rc;

use dilla_client::state::search::SearchHit;
use dilla_client::state::{ChannelId, CommunityId};
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::dialog::{
    HasOpenFocus, OVERLAY_CONTEXT, OpenFocus, TrapNext, TrapPrevious, sync_open_focus, trap_tab,
};
use dilla_desktop_ui::components::search::{self as ui, ResultRow};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, WindowId, deferred, div,
};
use gpui_component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};

use self::providers::{Group, Inputs, Item};
use self::scope::Scope;
use crate::router::{HostSection, ServerSection, UserSection};
use crate::screens::FocusPrevious;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

pub use self::providers::Person;

/// The key cap's text. It is a key's name, as the web draws it (`SearchPalette.tsx`), not copy.
const ESC_KEY: &str = "esc";

/// The position the instance gives its default AFK channel (`2^30`).
const AFK_POSITION: u32 = 1 << 30;

/// The overlay's paint priority over the shell (the dialog's).
const OVERLAY_PRIORITY: usize = 10;

/// What choosing a result does (`PaletteItem.run`).
#[derive(Clone, Debug)]
pub enum Navigate {
    /// Opens a channel of a server.
    Channel {
        community: CommunityId,
        channel: ChannelId,
    },
    /// Opens a direct message.
    Dm(ChannelId),
    /// Opens a message: its conversation, scrolled to it, or its thread when it is a reply.
    Message(SearchHit),
    /// Opens a section of the viewer's own settings.
    Settings(UserSection),
    /// Opens a section of a server's settings.
    ServerSettings {
        community: CommunityId,
        section: ServerSection,
    },
    /// Opens a section of the settings' Host side.
    HostSettings(HostSection),
    /// The "Open settings" action: Profile.
    OpenSettings,
    /// The "Mute" action: toggles this device's microphone in the call.
    ToggleMute,
    /// The "Message someone" action: the direct-message picker.
    StartDm,
    /// The "Shake it off" action: four knocks of the window's snow.
    ShakeItOff,
}

/// What opening a result came to.
pub enum NavOutcome {
    /// Opened: the palette closes.
    Done,
    /// Gone (a hit whose conversation was left): the palette says so and stays open.
    Gone,
    /// Still running (a hit on a message loads earlier pages until it is there, Shell.tsx:1760-1785): the palette stays
    /// open, and then acts on the answer, `true` for [`NavOutcome::Done`] and `false` for [`NavOutcome::Gone`].
    Later(tokio::sync::oneshot::Receiver<bool>),
}

/// Opens the target and tells how that went.
pub type OnNavigate = Rc<dyn Fn(Navigate, &mut Window, &mut App) -> NavOutcome>;

/// What the host (the shell) tells the palette: what it shows, and how a result is opened.
#[derive(Clone)]
pub struct SearchEnv {
    pub ctx: SlotCx,
    pub navigate: OnNavigate,
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): every window's environment of it goes (the
/// next render of a host provides a new one).
pub fn release(client: &std::rc::Rc<dilla_client::Client>, cx: &mut App) {
    let mut gone = Vec::new();
    crate::per_window::retain::<SearchEnv>(cx, |w, env| {
        let holds = env
            .ctx
            .client
            .as_ref()
            .is_some_and(|c| std::rc::Rc::ptr_eq(c, client));
        if holds {
            gone.push(w);
        }
        !holds
    });
    // Re-review N2: the palettes of those windows forget the decrypted snippets, the hits and the query.
    for w in gone {
        forget_palette(w, cx);
    }
}

/// `window`'s palette closes and forgets what it showed: its rows (decrypted snippets and their hits), its status and
/// the query typed into it.
fn forget_palette(window: WindowId, cx: &mut App) {
    let Some(palette) = crate::per_window::get::<PaletteOf>(window, cx).map(|p| p.0.clone()) else {
        return;
    };
    let input = palette.update(cx, |p, _| {
        p.open = false;
        p.active = None;
        p.unavailable = false;
        p.rows.clear();
        p.status.clear();
        p.asked = Default::default();
        p.input.clone()
    });
    // The field is emptied in its window, once nothing else updates it (a release can run inside that window's update).
    if let Some(handle) = cx.windows().into_iter().find(|h| h.window_id() == window) {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| s.set_value("", window, cx));
            });
        });
    }
}

/// The window's host view for its palette, set on each render of the host. Per window (final review sweep): one window's
/// palette never searches, or opens a result in, another window's client.
pub fn provide(window: WindowId, env: SearchEnv, cx: &mut App) {
    crate::per_window::set(window, Some(env), cx);
}

fn env_of(window: WindowId, cx: &App) -> Option<SearchEnv> {
    crate::per_window::get::<SearchEnv>(window, cx).cloned()
}

/// Ctrl+K asked for the palette of a window: it opens on that window's next frame.
#[derive(Default)]
struct OpenRequest(bool);

/// Asks for the palette to open in the window that has the keyboard (the key binding's action, and any button that opens
/// search), never in another window.
pub fn request_open(cx: &mut App) {
    if let Some(window) = target_window(cx) {
        crate::per_window::get_mut::<OpenRequest>(window, cx).0 = true;
    }
    cx.refresh_windows();
}

/// The window a key's request is for: the active one. Without one (a headless or test platform), the one window that
/// hosts a palette, if only one does.
fn target_window(cx: &mut App) -> Option<WindowId> {
    cx.active_window().map(|w| w.window_id()).or_else(|| {
        let mut hosts = Vec::new();
        crate::per_window::each_mut::<SearchEnv>(cx, |w, _| hosts.push(w));
        (hosts.len() == 1).then(|| hosts[0])
    })
}

/// [`request_open`] for a search of the open channel (Ctrl+F): the palette opens with the channel's `in:#name` typed.
/// Empty where no token names what is open (a direct message, a voice channel); an open palette ignores it.
pub fn request_open_channel(cx: &mut App) {
    let Some(window) = target_window(cx) else {
        return;
    };
    if crate::per_window::get::<PaletteOf>(window, cx).is_some_and(|p| p.0.read(cx).open) {
        return;
    }
    let token = env_of(window, cx).and_then(|e| {
        let open = e.ctx.channel?;
        scope::token_of(&e.ctx.state, e.ctx.community, open)
    });
    match token {
        Some(token) => request_open_with(window, token, cx),
        None => request_open_in(window, cx),
    }
}

/// Asks for `window`'s palette to open (a button in that window).
pub fn request_open_in(window: WindowId, cx: &mut App) {
    crate::per_window::get_mut::<OpenRequest>(window, cx).0 = true;
    cx.refresh_windows();
}

/// The text a command (`/search`) asks the window's palette to open with.
#[derive(Default)]
struct OpenQuery(Option<String>);

/// Asks for `window`'s palette to open with `query` in its field, as `/search` does (Shell.tsx:2175 `openSearch`, which
/// takes a scope the palette ignores). An open palette takes the query too.
pub fn request_open_with(window: WindowId, query: String, cx: &mut App) {
    crate::per_window::get_mut::<OpenQuery>(window, cx).0 = Some(query);
    cx.refresh_windows();
}

/// What the palette remembers between frames, one per window.
struct Palette {
    open: bool,
    input: Entity<InputState>,
    /// The id of the active result; `None` is the first (results that arrive later never change what Enter opens).
    active: Option<SharedString>,
    /// A picked result that is no longer there (`search.unavailable`).
    unavailable: bool,
    panel: FocusHandle,
    esc: FocusHandle,
    results: FocusHandle,
    scroll: ScrollHandle,
    focus: OpenFocus,
    /// The results as last drawn, for Enter: in list order.
    rows: Vec<Shown>,
    /// The status line as last drawn.
    status: String,
    /// The search last asked for ([`search_messages`]): where, and for what.
    asked: (Scope, String),
    _subscriptions: Vec<Subscription>,
}

/// A result as drawn.
struct Shown {
    id: SharedString,
    label: String,
    sub: Option<String>,
    target: Navigate,
}

impl HasOpenFocus for Palette {
    fn open_focus(&mut self) -> &mut OpenFocus {
        &mut self.focus
    }
}

/// One window's palette (per window: pruned when the window closes, re-review N2).
struct PaletteOf(Entity<Palette>);

impl Palette {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe_in(&input, window, Self::on_input);
        Self {
            open: false,
            input,
            active: None,
            unavailable: false,
            panel: cx.focus_handle().tab_stop(true),
            esc: cx.focus_handle().tab_stop(true),
            results: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            focus: OpenFocus::default(),
            rows: Vec::new(),
            status: String::new(),
            asked: Default::default(),
            _subscriptions: vec![sub],
        }
    }

    fn on_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.active = None;
                self.unavailable = false;
                window.refresh();
            }
            InputEvent::PressEnter { .. } => {
                // Enter during an input-method composition confirms it and opens nothing.
                if input
                    .update(cx, |s, cx| s.marked_text_range(window, cx))
                    .is_some()
                {
                    return;
                }
                let first = self.rows.first().map(|r| r.id.clone());
                if let Some(id) = self.active.clone().or(first) {
                    let this = cx.entity();
                    window.defer(cx, move |window, cx| pick(&this, &id, window, cx));
                }
            }
            _ => {}
        }
    }
}

/// Whether `query` is long enough to search messages for (the palette's own gate).
fn long_enough(query: &str) -> bool {
    query.encode_utf16().count() >= 2
}

/// Starts the message search for `query` on a live client, or forgets the last one when there is nothing to search for.
fn search_messages(window: WindowId, scope: &Scope, query: &str, cx: &mut App) {
    let Some(client) = env_of(window, cx).and_then(|e| e.ctx.client.clone()) else {
        return;
    };
    let answer = match scope {
        Scope::Everywhere if long_enough(query) => client.search().query(query),
        Scope::Channel(channel) if long_enough(query) => client.search().query_in(*channel, query),
        _ => return client.search().clear(),
    };
    cx.background_spawn(async move {
        let _ = answer.await;
    })
    .detach();
}

/// The row under the results, empty for none: what the search is doing, or why it lists `nothing`. A search that goes on
/// past the first part of a large store says so under the hits it has found; before that it is over too soon to say. One
/// that `failed` says that first, also under hits: they are not all there are.
fn status_of(
    scope: &Scope,
    wanted: &str,
    typed: &str,
    nothing: bool,
    loading: bool,
    going_on: bool,
    failed: bool,
) -> String {
    if let Scope::NoChannel(name) = scope {
        tf("search.noChannel", &[("name", name)])
    } else if long_enough(wanted) && failed {
        t("search.failed").to_owned()
    } else if long_enough(wanted) && (going_on || (loading && nothing)) {
        t("search.loading").to_owned()
    } else if !nothing
        || wanted.is_empty()
        || (matches!(scope, Scope::Channel(_)) && !long_enough(wanted))
    {
        String::new()
    } else {
        tf("search.empty", &[("query", typed)])
    }
}

/// The palette of `window`, made on first use.
fn palette_of(window: &mut Window, cx: &mut App) -> Entity<Palette> {
    let id = window.window_handle().window_id();
    if let Some(p) = crate::per_window::get::<PaletteOf>(id, cx) {
        return p.0.clone();
    }
    let palette = cx.new(|cx| Palette::new(window, cx));
    crate::per_window::set(id, Some(PaletteOf(palette.clone())), cx);
    palette
}

/// Closes the palette. `keep_focus`: the result opened took the focus on purpose, so it is not handed back to the opener.
fn close(palette: &Entity<Palette>, keep_focus: bool, window: &mut Window, cx: &mut App) {
    palette.update(cx, |p, _| {
        p.open = false;
        p.active = None;
        p.unavailable = false;
        p.asked = Default::default();
        if keep_focus {
            p.focus = OpenFocus::default();
        }
    });
    if let Some(client) =
        env_of(window.window_handle().window_id(), cx).and_then(|e| e.ctx.client.clone())
    {
        client.search().clear();
    }
    window.refresh();
}

/// Opens the result `id`: it runs, and the palette closes; one that is no longer there leaves the palette open and says so.
/// Never called inside an update of the palette (the host it asks may look at it).
fn pick(palette: &Entity<Palette>, id: &SharedString, window: &mut Window, cx: &mut App) {
    let target = palette
        .read(cx)
        .rows
        .iter()
        .find(|r| &r.id == id)
        .map(|r| r.target.clone());
    let env = env_of(window.window_handle().window_id(), cx);
    let (Some(target), Some(env)) = (target, env) else {
        return;
    };
    match (env.navigate)(target, window, cx) {
        NavOutcome::Done => close(palette, true, window, cx),
        NavOutcome::Gone => unavailable(palette, window, cx),
        NavOutcome::Later(answer) => {
            // The palette stays open while the result is looked for (Search.tsx:47 awaits `run()`); a palette closed
            // meanwhile (Escape) has nothing left to say.
            let palette = palette.clone();
            window
                .spawn(cx, async move |cx| {
                    let opened = answer.await.unwrap_or(false);
                    let _ = cx.update(|window, cx| {
                        if !palette.read(cx).open {
                            return;
                        }
                        if opened {
                            close(&palette, true, window, cx);
                        } else {
                            unavailable(&palette, window, cx);
                        }
                    });
                })
                .detach();
        }
    }
}

/// The palette says the result is no longer available, and the textbox takes the focus back (Search.tsx:44-49).
fn unavailable(palette: &Entity<Palette>, window: &mut Window, cx: &mut App) {
    palette.update(cx, |p, _| p.unavailable = true);
    let input = palette.read(cx).input.clone();
    window.focus(&input.read(cx).focus_handle(cx), cx);
    window.refresh();
}

/// The names `tracked` gives the result rows: a row's automation id is `search-option-<n>`.
fn option_name(index: usize) -> &'static str {
    use std::sync::OnceLock;
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        (0..64)
            .map(|i| &*Box::leak(format!("search-option-{i}").into_boxed_str()))
            .collect()
    });
    names.get(index).copied().unwrap_or("search-option-n")
}

/// An element the automation interface can find by name and ask whether it holds the focus.
fn probed<E: ParentElement>(id: &'static str, focus: Option<&FocusHandle>, mut element: E) -> E {
    #[cfg(feature = "automation")]
    {
        element.extend(std::iter::once(
            crate::automation::bounds_probe(id).into_any_element(),
        ));
        if let Some(handle) = focus {
            element.extend(std::iter::once(
                crate::automation::focus_probe(id, handle).into_any_element(),
            ));
        }
    }
    #[cfg(not(feature = "automation"))]
    let _ = (id, focus, &mut element);
    element
}

/// What the palette shows now, for tests and tools that drive it.
pub struct Inspect {
    pub open: bool,
    /// `(label, sub-line)` of every result, in list order.
    pub rows: Vec<(String, Option<String>)>,
    /// The id of the active result.
    pub active: Option<String>,
    /// The status line.
    pub status: String,
    /// The text in the textbox.
    pub typed: String,
    pub input: FocusHandle,
    pub close: FocusHandle,
    pub results: FocusHandle,
}

/// The palette of `window` as last drawn; `None` before it was first drawn.
pub fn inspect(window: &Window, cx: &App) -> Option<Inspect> {
    let id = window.window_handle().window_id();
    let palette = crate::per_window::get::<PaletteOf>(id, cx)?.0.clone();
    let p = palette.read(cx);
    Some(Inspect {
        open: p.open,
        rows: p
            .rows
            .iter()
            .map(|r| (r.label.clone(), r.sub.clone()))
            .collect(),
        active: p
            .active
            .clone()
            .or_else(|| p.rows.first().map(|r| r.id.clone()))
            .map(|a| a.to_string()),
        status: p.status.clone(),
        typed: p.input.read(cx).value().to_string(),
        input: p.input.read(cx).focus_handle(cx),
        close: p.esc.clone(),
        results: p.results.clone(),
    })
}

/// The search palette (`slots::overlays`): `None` while it is closed.
pub fn palette(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let wid = window.window_handle().window_id();
    let env = env_of(wid, cx)?;
    let memory = palette_of(window, cx);
    let query = crate::per_window::get_mut::<OpenQuery>(wid, cx).0.take();
    if (std::mem::take(&mut crate::per_window::get_mut::<OpenRequest>(wid, cx).0)
        && !memory.read(cx).open)
        || query.is_some()
    {
        let input = memory.read(cx).input.clone();
        input.update(cx, |s, cx| {
            s.set_value(query.unwrap_or_default(), window, cx)
        });
        memory.update(cx, |p, _| {
            p.open = true;
            p.active = None;
            p.unavailable = false;
        });
    }
    let (open, input, panel, esc, results, scroll) = memory.read_with(cx, |p, _| {
        (
            p.open,
            p.input.clone(),
            p.panel.clone(),
            p.esc.clone(),
            p.results.clone(),
            p.scroll.clone(),
        )
    });
    // Focus goes to the textbox on open and back to what had it when the palette closes.
    let textbox = input.read(cx).focus_handle(cx);
    sync_open_focus(&memory, open, &panel, textbox.clone(), window, cx);
    if !open {
        return None;
    }

    let state = env.ctx.state.clone();
    let value = input.read(cx).value().to_string();
    let trimmed = value.trim().to_owned();
    // What is searched for: all of it, or the rest of it in the channel it names.
    let channels = scope::channels(&state, env.ctx.community, env.ctx.channel);
    let asked = scope::parse_scope(&value, &channels);
    // Asked for here, whatever changed it: typing, text a command gave the field, or the channel list, in which a name
    // can come and go while it stands in the text.
    if memory.read(cx).asked != asked {
        memory.update(cx, |p, _| p.asked = asked.clone());
        let (scope, query) = asked.clone();
        window.defer(cx, move |_, cx| search_messages(wid, &scope, &query, cx));
    }
    let (scope, wanted) = asked;
    let channel = match &scope {
        Scope::Channel(id) => Some(*id),
        _ => None,
    };
    // The hits for what is typed now: the client's newest search when it is for this query, else (no client) the state's own.
    let (hits, loading, going_on, failed) = if matches!(scope, Scope::NoChannel(_)) {
        (Vec::new(), false, false, false)
    } else if env.ctx.client.is_some() {
        let s = &state.search;
        if s.query == wanted && s.scope == channel {
            (s.hits.clone(), s.loading, s.going_on, s.failed)
        } else {
            (Vec::new(), true, false, false)
        }
    } else {
        (
            dilla_client::features::search::local_hits(&state, channel, &wanted),
            false,
            false,
            false,
        )
    };
    // The AFK destination is never listed. Until the server settings area (15) publishes it, it is the instance's own
    // default one: the voice channel at the system position.
    let afk: HashSet<_> = state
        .channels
        .iter()
        .filter(|c| c.kind == 1 && c.position == AFK_POSITION)
        .map(|c| c.id)
        .collect();
    let groups: Vec<Group> = providers::groups(
        &Inputs {
            state: &state,
            community: env.ctx.community,
            current: env.ctx.channel,
            clock: env.ctx.clock,
            hits: &hits,
            scoped: scope != Scope::Everywhere,
            people: &[],
            afk: &afk,
            muted: false,
            shake: crate::screens::effects::can_shake(wid, cx),
        },
        &wanted,
    );
    let items: Vec<&Item> = groups.iter().flat_map(|g| g.items.iter()).collect();
    let ids: Vec<SharedString> = items
        .iter()
        .map(|i| SharedString::from(i.id.clone()))
        .collect();
    let active_ix = memory
        .read(cx)
        .active
        .as_ref()
        .and_then(|a| ids.iter().position(|id| id == a))
        .unwrap_or(0);
    let active_id = ids.get(active_ix).cloned();
    memory.update(cx, |p, _| {
        // A result that is gone (its message was removed, or its author blocked) is not what Enter opens: the first one,
        // marked now, is.
        if p.active.as_ref().is_some_and(|a| !ids.contains(a)) {
            p.active = None;
        }
        p.rows = items
            .iter()
            .map(|i| Shown {
                id: SharedString::from(i.id.clone()),
                label: i.label.clone(),
                sub: i.sub.clone(),
                target: i.target.clone(),
            })
            .collect();
    });
    // The child of the results list each item is, for scrolling it into view: a heading is a child too.
    let mut child_of = Vec::with_capacity(items.len());
    let mut children = 0usize;
    for g in &groups {
        children += 1;
        for _ in &g.items {
            child_of.push(children);
            children += 1;
        }
    }

    let status_text = if memory.read(cx).unavailable {
        t("search.unavailable").to_owned()
    } else {
        status_of(
            &scope,
            &wanted,
            &trimmed,
            items.is_empty(),
            loading,
            going_on,
            failed,
        )
    };

    memory.update(cx, |p, _| p.status = status_text.clone());
    let viewport = window.viewport_size();
    let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));

    // The input row.
    let field_input = probed(
        "search-input",
        Some(&textbox),
        ui::input_box()
            // The component pads a single-line input by its size; the palette's textbox has no side padding.
            .child(
                Input::new(&input)
                    .aria_label(t("search.placeholder"))
                    .appearance(false)
                    .ml(-gpui_component::Size::default().input_px()),
            )
            .children(
                value
                    .is_empty()
                    .then(|| ui::placeholder(t("search.placeholder"))),
            ),
    );
    let on_esc = {
        let memory = memory.clone();
        move |window: &mut Window, cx: &mut App| close(&memory, false, window, cx)
    };
    let esc_key = probed(
        "search-close",
        Some(&esc),
        ui::esc_key("search-close", ESC_KEY)
            .a11y(Role::Button, t("dialog.close"))
            .aria_keyshortcuts("Escape")
            .track_focus(&esc)
            .on_click({
                let on_esc = on_esc.clone();
                move |_, window, cx| on_esc(window, cx)
            })
            .on_key_down({
                let on_esc = on_esc.clone();
                move |event, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        on_esc(window, cx);
                    }
                }
            }),
    );
    let field = ui::field()
        .child(ui::field_glyph())
        .child(field_input)
        .child(esc_key);

    // The results.
    let mut list = ui::results("search-results")
        .a11y(Role::ListBox, t("search.open"))
        .track_focus(&results.clone().tab_stop(!items.is_empty()))
        .track_scroll(&scroll);
    let mut at = 0usize;
    for g in &groups {
        list = list.child(ui::heading(g.label.clone()));
        for item in &g.items {
            let id = SharedString::from(item.id.clone());
            let selected = Some(&id) == active_id.as_ref();
            let row = ResultRow::new(id.clone(), item.glyph.clone(), item.label.clone())
                .subline(item.sub.clone().map(Into::into))
                .selected(selected)
                .on_click({
                    let (memory, id) = (memory.clone(), id.clone());
                    move |window, cx| pick(&memory, &id, window, cx)
                })
                .on_hover({
                    let (memory, id) = (memory.clone(), id.clone());
                    move |window, cx| {
                        let changed = memory.update(cx, |p, _| {
                            let changed = p.active.as_ref() != Some(&id);
                            p.active = Some(id.clone());
                            changed
                        });
                        if changed {
                            window.refresh();
                        }
                    }
                });
            let marked = if selected {
                probed("search-active", None, div().child(row))
            } else {
                div().child(row)
            };
            list = list.child(probed(option_name(at), None, marked));
            at += 1;
        }
    }
    list = list.children(ui::status(status_text));
    let list = probed(
        "search-results",
        Some(&results),
        div().flex().flex_col().child(list),
    );

    // Arrows move the active result across the groups and never the focus (the textbox's own Up and Down are never typed).
    let step = {
        let (memory, ids, child_of, scroll) = (
            memory.clone(),
            Rc::new(ids.clone()),
            Rc::new(child_of),
            scroll.clone(),
        );
        move |by: i32, window: &mut Window, cx: &mut App| {
            let current = memory.read(cx).active.clone();
            if let Some(next) = ui::step_active(&ids, current.as_deref(), by) {
                memory.update(cx, |p, _| p.active = Some(ids[next].clone()));
                scroll.scroll_to_item(child_of[next]);
                window.refresh();
            }
        }
    };
    let (down, up) = (step.clone(), step);
    let (next, prev) = (panel.clone(), panel.clone());
    let (first, last_stop) = (
        textbox.clone(),
        if items.is_empty() {
            esc.clone()
        } else {
            results.clone()
        },
    );
    let key_memory = memory.clone();
    let key_input = input.clone();
    let panel_el = ui::panel("search-panel", vw, vh)
        .modal_dialog(t("search.open"))
        .track_focus(&panel)
        .key_context(OVERLAY_CONTEXT)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_action(move |_: &MoveDown, window, cx| {
            cx.stop_propagation();
            down(1, window, cx);
        })
        .capture_action(move |_: &MoveUp, window, cx| {
            cx.stop_propagation();
            up(-1, window, cx);
        })
        // Tab and Shift+Tab stay in the palette whichever action the keymap gives them (the overlay's trap, or the
        // window's own focus keys).
        .capture_action({
            let (panel, textbox) = (next.clone(), first.clone());
            let last = last_stop.clone();
            move |_: &TrapNext, window, cx| {
                cx.stop_propagation();
                // From the last stop it wraps to the textbox.
                if last.is_focused(window) {
                    textbox.focus(window, cx);
                } else {
                    trap_tab(&panel, true, window, cx);
                }
            }
        })
        .capture_action({
            let (panel, textbox, last) = (prev.clone(), first.clone(), last_stop.clone());
            move |_: &TrapPrevious, window, cx| {
                cx.stop_propagation();
                // Before the first stop (the textbox) it wraps to the last one.
                if textbox.is_focused(window) {
                    last.focus(window, cx);
                } else {
                    trap_tab(&panel, false, window, cx);
                }
            }
        })
        .capture_action({
            let (panel, textbox, last) = (prev.clone(), first.clone(), last_stop.clone());
            move |_: &FocusPrevious, window, cx| {
                cx.stop_propagation();
                if textbox.is_focused(window) {
                    last.focus(window, cx);
                } else {
                    trap_tab(&panel, false, window, cx);
                }
            }
        })
        // Escape closes from anywhere in the palette, never during an input-method composition.
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                let composing = key_input
                    .update(cx, |s, cx| s.marked_text_range(window, cx))
                    .is_some();
                if !composing {
                    close(&key_memory, false, window, cx);
                }
            }
        })
        .child(field)
        .child(list)
        .child(ui::foot(
            t("layout.search.hint.move"),
            t("layout.search.hint.open"),
            // The tip while nothing is typed; from the first character, what the search reads.
            if value.is_empty() {
                t("search.scopeTip")
            } else {
                t("search.note")
            },
        ))
        // Seasonal effects: the panel is a box (and a ledge) over the page, and the scrim covers what is under it.
        .child(dilla_desktop_ui::ledge::ledge(
            dilla_desktop_ui::ledge::LedgeKind::Dialog,
            dilla_desktop_ui::ledge::LedgeShape::Rounded(dilla_desktop_ui::tokens::radius::XL),
            gpui::px(dilla_desktop_ui::components::search::top_offset(vh)),
            OVERLAY_PRIORITY,
        ));

    // A press on the scrim closes the palette.
    let scrim_close = {
        let memory = memory.clone();
        move |_: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            close(&memory, false, window, cx)
        }
    };
    Some(
        deferred(
            ui::scrim("search-palette", vh, cx)
                .child(dilla_desktop_ui::ledge::scrim_occluder(OVERLAY_PRIORITY))
                .on_mouse_down(MouseButton::Left, scrim_close)
                // SearchPalette.css:10: the panel's `d-modal` over `--duration-normal`, `backwards`.
                .child(dilla_desktop_ui::motion::modal_in(
                    panel_el,
                    "search-palette-enter",
                    dilla_desktop_ui::tokens::motion::NORMAL,
                    cx,
                )),
        )
        .with_priority(OVERLAY_PRIORITY)
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Searching your messages" stays under the hits a search has found until it ends, and shows alone while nothing is
    /// listed; only a search that ended with nothing says that nothing matches.
    #[test]
    fn the_searching_row_stays_until_the_search_ends() {
        let said = |nothing, loading, going_on, failed| {
            status_of(
                &Scope::Everywhere,
                "lamp",
                "lamp",
                nothing,
                loading,
                going_on,
                failed,
            )
        };
        let status = |nothing, loading, going_on| said(nothing, loading, going_on, false);
        let searching = t("search.loading");
        assert_eq!(status(true, true, false), searching);
        assert_eq!(status(false, true, false), "", "the first part is read");
        assert_eq!(status(false, true, true), searching, "with hits so far");
        assert_eq!(status(true, true, true), searching, "with none so far");
        assert_eq!(status(false, false, false), "");
        let none = tf("search.empty", &[("query", "lamp")]);
        assert_eq!(status(true, false, false), none);
        let failed = t("search.failed");
        assert_eq!(
            said(true, false, false, true),
            failed,
            "not that nothing matches"
        );
        assert_eq!(
            said(false, false, false, true),
            failed,
            "under what was found"
        );
    }

    /// Final review sweep: each window's palette has its own host environment and open request: window B's host never
    /// replaces A's (so A never searches on, or opens a result in, B's client), and a request for A opens only A.
    #[gpui::test]
    fn each_window_has_its_own_search_host(cx: &mut gpui::TestAppContext) {
        let a = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let b = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let env = |community: u8| SearchEnv {
            ctx: SlotCx {
                community: Some(dilla_client::state::CommunityId([community; 16])),
                ..SlotCx::default()
            },
            navigate: std::rc::Rc::new(|_, _, _| NavOutcome::Done),
        };
        cx.update(|cx| {
            provide(a, env(1), cx);
            provide(b, env(2), cx);
            let of = |w, cx: &App| env_of(w, cx).and_then(|e| e.ctx.community);
            assert_eq!(of(a, cx), Some(dilla_client::state::CommunityId([1; 16])));
            assert_eq!(of(b, cx), Some(dilla_client::state::CommunityId([2; 16])));
            request_open_in(a, cx);
            assert!(crate::per_window::get::<OpenRequest>(a, cx).is_some_and(|r| r.0));
            assert!(crate::per_window::get::<OpenRequest>(b, cx).is_none_or(|r| !r.0));
        });
    }

    /// `/search` (Shell.tsx:2175): the palette opens with the command's query in its field, in the window that asked; an
    /// open palette takes a new query too.
    #[gpui::test]
    fn a_search_command_opens_the_palette_with_its_query(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let vcx = cx.add_empty_window();
        let w = vcx.update(|window, cx| {
            let w = window.window_handle().window_id();
            provide(
                w,
                SearchEnv {
                    ctx: SlotCx::default(),
                    navigate: std::rc::Rc::new(|_, _, _| NavOutcome::Done),
                },
                cx,
            );
            w
        });
        let shown = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                drop(palette(window, cx));
                let seen = inspect(window, cx).expect("drawn");
                (
                    seen.open,
                    palette_of(window, cx)
                        .read(cx)
                        .input
                        .read(cx)
                        .value()
                        .to_string(),
                )
            })
        };
        assert_eq!(shown(vcx), (false, String::new()));
        vcx.update(|_, cx| request_open_with(w, "harbour".into(), cx));
        assert_eq!(shown(vcx), (true, "harbour".to_owned()));
        vcx.update(|_, cx| request_open_with(w, "lantern".into(), cx));
        assert_eq!(
            shown(vcx),
            (true, "lantern".to_owned()),
            "an open palette takes it"
        );
    }

    /// Re-review N2: a release forgets what the palette showed (decrypted snippets, their hits) and the query typed
    /// into it, and a closed window's palette goes.
    #[gpui::test]
    fn a_release_forgets_the_palettes_snippets_and_query(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let vcx = cx.add_empty_window();
        let (w, palette) = vcx.update(|window, cx| {
            let palette = palette_of(window, cx);
            let input = palette.read(cx).input.clone();
            input.update(cx, |s, cx| s.set_value("harbour", window, cx));
            palette.update(cx, |p, _| {
                p.open = true;
                p.rows.push(Shown {
                    id: "m-1".into(),
                    label: "a decrypted snippet of the harbour plan".into(),
                    sub: None,
                    target: Navigate::Channel {
                        community: dilla_client::state::CommunityId([1; 16]),
                        channel: dilla_client::state::ChannelId([2; 16]),
                    },
                });
                p.status = "1 result".into();
            });
            (window.window_handle().window_id(), palette)
        });
        vcx.update(|_, cx| forget_palette(w, cx));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let p = palette.read(cx);
            assert!(
                !p.open && p.rows.is_empty() && p.status.is_empty(),
                "nothing shown is kept"
            );
            assert_eq!(p.input.read(cx).value().to_string(), "", "the query goes");
        });
        vcx.update(|_, cx| crate::per_window::window_closed(w, cx));
        vcx.update(|_, cx| assert!(crate::per_window::get::<PaletteOf>(w, cx).is_none()));
    }
}
