//! The emoji picker's state: at most one picker is open in a window, either a message's (from the toolbar's `react` or a bar's
//! add button, Conversation.tsx `emojiFor`) or the composer's (ComposerArea.tsx `emojiOpen`).
//!
//! Opening remembers where the focus was: Escape gives it back to the opener; a pick in the composer types the emoji into
//! the field the focus came from (the web inserts at the caret) and a pick on a message toggles that reaction. Either closes
//! the picker.
//!
//! What the picker offers (2026-12-16 spec, "The picker"): the person's recent emoji, this server's custom emoji, then the
//! nine Unicode groups, each with the default skin tone applied. A pick of a Unicode emoji sends it with the tone; a pick of a
//! custom emoji sends its `<:name:id>` token. Either is recorded as recent, and a tone choice as the default tone, off the UI
//! thread (the client's recording writes the prefs).

use std::rc::Rc;

use dilla_client::state::emoji::RecentEntry;
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_desktop_ui::components::reactions::picker::{Build, Finder};
use dilla_desktop_ui::components::reactions::{
    EmojiPicker, Part, PickerEvent, PickerItem, PickerLabels, SectionId,
};
use dilla_emoji::{Category, Tone};
use gpui::{
    App, AppContext as _, Bounds, Entity, FocusHandle, IntoElement as _, Keystroke, Pixels,
    SharedString, Subscription, Window,
};

use super::emoji::{reaction_key, tone_key, toned_name};
use crate::screens::messages::mentions::hex16;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The picker's element id (`${id}-emoji` in the web).
pub const GRID_ID: &str = "emoji-grid";

/// The most cells a typed query shows.
const SEARCH_LIMIT: usize = 200;

/// What the open picker is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The composer's picker: a pick is typed into the field.
    Composer,
    /// A message's picker: a pick toggles that reaction on the message with this timeline key.
    Message { key: String },
    /// A message's picker opened from the thread pane: the same toggle, but its own target, so the same message open in the
    /// log and in the pane never holds two pickers and Escape goes back to the surface that asked.
    Thread { key: String },
}

/// What the cells were built from: when any of it changes, they are built again.
#[derive(Clone, PartialEq)]
struct Signature {
    decoded: u64,
    tone: Option<Tone>,
    recent: Vec<RecentEntry>,
    catalog: Vec<[u8; 16]>,
}

struct Open {
    target: Target,
    grid: Entity<EmojiPicker>,
    /// What the cells were last built from.
    built: Signature,
    /// Where Escape gives the focus back.
    back: Option<FocusHandle>,
    /// Where a composer pick is typed.
    insert: Option<FocusHandle>,
    /// The client its subscription holds (by the address of its `Rc<Client>`), for [`release`].
    owner: Option<usize>,
    _subscription: Subscription,
}

/// One window's emoji picker (final review sweep: per window, so a picker opened in one window never shows in another's
/// composer or log).
#[derive(Default)]
struct Picker {
    open: Option<Open>,
    /// The composer button's bounds, painted each frame (a press on it is its own toggle).
    opener: Option<Bounds<Pixels>>,
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): every window's picker opened with it closes,
/// since its subscription holds the slot context it was opened with, and so the client (re-review N1).
pub fn release(client: &Rc<dilla_client::Client>, cx: &mut App) {
    let key = Rc::as_ptr(client) as usize;
    crate::per_window::each_mut::<Picker>(cx, |_, p| {
        if p.open.as_ref().is_some_and(|o| o.owner == Some(key)) {
            p.open = None;
        }
    });
    cx.refresh_windows();
}

fn picker<'a>(window: &Window, cx: &'a mut App) -> &'a mut Picker {
    crate::per_window::get_mut::<Picker>(window.window_handle().window_id(), cx)
}

/// The open picker of `window` when it is for `target`.
pub fn grid_for(target: &Target, window: &Window, cx: &App) -> Option<Entity<EmojiPicker>> {
    crate::per_window::get::<Picker>(window.window_handle().window_id(), cx)
        .and_then(|p| p.open.as_ref())
        .filter(|o| &o.target == target)
        .map(|o| o.grid.clone())
}

/// Whether a picker is open for `target`.
pub fn is_open(target: &Target, window: &Window, cx: &App) -> bool {
    grid_for(target, window, cx).is_some()
}

