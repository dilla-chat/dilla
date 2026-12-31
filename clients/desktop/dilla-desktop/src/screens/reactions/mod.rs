//! Area **reactions** (Task 10): the reaction bar, the emoji grid and the who-reacted tooltip.
//!
//! Ports: packages/ui/src/{ReactionBar,ReactionTooltip}, packages/web/src/emoji.ts and the reaction parts of
//! `screens/conversation/{MessageItem,Conversation,ComposerArea}.tsx`. The hooks below are where `crate::slots` draws this
//! area inside another area's view.
//!
//! - [`reaction_bar`] (`slots::message_extras`, last): the chips under a message, and, while a grid is open for the message,
//!   the grid.
//! - [`message_actions`] (`slots::message_actions`): the toolbar's and context menu's `react`.
//! - [`emoji_button`] (`slots::composer_buttons`): the composer's emoji button; [`emoji_popup`] is its grid, drawn by the
//!   composer's popup slot (`slots::composer_popup`) where the web draws `.d-composer-pop`.
//!
//! The chips' wrapping is laid out here, from the message column's width and the chips' own widths: the timeline adds the
//! height this hook answers to the row's, so the rows below move with it.

pub mod emoji;
pub mod keys;
pub mod picker;

use std::rc::Rc;

use dilla_client::Area;
use dilla_client::state::messages::Reaction;
use dilla_client::state::{TimelineItem, TimelineItemState, UserId};
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::reactions::{
    Chip, ChipPicture, ReactionBar, Slot, bar_height, chip_width,
    tooltip::tooltip as reaction_tooltip, wrap_lines,
};
use dilla_desktop_ui::components::tooltip::SHOW_DELAY;
use dilla_desktop_ui::tokens::{color, font, layout, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, InteractiveElement, IntoElement, ParentElement,
    Pixels, SharedString, StatefulInteractiveElement, Styled, TextRun, Window, anchored, canvas,
    deferred, div, px,
};

use self::emoji::{chip_display, reaction_name};
use self::picker::Target;
use crate::slots::{Extra, MessageAction, SlotCx};
use crate::strings::{t, tf};
use crate::{tracked_box, tracked_focus};

/// MessageRow.css: the content's left edge (44px gutter, 10px, 30px avatar, 10px) and the 16px right of it. The row
/// grid's 1px gap above the bar is the timeline's extras stack's (`slots::EXTRA_GAP`).
const CONTENT_X: f32 = 44.0 + 10.0 + 30.0 + 10.0;
const ROW_RIGHT: f32 = 16.0;
/// Composer.css `.d-composer__tool`: 26 x 24 with a 14px glyph (`Icon size={14}`).
const TOOL_WIDTH: f32 = 26.0;
const TOOL_HEIGHT: f32 = 24.0;
const TOOL_GLYPH: f32 = 14.0;
/// The grid paints above the rows after it (the log's later rows), as the web's `z-index` does.
const GRID_PRIORITY: usize = 6;
/// The composer's pop (`.d-composer-pop > *`): 6px above the composer; its left is the popup slot's (the box's edge).
const POP_BOTTOM: f32 = 6.0;
/// How far inside the window an open grid stays (Tooltip.tsx `MARGIN`, the tooltips' own).
const POP_MARGIN: f32 = dilla_desktop_ui::components::tooltip::MARGIN;

/// Gives `element` the automation id `id` and the focus handle's probe. The interface keys elements by `&'static str`
/// (`crate::tracked_focus`), so an automation build interns each distinct id once (a message's chips are as many as its
/// reactions); a shipping build has no interface and keeps the id as an ordinary element id, leaking nothing.
#[cfg(feature = "automation")]
pub(super) fn tag(id: String, handle: &gpui::FocusHandle, element: impl IntoElement) -> AnyElement {
    use std::collections::HashSet;
    use std::sync::Mutex;
    // App-wide by design (final review sweep): interned automation ids (element names, never a client handle).
    static IDS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = IDS.lock().expect("id registry");
    let set = guard.get_or_insert_with(HashSet::new);
    let interned: &'static str = match set.get(id.as_str()) {
        Some(known) => known,
        None => {
            let leaked: &'static str = Box::leak(id.into_boxed_str());
            set.insert(leaked);
            leaked
        }
    };
    drop(guard);
    tracked_focus(interned, handle, element).into_any_element()
}