/// Records where the composer's emoji button is, so a press on it does not close the picker it is about to toggle.
pub fn set_opener_bounds(bounds: Bounds<Pixels>, window: &Window, cx: &mut App) {
    let p = picker(window, cx);
    p.opener = Some(bounds);
    if let Some(open) = &p.open {
        let grid = open.grid.clone();
        let target = open.target.clone();
        if target == Target::Composer {
            grid.update(cx, |g, _| g.set_opener(Some(bounds)));
        }
    }
}

fn signature(state: &AppState, community: Option<CommunityId>) -> Signature {
    Signature {
        decoded: state.emoji.decoded,
        tone: state.emoji.tone,
        recent: state.emoji.recent.clone(),
        catalog: community
            .and_then(|c| state.emoji.catalogs.get(&c))
            .map_or_else(Vec::new, |list| list.iter().map(|e| e.id).collect()),
    }
}

fn unicode_item(entry: &'static dilla_emoji::Emoji, tone: Option<Tone>) -> PickerItem {
    PickerItem::Unicode {
        emoji: SharedString::from(dilla_emoji::with_tone(entry, tone)),
        name: if entry.tones.is_some() && tone.is_some() {
            toned_name(entry.name, tone).into()
        } else {
            SharedString::from(entry.name)
        },
        shortcode: entry.shortcodes.first().map(|c| SharedString::from(*c)),
    }
}

/// The picker's cells for `state` in `community`, with `tone` applied: the recent list, the server's custom emoji and the
/// nine groups. A custom emoji shows only where its catalog is (a DM has none), with its picture once decoded.
fn sections(
    state: &AppState,
    community: Option<CommunityId>,
    window: gpui::WindowId,
    tone: Option<Tone>,
    cx: &App,
) -> Vec<(SectionId, Vec<PickerItem>)> {
    let resolve = community.map(|c| crate::screens::emoji_images::resolver(window, state, c, cx));
    let custom = |id: [u8; 16]| -> Option<PickerItem> {
        let entry = state.emoji.resolve(community, &id).filter(|e| !e.bad)?;
        let picture = resolve
            .as_ref()
            .and_then(|r| r(&entry.name, &hex16(&id)).picture);
        Some(PickerItem::Custom {
            id,
            shown: entry.shown.clone().into(),
            picture,
        })
    };
    let recent: Vec<PickerItem> = state
        .emoji
        .recent
        .iter()
        .filter_map(|r| match r {
            RecentEntry::Unicode(s) => {
                dilla_emoji::lookup(s).map(|(entry, form)| PickerItem::Unicode {
                    emoji: SharedString::from(s.clone()),
                    name: toned_name(entry.name, form).into(),
                    shortcode: entry.shortcodes.first().map(|c| SharedString::from(*c)),
                })
            }
            RecentEntry::Custom(id) => custom(*id),
        })
        .collect();
    let server: Vec<PickerItem> = community
        .and_then(|c| state.emoji.catalogs.get(&c))
        .map(|list| list.iter().filter_map(|e| custom(e.id)).collect())
        .unwrap_or_default();
    let mut out = vec![(SectionId::Recent, recent), (SectionId::Custom, server)];
    out.extend(dilla_emoji::categories().map(|(category, emoji)| {
        (
            SectionId::Unicode(category),
            emoji.iter().map(|e| unicode_item(e, tone)).collect(),
        )
    }));
    out
}

/// The cells a typed query finds: this server's custom emoji whose name has it, then the table's ranked matches.
fn find(
    state: &AppState,
    community: Option<CommunityId>,
    window: gpui::WindowId,
    query: &str,
    tone: Option<Tone>,
    cx: &App,
) -> Vec<PickerItem> {
    let q = query.trim().trim_matches(':').to_lowercase();
    let mut out: Vec<PickerItem> = Vec::new();
    if let Some(community) = community
        && let Some(list) = state.emoji.catalogs.get(&community)
    {
        let resolve = crate::screens::emoji_images::resolver(window, state, community, cx);
        let named = |e: &&dilla_client::state::emoji::CustomEmoji| {
            !e.bad && e.shown.to_lowercase().contains(&q)
        };
        let mut hits: Vec<_> = list.iter().filter(named).collect();
        hits.sort_by_key(|e| !e.shown.to_lowercase().starts_with(&q));
        out.extend(hits.into_iter().map(|e| PickerItem::Custom {
            id: e.id,
            shown: e.shown.clone().into(),
            picture: resolve(&e.name, &hex16(&e.id)).picture,
        }));
    }
    out.extend(
        dilla_emoji::search(&q, SEARCH_LIMIT)
            .into_iter()
            .map(|e| unicode_item(e, tone)),
    );
    out
}