/// Gives `element` the automation id `id` without a focus handle (a picker's cell: the picker keeps the focus itself). A
/// shipping build draws `element` as it is.
#[cfg(feature = "automation")]
pub(super) fn tag_box(id: String, element: impl IntoElement) -> AnyElement {
    use std::collections::HashSet;
    use std::sync::Mutex;
    // App-wide by design: interned automation ids (element names, never a client handle).
    static IDS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = IDS.lock().expect("id registry");
    let set = guard.get_or_insert_with(HashSet::new);
    let interned: &'static str = match set.get(id.as_str()) {
        Some(known) => known,
        None => {
            let leaked: &'static str = Box::leak(id.into_boxed_str());
            set.insert(leaked);
            leaked
        }
    };
    drop(guard);
    crate::tracked_box(interned, element).into_any_element()
}

/// See the automation build's [`tag_box`].
#[cfg(not(feature = "automation"))]
pub(super) fn tag_box(_id: String, element: impl IntoElement) -> AnyElement {
    element.into_any_element()
}

/// See the automation build's [`tag`].
#[cfg(not(feature = "automation"))]
pub(super) fn tag(
    id: String,
    _handle: &gpui::FocusHandle,
    element: impl IntoElement,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .relative()
        .flex_none()
        .child(element)
        .into_any_element()
}

/// The width of `display` at the chip's emoji size, as the text system shapes it (the emoji comes from the system's
/// fallback face, so no table of widths can hold it).
fn emoji_width(window: &Window, display: &str) -> f32 {
    if let Some(advance) =
        dilla_desktop_ui::components::reactions::emoji_advance(display, text::BTN)
    {
        return advance;
    }
    let run = TextRun {
        len: display.len(),
        font: gpui::font(font::MONO),
        color: color::FG,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(display.to_owned()),
        text::BTN,
        &[run],
        None,
    );
    f32::from(shaped.width)
}

/// The width the shell gives the message log, once the shell says so ([`set_log_width`]).
struct LogWidth(f32);

/// The shell tells this area how wide its message log is, so the chips wrap where the log's rows do whichever aside (the
/// thread or members pane) is open. Until it does, the log is the window less the rail and the sidebar.
pub fn set_log_width(window: gpui::WindowId, width: f32, cx: &mut App) {
    crate::per_window::set(window, Some(LogWidth(width)), cx);
}

/// How wide the message column is: the log less the row's gutter columns and right padding.
pub(crate) fn column_width(window: &Window, cx: &App) -> f32 {
    let log = crate::per_window::get::<LogWidth>(window.window_handle().window_id(), cx)
        .map_or_else(
            || f32::from(window.viewport_size().width - layout::RAIL - layout::SIDEBAR),
            |w| w.0,
        );
    column_of(log)
}

/// The message column of a log `log` wide (MessageRow.css: 94px of gutters, 16px right).
fn column_of(log: f32) -> f32 {
    log - CONTENT_X - ROW_RIGHT
}

/// How many names a sentence lists before it says "and n others" (the core sends at most this many reactors).
const NAMED: usize = 3;

/// The names the tooltip's sentence and the chip's name use for a reaction's `reactors` (the viewer first, as the core
/// sends them): the viewer is "You", the others are named as the timeline names them. Names are drawn, never logged.
pub(crate) fn reactor_names(ctx: &SlotCx, reactors: &[UserId]) -> Vec<String> {
    let state = &ctx.state;
    reactors
        .iter()
        .take(NAMED)
        .map(|u| {
            if state.account.user_id == Some(*u) {
                t("shell.message.reactorYou").to_owned()
            } else {
                person(ctx, *u)
            }
        })
        .collect()
}

/// The name of somebody who reacted.
fn person(ctx: &SlotCx, user: UserId) -> String {
    crate::screens::dms::names::name_in(&ctx.state, ctx.channel, user)
}

/// "Mira", "Mira and Ana", "Mira, Ana and Kim" or, when `count` is more than the names shown, "Mira, Ana and 3 others".
pub(crate) fn reactor_phrase(names: &[String], count: u32) -> String {
    let n = |i: usize| names.get(i).map_or("", String::as_str);
    match names.len().min(NAMED) {
        0 => String::new(),
        1 => tf("shell.message.reactors.one", &[("a", n(0))]),
        2 => tf("shell.message.reactors.two", &[("a", n(0)), ("b", n(1))]),
        _ if count as usize > NAMED => tf(
            "shell.message.reactors.many",
            &[
                ("a", n(0)),
                ("b", n(1)),
                ("n", (count - 2).to_string().as_str()),
            ],
        ),
        _ => tf(
            "shell.message.reactors.three",
            &[("a", n(0)), ("b", n(1)), ("c", n(2))],
        ),
    }
}

/// The tooltip's sentence: "You and Mira reacted with 👍".
fn reacted_with(who: &str, display: &str) -> String {
    tf(
        "shell.message.reactedWith",
        &[("who", who), ("emoji", display)],
    )
}

/// A chip's accessible name: the emoji's spoken name, the count and who reacted ("thumbs up, 5 reactions, Mira, Ana and
/// 3 others"). With nobody known by name it is the plain `{name}, {count}`.
fn chip_name(name: &str, count: u32, who: &str) -> String {
    let count_text = count.to_string();
    if who.is_empty() {
        tf(
            "shell.message.reaction",
            &[("name", name), ("count", count_text.as_str())],
        )
    } else if count == 1 {
        tf(
            "shell.message.reactionWho.one",
            &[("name", name), ("who", who)],
        )
    } else {
        tf(
            "shell.message.reactionWho.n",
            &[("name", name), ("count", count_text.as_str()), ("who", who)],
        )
    }
}

/// What a reaction's chip draws and says.
struct Face {
    /// The text drawn when there is no picture (and in the tooltip's sentence).
    display: String,
    /// The spoken name.
    name: String,
    picture: Option<ChipPicture>,
}

/// The face of reaction body `emoji`: a Unicode emoji as itself under its table name; a custom emoji of this conversation's
/// server as its picture (an empty box while it decodes) under `custom emoji {name}`; one that cannot be shown (another
/// server's, a removed one's, any in a DM) as its `:name:`.
fn face_of(emoji: &str, ctx: &SlotCx, window: &Window, cx: &App) -> Face {
    let Some(token) = dilla_client::features::emoji::parse_token(emoji) else {
        return Face {
            display: chip_display(emoji),
            name: reaction_name(emoji),
            picture: None,
        };
    };
    let resolved = ctx.community.map(|community| {
        crate::screens::emoji_images::resolver(
            window.window_handle().window_id(),
            &ctx.state,
            community,
            cx,
        )(
            token.name,
            &crate::screens::messages::mentions::hex16(&token.id),
        )
    });
    match resolved {
        Some(found) if found.fallback.is_none() => Face {
            name: tf("emoji.custom", &[("name", found.shown.as_str())]),
            display: format!(":{}:", found.shown),
            picture: Some(match found.picture {
                Some(picture) => ChipPicture::Ready(picture),
                None => ChipPicture::Pending,
            }),
        },
        _ => Face {
            name: tf("emoji.custom", &[("name", token.name)]),
            display: format!(":{}:", token.name),
            picture: None,
        },
    }
}

/// A chip's who-reacted tooltip, as the hover and the keyboard focus both build it.
type TipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> gpui::AnyView>;

/// The tooltip over a chip: its emoji, the sentence "{who} reacted with {emoji}" (the chip's own name when nobody is known
/// by name) and the faces of the reactors, at most three.
fn chip_tooltip(r: &Reaction, chip: &Chip, ctx: &SlotCx) -> TipBuilder {
    let names = reactor_names(ctx, &r.reactors);
    let text = if names.is_empty() {
        chip.name.to_string()
    } else {
        reacted_with(&reactor_phrase(&names, r.count), &chip.display)
    };
    // The faces carry the person's own name (their initials), the viewer's too, not "You".
    let faces: Vec<Option<SharedString>> = r
        .reactors
        .iter()
        .take(NAMED)
        .map(|u| {
            let gone = crate::screens::dms::names::is_gone_in(&ctx.state, ctx.channel, *u);
            (!gone).then(|| person(ctx, *u).into())
        })
        .collect();
    Rc::new(reaction_tooltip(chip.display.clone(), text, faces))
}

/// Where a reaction bar is drawn: the channel's log or the thread pane. The same message can be on both, so each surface
/// has its own picker target and its own element names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Log,
    Thread,
}

impl Surface {
    fn target(self, key: &str) -> Target {
        let key = key.to_owned();
        match self {
            Surface::Log => Target::Message { key },
            Surface::Thread => Target::Thread { key },
        }
    }

    /// The element-name prefix: the log's names are the ones the tests and the automation know.
    fn prefix(self) -> &'static str {
        match self {
            Surface::Log => "",
            Surface::Thread => "thread-",
        }
    }
}