/// The picker's two doors into `ctx`'s state.
fn sources(ctx: &SlotCx, window: gpui::WindowId) -> (Build, Finder) {
    let (state, community) = (ctx.state.clone(), ctx.community);
    let (find_state, find_community) = (state.clone(), community);
    (
        Rc::new(move |tone, cx| sections(&state, community, window, tone, cx)),
        Rc::new(move |q, tone, cx| find(&find_state, find_community, window, q, tone, cx)),
    )
}

fn labels() -> PickerLabels {
    PickerLabels {
        label: t("emoji.picker.label").into(),
        search: t("emoji.picker.search").into(),
        tone: t("emoji.picker.tone").into(),
        empty: t("emoji.picker.empty").into(),
        section: Rc::new(|id| {
            t(match id {
                SectionId::Recent => "emoji.category.recent",
                SectionId::Custom => "emoji.category.custom",
                SectionId::Unicode(Category::Smileys) => "emoji.category.smileys",
                SectionId::Unicode(Category::People) => "emoji.category.people",
                SectionId::Unicode(Category::Animals) => "emoji.category.animals",
                SectionId::Unicode(Category::Food) => "emoji.category.food",
                SectionId::Unicode(Category::Travel) => "emoji.category.travel",
                SectionId::Unicode(Category::Activities) => "emoji.category.activities",
                SectionId::Unicode(Category::Objects) => "emoji.category.objects",
                SectionId::Unicode(Category::Symbols) => "emoji.category.symbols",
                SectionId::Unicode(Category::Flags) => "emoji.category.flags",
            })
            .into()
        }),
        tone_name: Rc::new(|tone| {
            t(&tone.map_or_else(|| "emoji.tone.none".to_owned(), tone_key)).into()
        }),
        count: Rc::new(|n| tf("emoji.picker.count", &[("n", &n.to_string())])),
        custom: Rc::new(|name| tf("emoji.custom", &[("name", name)]).into()),
    }
}

/// Builds the cells again when what they were built from has changed since: a recent pick, a picture that decoded, an emoji
/// added or removed. Call it each time the open picker is drawn.
pub fn sync(grid: &Entity<EmojiPicker>, ctx: &SlotCx, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let now = signature(&ctx.state, ctx.community);
    let stale = {
        let p = picker(window, cx);
        match p.open.as_mut().filter(|o| &o.grid == grid) {
            Some(open) if open.built != now => {
                open.built = now;
                true
            }
            _ => false,
        }
    };
    if stale {
        let (build, finder) = sources(ctx, id);
        grid.update(cx, |g, cx| {
            g.set_sources(build, finder);
            g.refresh(cx);
        });
    }
}