/// The chips of a message's reactions, named as the log names them.
pub(crate) fn chips_of(item: &TimelineItem, ctx: &SlotCx, window: &Window, cx: &App) -> Vec<Chip> {
    item.reactions
        .iter()
        .map(|r| {
            let who = reactor_phrase(&reactor_names(ctx, &r.reactors), r.count);
            let face = face_of(&r.emoji, ctx, window, cx);
            Chip {
                display: face.display.into(),
                count: r.count,
                mine: r.mine,
                name: chip_name(&face.name, r.count, &who).into(),
                emoji: r.emoji.clone().into(),
                picture: face.picture,
            }
        })
        .collect()
}

/// The bar's height when its chips (their widths) and the add button wrap in `width`; none without chips.
pub(crate) fn extent(chip_widths: &[f32], width: f32) -> f32 {
    if chip_widths.is_empty() {
        return 0.0;
    }
    let mut widths = chip_widths.to_vec();
    widths.push(dilla_desktop_ui::components::reactions::bar::ADD_WIDTH);
    bar_height(wrap_lines(&widths, width))
}

/// The reaction bar under a message, with its height, and the open grid of this message.
pub fn reaction_bar(
    item: &TimelineItem,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    let width = column_width(window, cx);
    bar_in(item, ctx, Surface::Log, width, window, cx)
}

/// [`reaction_bar`] for a row of the thread pane, wrapped in the pane's text column `width`.
pub fn thread_reaction_bar(
    item: &TimelineItem,
    ctx: &SlotCx,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    // Only a stored message takes a reaction, as the React action's own rule.
    if message_actions(item).is_empty() {
        return None;
    }
    bar_in(item, ctx, Surface::Thread, width, window, cx)
}

fn bar_in(
    item: &TimelineItem,
    ctx: &SlotCx,
    surface: Surface,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    let grid = picker::grid_for(&surface.target(&item.key), window, cx);
    // A reaction taken down is a chip gone, and the web's chip pops again when it comes back: what the pops remember of this
    // message's chips is cut to the reactions it has now (none: the bar is not drawn, so it could not do this itself).
    let scope = dilla_desktop_ui::motion::scope(cx);
    let bar_id = SharedString::from(format!("{}reactions-{}", surface.prefix(), item.key));
    let pop_prefix =
        dilla_desktop_ui::components::reactions::bar::pop_prefix(&scope, &bar_id.clone().into());
    dilla_desktop_ui::motion::forget_entered(cx, &pop_prefix, |k| {
        item.reactions
            .iter()
            .any(|r| k.strip_prefix(&pop_prefix) == Some(r.emoji.as_str()))
    });
    if item.reactions.is_empty() && grid.is_none() {
        return None;
    }
    let chips = chips_of(item, ctx, window, cx);

    // The height: the chips and the add button wrapped in the column, as `flex-wrap` does. A custom emoji's picture is
    // `--emoji-chip` wide.
    let picture_width = f32::from(dilla_desktop_ui::tokens::emoji::CHIP);
    let widths: Vec<f32> = chips
        .iter()
        .map(|c| {
            let glyph = if c.picture.is_some() {
                picture_width
            } else {
                emoji_width(window, &c.display)
            };
            chip_width(glyph, c.count)
        })
        .collect();
    let height = extent(&widths, width);

    let key = item.key.clone();
    // The timeline places the extras under the row's attachments slot, so the chips start right here.
    let mut column = div().relative().w(px(width.max(0.0)));
    if !chips.is_empty() {
        let tooltips: Rc<Vec<TipBuilder>> = Rc::new(
            item.reactions
                .iter()
                .zip(&chips)
                .map(|(r, c)| chip_tooltip(r, c, ctx))
                .collect(),
        );
        let focus_tips = tooltips.clone();
        let (toggle_ctx, add_ctx) = (ctx.clone(), ctx.clone());
        let (toggle_key, add_key) = (key.clone(), key.clone());
        let id_key = key.clone();
        let bar = ReactionBar::new(
            bar_id,
            t("shell.message.reactions"),
            t("shell.message.reactionAdd"),
            chips,
        )
        .scope(scope)
        // WCAG 1.4.13: a chip the keyboard reaches shows the tooltip the pointer shows.
        .focus_tooltip(Rc::new(move |i, window, cx| focus_tips[i](window, cx)))
        .on_toggle(move |emoji, _window, _cx| picker::toggle(&toggle_ctx, &toggle_key, emoji))
        .on_add(move |window, cx| {
            let back = window.focused(cx);
            picker::open(surface.target(&add_key), &add_ctx, back, None, window, cx);
        })
        .decorate(Rc::new(move |slot, handle, element| match slot {
            Slot::Chip(i) => {
                let tip = tooltips.get(i).cloned();
                let tracked = tag(
                    format!("{}reaction-{id_key}-{i}", surface.prefix()),
                    handle,
                    element,
                );
                let wrapper = div().id(SharedString::from(format!(
                    "{}reaction-tip-{id_key}-{i}",
                    surface.prefix()
                )));
                match tip {
                    Some(tip) => wrapper
                        .tooltip(move |window, cx| tip(window, cx))
                        .tooltip_show_delay(SHOW_DELAY)
                        .child(tracked)
                        .into_any_element(),
                    None => wrapper.child(tracked).into_any_element(),
                }
            }
            Slot::Add => tag(
                format!("{}reaction-{id_key}-add", surface.prefix()),
                handle,
                element,
            ),
        }));
        column = column.child(bar);
    }
    if let Some(grid) = grid {
        // Under the bar's top edge when it fits, else above it (a message near the composer, or a short window), and kept
        // inside the window (Jonas 2026-12-06: a grid opened low ran off the window's bottom).
        column = column.child(
            deferred(div().absolute().top_0().left_0().child(hang(
                &grid,
                ctx,
                Pixels::ZERO,
                false,
                window,
                cx,
            )))
            .with_priority(GRID_PRIORITY),
        );
    }
    Some(Extra {
        element: column.into_any_element(),
        height,
    })
}