/// Opens the picker for `target` (closing another), focuses its search field, and remembers `back` and `insert`.
pub fn open(
    target: Target,
    ctx: &SlotCx,
    back: Option<FocusHandle>,
    insert: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    close(window, cx, false);
    let composer = target == Target::Composer;
    let id = window.window_handle().window_id();
    let (build, finder) = sources(ctx, id);
    let tone = ctx.state.emoji.tone;
    let grid = cx.new(|cx| EmojiPicker::new(GRID_ID, labels(), tone, build, finder, window, cx));
    grid.update(cx, |g, _| {
        g.set_layer(super::GRID_PRIORITY);
        g.set_decorate(Rc::new(|part, handle, element| match (part, handle) {
            (Part::Search, Some(handle)) => {
                crate::tracked_focus("emoji-grid-search", handle, element).into_any_element()
            }
            (Part::Body, Some(handle)) => {
                crate::tracked_focus("emoji-grid-body", handle, element).into_any_element()
            }
            (Part::Cell(i), _) => super::tag_box(format!("emoji-cell-{i}"), element),
            (_, None) => element,
        }));
    });
    if composer {
        let bounds = picker(window, cx).opener;
        grid.update(cx, |g, _| g.set_opener(bounds));
    }
    let on_event = {
        let (ctx, target) = (ctx.clone(), target.clone());
        move |grid: Entity<EmojiPicker>, event: &PickerEvent, window: &mut Window, cx: &mut App| {
            match event {
                PickerEvent::Pick(item) => picked(&target, &ctx, item, window, cx),
                PickerEvent::Tone(tone) => chose_tone(&ctx, *tone, cx),
                PickerEvent::Close => close(window, cx, true),
                // A press outside: once the press is through, the focus goes back to the opener only if it is still in
                // the picker or nowhere (final fixes D16: a press on the composer's field keeps the field focused).
                PickerEvent::Outside => window.defer(cx, move |window, cx| {
                    let moved =
                        window.focused(cx).is_some() && !grid.read(cx).holds_focus(window, cx);
                    close(window, cx, !moved);
                }),
            }
        }
    };
    let subscription = window.subscribe(&grid, cx, on_event);
    let owner = ctx.client.as_ref().map(|c| Rc::as_ptr(c) as usize);
    picker(window, cx).open = Some(Open {
        target,
        grid: grid.clone(),
        built: signature(&ctx.state, ctx.community),
        back,
        insert,
        owner,
        _subscription: subscription,
    });
    window.defer(cx, move |window, cx| {
        grid.update(cx, |g, cx| g.focus_first(window, cx));
    });
    cx.refresh_windows();
}

/// Closes the open picker; with `restore`, focus goes back to its opener.
pub fn close(window: &mut Window, cx: &mut App, restore: bool) {
    let Some(open) = picker(window, cx).open.take() else {
        return;
    };
    if restore && let Some(back) = open.back {
        back.focus(window, cx);
    }
    cx.refresh_windows();
}

/// Closes the open picker when it is a thread pane's, and says whether there was one. With `restore`, focus goes back to
/// the row that asked (Escape); without, it stays where it is (the pane is going away).
pub fn close_thread_grid(window: &mut Window, cx: &mut App, restore: bool) -> bool {
    let is_thread = picker(window, cx)
        .open
        .as_ref()
        .is_some_and(|o| matches!(o.target, Target::Thread { .. }));
    if is_thread {
        close(window, cx, restore);
    }
    is_thread
}

/// Closes the open picker when it belongs to a message row (the log's or a thread pane's), and says whether there was
/// one. Focus stays where it is: the rows are going away. The composer's picker is left open.
pub fn close_message_grid(window: &mut Window, cx: &mut App) -> bool {
    let is_message = picker(window, cx)
        .open
        .as_ref()
        .is_some_and(|o| matches!(o.target, Target::Message { .. } | Target::Thread { .. }));
    if is_message {
        close(window, cx, false);
    }
    is_message
}

/// Runs `work` on the client's emoji settings off the UI thread: recording a pick or a tone takes the runtime's lock and
/// writes the prefs.
fn record(
    ctx: &SlotCx,
    cx: &mut App,
    work: impl FnOnce(dilla_client::features::emoji::Emoji) + Send + 'static,
) {
    let Some(client) = &ctx.client else { return };
    let emoji = client.emoji();
    cx.background_spawn(async move { work(emoji) }).detach();
}

/// Records `entry` as a recent pick of `client`, off the UI thread (the composers' `:code:` completion and shortcode list).
pub(crate) fn record_recent(client: &Rc<dilla_client::Client>, entry: RecentEntry, cx: &mut App) {
    let emoji = client.emoji();
    cx.background_spawn(async move { emoji.picked(entry) })
        .detach();
}

/// The default skin tone was chosen in the picker.
fn chose_tone(ctx: &SlotCx, tone: Option<Tone>, cx: &mut App) {
    record(ctx, cx, move |emoji| emoji.set_tone(tone));
}