/// The toolbar's and the context menu's `react`: it opens the message's grid.
pub fn message_actions(item: &TimelineItem) -> Vec<MessageAction> {
    react_actions(item, Surface::Log)
}

/// The thread pane's `react` for `item`: it opens the grid of the pane's own target.
pub fn thread_message_actions(item: &TimelineItem) -> Vec<MessageAction> {
    react_actions(item, Surface::Thread)
}

fn react_actions(item: &TimelineItem, surface: Surface) -> Vec<MessageAction> {
    // MessageItem.tsx L134: only a stored message (a seq) takes a reaction, not an outbox row.
    if item.state != TimelineItemState::Ok || item.msg_id.is_none() || item.seq.is_none() {
        return Vec::new();
    }
    let key = item.key.clone();
    vec![MessageAction {
        id: "react".into(),
        label: "shell.message.react",
        icon: IconName::SmilePlus,
        area: Area::Reactions,
        run: Rc::new(move |ctx, window, cx| {
            let back = window.focused(cx);
            picker::open(surface.target(&key), ctx, back, None, window, cx);
        }),
    }]
}

/// The composer's emoji button: 26 x 24, the smile, accent while its grid is open (`aria-expanded`). A pick is typed into
/// the composer's `field`, wherever the focus was when the button was pressed (final fixes D5: pressed with the focus
/// elsewhere, or reached by Tab, the pick used to go to the button and was lost).
pub fn emoji_button(
    ctx: &SlotCx,
    field: &gpui::FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let handle = window
        .use_keyed_state("composer-emoji-focus", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let open = picker::is_open(&Target::Composer, window, cx);
    let (fg, bg) = if open {
        (color::ACCENT, color::ACCENT_SOFT)
    } else {
        (color::FG_3, gpui::transparent_black())
    };
    let (toggle_ctx, toggle_handle, field) = (ctx.clone(), handle.clone(), field.clone());
    let button = div()
        .id("composer-emoji-button")
        .a11y(Role::Button, t("shell.composer.emoji"))
        .aria_expanded(open)
        .track_focus(&handle)
        .tab_stop(true)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(TOOL_WIDTH))
        .h(px(TOOL_HEIGHT))
        .rounded(radius::SM)
        .cursor_pointer()
        .bg(bg)
        .hover(|s| s.bg(color::SURFACE_HI))
        .focus_visible(|s| s.shadow(dilla_desktop_ui::metrics::focus_ring()))
        .child(Icon::new(IconName::Smile).size(px(TOOL_GLYPH)).color(fg))
        .child(
            canvas(
                |bounds, window, cx| picker::set_opener_bounds(bounds, window, cx),
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_click(move |_, window, cx| {
            if picker::is_open(&Target::Composer, window, cx) {
                picker::close(window, cx, true);
                return;
            }
            picker::open(
                Target::Composer,
                &toggle_ctx,
                Some(toggle_handle.clone()),
                Some(field.clone()),
                window,
                cx,
            );
        });
    Some(tracked_focus("composer-emoji", &handle, button).into_any_element())
}

/// The composer's grid, where the web draws `.d-composer-pop`: on the composer box's left (the popup slot's own inset), 6px
/// above it.
pub fn emoji_popup(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let grid = picker::grid_for(&Target::Composer, window, cx)?;
    // The popup slot's box ends at the composer area's top: the grid hangs 6px above it, kept inside the window.
    let placed = hang(&grid, ctx, px(-POP_BOTTOM), true, window, cx);
    Some(
        deferred(div().absolute().top_0().left_0().child(placed))
            .with_priority(GRID_PRIORITY)
            .into_any_element(),
    )
}

/// An open grid placed against the horizontal edge `y` px down its parent's top-left: above it (`above`) or under it as
/// preferred, on the other side when that overflows the window less, then moved inside the window by [`POP_MARGIN`]
/// (GPUI's `anchored` flips and snaps). A window shorter than the grid shrinks its cells, which scroll.
fn hang(
    grid: &gpui::Entity<dilla_desktop_ui::components::reactions::EmojiPicker>,
    ctx: &SlotCx,
    y: gpui::Pixels,
    above: bool,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement {
    let room = f32::from(window.viewport_size().height) - 2.0 * POP_MARGIN;
    grid.update(cx, |g, _| g.set_max_height(Some(room)));
    // The cells follow what the client knows now (a recent pick, a picture that decoded).
    picker::sync(grid, ctx, window, cx);
    // Tab walks the picker's own four zones, not the window's focus order.
    let (next, previous) = (grid.clone(), grid.clone());
    let framed = div()
        .capture_action(
            move |_: &crate::screens::FocusNext, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                next.update(cx, |p, cx| p.tab(true, window, cx));
            },
        )
        .capture_action(
            move |_: &crate::screens::FocusPrevious, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                previous.update(cx, |p, cx| p.tab(false, window, cx));
            },
        )
        .child(tracked_box("emoji-grid", grid.clone()));
    let edge = gpui::Bounds::new(
        gpui::point(Pixels::ZERO, y),
        gpui::size(Pixels::ZERO, Pixels::ZERO),
    );
    let (corner, anchor) = if above {
        (Anchor::TopLeft, Anchor::BottomLeft)
    } else {
        (Anchor::BottomLeft, Anchor::TopLeft)
    };
    anchored()
        .position_mode(AnchoredPositionMode::Local)
        .attach(edge, corner)
        .anchor(anchor)
        .snap_to_window_with_margin(px(POP_MARGIN))
        .child(framed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{AppState, CommunityId, Member, TimelineItemState};

    fn item(reactions: &[(&str, u32, bool)]) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "s1".into(),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: None,
            sender_device: None,
            own: false,
            bot: false,
            ts: 0,
            body: "hi".into(),
            msg_id: Some(dilla_client::state::MessageId([1; 16])),
            seq: Some(1),
            edited: false,
            reply: None,
            reactions: reactions
                .iter()
                .map(|(e, n, m)| dilla_client::state::messages::Reaction {
                    emoji: (*e).to_owned(),
                    count: *n,
                    mine: *m,
                    reactors: Vec::new(),
                })
                .collect(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn the_phrase_names_one_two_three_and_more() {
        assert_eq!(reactor_phrase(&names(&["Mira"]), 1), "Mira");
        assert_eq!(reactor_phrase(&names(&["Mira", "Ana"]), 2), "Mira and Ana");
        assert_eq!(
            reactor_phrase(&names(&["Mira", "Ana", "Kim"]), 3),
            "Mira, Ana and Kim"
        );
        assert_eq!(
            reactor_phrase(&names(&["Mira", "Ana", "Kim"]), 5),
            "Mira, Ana and 3 others"
        );
        assert_eq!(reactor_phrase(&[], 4), "");
    }

    #[test]
    fn you_come_first_when_you_reacted() {
        let you = t("shell.message.reactorYou");
        assert_eq!(you, "You");
        let phrase = reactor_phrase(&[you.to_owned(), "Mira".to_owned()], 2);
        assert_eq!(reacted_with(&phrase, "👍"), "You and Mira reacted with 👍");
    }

    #[test]
    fn the_chip_is_named_with_its_reactors() {
        let phrase = reactor_phrase(&names(&["Mira", "Ana", "Kim"]), 5);
        assert_eq!(
            chip_name(&reaction_name("👍"), 5, &phrase),
            format!(
                "{}, 5 reactions, Mira, Ana and 3 others",
                reaction_name("👍")
            )
        );
        assert_eq!(
            chip_name(&reaction_name("👍"), 1, "Mira"),
            format!("{}, 1 reaction, Mira", reaction_name("👍"))
        );
        // Nobody known by name: the chip keeps its old name.
        assert_eq!(
            chip_name(&reaction_name("👍"), 2, ""),
            format!("{}, 2", reaction_name("👍"))
        );
    }

    /// The row is the one source of reactors: the viewer is named "You", the others as the timeline names them, somebody who
    /// left as a former member (never an empty name).
    #[test]
    fn reactors_are_named_from_the_row() {
        let (me, mira, stranger) = (UserId([1; 16]), UserId([2; 16]), UserId([3; 16]));
        let mut state = AppState::default();
        state.account.user_id = Some(me);
        let members = vec![Member {
            user_id: mira,
            username: "mira".into(),
            display: "Mira".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }];
        let here = CommunityId([4; 16]);
        state.members.insert(here, members);
        let channel = dilla_client::state::Channel {
            id: dilla_client::state::ChannelId([5; 16]),
            community_id: here,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        };
        state.channels = vec![channel.clone()];
        let ctx = SlotCx {
            state: std::sync::Arc::new(state),
            community: Some(here),
            channel: Some(channel.id),
            ..SlotCx::default()
        };
        let got = reactor_names(&ctx, &[me, mira, stranger]);
        assert_eq!(got[0], "You");
        assert_eq!(got[1], "Mira");
        assert_eq!(got[2], "a former member");
    }

    /// Review of A7, I-1: the people of a DM are not looked up in the server that was looked at before it.
    #[test]
    fn a_reaction_in_a_dm_names_its_people() {
        use crate::screens::dms::names::tests::dm_from_another_server;
        let ctx = dm_from_another_server();
        let [ada, mira, gone] = [1, 2, 5].map(|n| UserId([n; 16]));
        let names = reactor_names(&ctx, &[ada, mira, gone]);
        assert_eq!(names, ["You", "Mira", "a deleted account"]);
        assert_eq!(person(&ctx, ada), "Ada", "a face carries the name");
    }

    /// A custom reaction chip draws its picture (an empty box while it decodes) when this server holds the emoji, and its
    /// `:name:` when it does not (another server's, or any in a DM).
    #[gpui::test]
    fn a_custom_reaction_chip_draws_its_picture_or_name(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::emoji::CustomEmoji;
        cx.update(crate::install);
        let community = dilla_client::state::CommunityId([1; 16]);
        let id = [7u8; 16];
        let token = format!("<:blob:{}>", crate::screens::messages::mentions::hex16(&id));
        let mut state = AppState::default();
        state.emoji.catalogs.insert(
            community,
            vec![CustomEmoji {
                id,
                name: "blob".into(),
                shown: "blob".into(),
                animated: false,
                uploader: UserId([2; 16]),
                ready: None,
                bad: false,
            }],
        );
        let row = item(&[(token.as_str(), 2, false)]);
        let here = SlotCx {
            state: std::sync::Arc::new(state.clone()),
            community: Some(community),
            ..SlotCx::default()
        };
        let elsewhere = SlotCx {
            state: std::sync::Arc::new(state),
            community: None,
            ..SlotCx::default()
        };
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let chips = chips_of(&row, &here, window, cx);
            assert!(
                matches!(chips[0].picture, Some(ChipPicture::Pending)),
                "its picture, an empty box until decoded"
            );
            assert_eq!(
                chips[0].name.to_string(),
                chip_name(&tf("emoji.custom", &[("name", "blob")]), 2, "")
            );
            let chips = chips_of(&row, &elsewhere, window, cx);
            assert!(chips[0].picture.is_none(), "no catalog here: no picture");
            assert_eq!(chips[0].display.to_string(), ":blob:");
        });
    }

    #[test]
    fn the_column_follows_the_logs_width() {
        // 1280 less rail and sidebar is 980; an open 340px thread pane leaves 640.
        assert_eq!(column_of(980.0), 980.0 - 94.0 - 16.0);
        assert_eq!(column_of(980.0 - 340.0), 640.0 - 94.0 - 16.0);
    }

    /// Final review sweep: an emoji grid opened in window A belongs to A: window B's composer shows none, and B's
    /// close leaves A's grid open.
    #[gpui::test]
    fn an_emoji_grid_stays_in_its_window(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let a = cx.add_empty_window();
        a.update(|window, cx| {
            picker::open(Target::Composer, &SlotCx::default(), None, None, window, cx);
            assert!(picker::is_open(&Target::Composer, window, cx));
        });
        let b = cx.add_empty_window();
        b.update(|window, cx| {
            assert!(
                !picker::is_open(&Target::Composer, window, cx),
                "B shows no grid"
            );
            picker::close(window, cx, false);
        });
        let a = cx.windows()[0];
        a.update(cx, |_, window, cx| {
            assert!(
                picker::is_open(&Target::Composer, window, cx),
                "A's grid stays open"
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn a_message_grid_closes_on_a_channel_switch(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let target = Target::Message { key: "k".into() };
            picker::open(target.clone(), &SlotCx::default(), None, None, window, cx);
            assert!(picker::is_open(&target, window, cx));
            assert!(picker::close_message_grid(window, cx));
            assert!(!picker::is_open(&target, window, cx));
        });
    }

    #[gpui::test]
    fn the_composer_grid_survives_a_message_grid_close(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            picker::open(Target::Composer, &SlotCx::default(), None, None, window, cx);
            assert!(!picker::close_message_grid(window, cx));
            assert!(picker::is_open(&Target::Composer, window, cx));
        });
    }

    #[gpui::test]
    fn the_shells_log_width_wins_over_the_window(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let from_window = column_width(window, cx);
            set_log_width(window.window_handle().window_id(), 500.0, cx);
            assert_eq!(column_width(window, cx), column_of(500.0));
            assert_ne!(from_window, column_of(500.0));
        });
    }

    #[test]
    fn react_is_offered_on_a_stored_readable_message_only() {
        assert_eq!(message_actions(&item(&[])).len(), 1);
        assert_eq!(message_actions(&item(&[]))[0].id, "react");
        let mut pending = item(&[]);
        pending.msg_id = None;
        assert!(message_actions(&pending).is_empty());
        // An outbox row has its message id but no seq yet: no `react` until the instance stored it.
        let mut queued = item(&[]);
        queued.seq = None;
        assert!(message_actions(&queued).is_empty());
        let mut deleted = item(&[]);
        deleted.state = TimelineItemState::Deleted;
        assert!(message_actions(&deleted).is_empty());
    }

    /// A message's only reaction taken down and added again: the web's chip is a new element and pops again. The reactions
    /// screen builds no bar for a message without reactions, so it is the screen that forgets the chip's pop.
    #[gpui::test]
    fn a_chip_pops_again_when_a_messages_only_reaction_goes_and_returns(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(false));
        let window = cx.add_empty_window();
        let with = item(&[("👍", 1, false)]);
        let without = item(&[]);
        let key = |cx: &gpui::App| {
            format!(
                "{}👍",
                dilla_desktop_ui::components::reactions::bar::pop_prefix(
                    &dilla_desktop_ui::motion::scope(cx),
                    &SharedString::from(format!("reactions-{}", with.key)).into(),
                )
            )
        };
        let pop = |window: &mut gpui::VisualTestContext| {
            window.update(|_, cx| {
                dilla_desktop_ui::motion::entered_age(
                    cx,
                    key(cx),
                    dilla_desktop_ui::tokens::motion::SLOW,
                )
            })
        };
        // The chip draws (its pop starts), and the pop runs out.
        assert!(pop(window).is_some(), "a new chip pops");
        window
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        assert!(pop(window).is_none(), "its pop is over");
        // Drawn again with its reaction still there: nothing is forgotten.
        window.update(|window, cx| {
            reaction_bar(&with, &SlotCx::default(), window, cx);
        });
        assert!(
            pop(window).is_none(),
            "a chip that stays does not pop again"
        );
        // The reaction is taken down (no bar is built), then added again: the chip pops.
        window.update(|window, cx| {
            assert!(reaction_bar(&without, &SlotCx::default(), window, cx).is_none());
        });
        assert!(pop(window).is_some(), "the returned chip pops again");
    }
}