/// What a pick sends: the emoji as text (a custom one's `<:name:id>` token) and what the recent list records.
fn sent(ctx: &SlotCx, item: &PickerItem) -> Option<(String, RecentEntry)> {
    match item {
        PickerItem::Unicode { emoji, .. } => {
            Some((emoji.to_string(), RecentEntry::Unicode(emoji.to_string())))
        }
        PickerItem::Custom { id, .. } => {
            let entry = ctx
                .state
                .emoji
                .resolve(ctx.community, id)
                .filter(|e| !e.bad)?;
            Some((
                format!("<:{}:{}>", entry.name, hex16(id)),
                RecentEntry::Custom(*id),
            ))
        }
    }
}

/// What a pick does.
fn picked(target: &Target, ctx: &SlotCx, item: &PickerItem, window: &mut Window, cx: &mut App) {
    let open = picker(window, cx).open.take();
    let Some((text, entry)) = sent(ctx, item) else {
        cx.refresh_windows();
        return;
    };
    record(ctx, cx, move |emoji| emoji.picked(entry));
    match target {
        Target::Message { key } | Target::Thread { key } => {
            if let Some(back) = open.as_ref().and_then(|o| o.back.clone()) {
                back.focus(window, cx);
            }
            toggle(ctx, key, &text);
        }
        Target::Composer => {
            let into = open
                .as_ref()
                .and_then(|o| o.insert.clone().or_else(|| o.back.clone()));
            if let Some(handle) = &into {
                handle.focus(window, cx);
            }
            match item {
                PickerItem::Unicode { emoji, .. } => type_into_focus(emoji, window, cx),
                PickerItem::Custom { id, .. } => {
                    // The field holds `:name:`; the composer is told which emoji it stands for as the text arrives.
                    let name = ctx
                        .state
                        .emoji
                        .resolve(ctx.community, id)
                        .map(|e| e.name.clone())
                        .unwrap_or_default();
                    if let Some(field) = &into {
                        crate::screens::messages::shortcodes::note_picker_insert(
                            window.window_handle().window_id(),
                            field,
                            &name,
                            *id,
                            cx,
                        );
                    }
                    type_into_focus(&format!(":{name}:"), window, cx);
                }
            }
        }
    }
    cx.refresh_windows();
}

/// Types `text` into the focused field, as the keyboard would.
fn type_into_focus(text: &str, window: &mut Window, cx: &mut App) {
    let stroke = Keystroke {
        modifiers: gpui::Modifiers::default(),
        key: text.to_owned(),
        key_char: Some(text.to_owned()),
    };
    window.dispatch_keystroke(stroke, cx);
}

/// Toggles the reaction `emoji` on the message of timeline key `key`, from the client's current timeline: the web decides
/// `on` from the item as it is when the picker picks (`!item.reactions.some(r => r.emoji === emoji && r.mine)`).
pub fn toggle(ctx: &SlotCx, key: &str, emoji: &str) {
    let (Some(client), Some(channel)) = (ctx.client.as_ref(), ctx.channel) else {
        return;
    };
    toggle_on(client, channel, key, emoji);
}

/// [`toggle`] for a client and channel.
pub fn toggle_on(client: &Rc<dilla_client::Client>, channel: ChannelId, key: &str, emoji: &str) {
    let state = client.state().borrow().clone();
    let Some((msg, on)) = reaction_change(&state, channel, key, emoji) else {
        return;
    };
    // The answer arrives when the fold is queued; the chip moves when the core folds it. A refusal is the core's.
    drop(client.reactions().react(channel, msg, emoji, on));
}

/// The message of timeline key `key` in `channel` (the channel's log, or else the open thread's root and replies) and
/// whether reacting with `emoji` turns it on (`false` when the viewer's own reaction is already there). Reactions fold by
/// key: a custom emoji is the same reaction whatever name its token carries.
pub fn reaction_change(
    state: &AppState,
    channel: ChannelId,
    key: &str,
    emoji: &str,
) -> Option<(dilla_client::state::MessageId, bool)> {
    let logged = state
        .timelines
        .get(&channel)
        .and_then(|t| t.items.iter().find(|i| i.key == key));
    let item = logged.or_else(|| {
        let data = state.threads.open_data().filter(|d| d.channel == channel)?;
        data.root.iter().chain(&data.replies).find(|i| i.key == key)
    })?;
    let msg = item.msg_id?;
    let folded = reaction_key(emoji);
    Some((
        msg,
        !item
            .reactions
            .iter()
            .any(|r| r.mine && reaction_key(&r.emoji) == folded),
    ))
}
